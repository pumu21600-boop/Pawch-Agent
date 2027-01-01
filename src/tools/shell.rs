//! shell 工具与沙箱命令执行(run_in_sandbox 为 shell / git 两族共用)。

use super::*;
use crate::sandbox::{self, SandboxLimits, SandboxSpec};
use tokio::task::spawn_blocking;

/// shell / git 共用：沙箱（或本机直跑）内跑命令行，格式化输出。
/// 沙箱统一：选档交给 SandboxTier 对象（探测链解析出的生效档，含 AC→受限回退），
/// 调用方不再手工拼 restricted/appcontainer 标志位。
pub(crate) async fn run_in_sandbox(
    cfg: &ExecConfig,
    application: PathBuf,
    command_line: String,
    timeout_ms: u32,
) -> Result<String, String> {
    let tier = sandbox::probes::effective_tier(&cfg.sandbox, cfg.unsandboxed);
    let spec = SandboxSpec {
        application,
        command_line,
        working_dir: cfg.workspace.clone(),
        limits: SandboxLimits {
            timeout_ms,
            memory_mb: cfg.sandbox.memory_mb,
            active_processes: cfg.sandbox.active_processes,
            cpu_percent: cfg.cpu_percent,
        },
        restricted: false,
        appcontainer: false,
        allow_network: false,
        cancel: cfg.cancel.clone(),
    };
    let out = spawn_blocking(move || tier.run(&spec))
        .await
        .map_err(|e| format!("沙箱任务失败: {e}"))?
        .map_err(|e| format!("沙箱拉起失败: {e}"))?;
    let mut text = if out.cancelled {
        format!(
            "exit={} timed_out={} cancelled=true\n",
            out.exit_code.unwrap_or(0),
            out.timed_out
        )
    } else if cfg!(unix) && out.exit_code == Some(141) && !out.timed_out {
        "exit=141 timed_out=false (SIGPIPE: 下游提前关闭管道，如 `cmd | head`，通常不是命令失败)\n"
            .to_string()
    } else if cfg!(windows)
        && out.exit_code == Some(0xC000_0142)
        && !out.timed_out
        && out.stdout.trim().is_empty()
        && out.stderr.trim().is_empty()
    {
        format!(
            "exit={} (0xC0000142 / STATUS_DLL_INIT_FAILED) timed_out=false\n提示：子进程在 DLL 初始化阶段即退出，并非命令本身报错。通常发生在受限沙箱 token 与当前 Windows 环境的窗口站/桌面或系统策略冲突；可尝试切到「完全访问」绕行，或在 config.toml [sandbox] 中测试 mode = \"appcontainer\"。\n",
            out.exit_code.unwrap_or(0)
        )
    } else {
        format!(
            "exit={} timed_out={}\n",
            out.exit_code.unwrap_or(0),
            out.timed_out
        )
    };
    if !out.stdout.trim().is_empty() {
        text.push_str("--- stdout ---\n");
        text.push_str(out.stdout.trim_end());
        text.push('\n');
    }
    if !out.stderr.trim().is_empty() {
        text.push_str("--- stderr ---\n");
        text.push_str(out.stderr.trim_end());
        text.push('\n');
    }
    Ok(cap_named("shell", text.trim_end(), cfg.max_chars))
}

/// 把 PowerShell 脚本包装成带 UTF-8 编码与退出码修复的 UTF-16LE Base64 `-EncodedCommand` 参数。
/// 彻底绕开 cmd.exe 的引号/多行转义地狱，并避免 PS 5.1 stderr 误把原生命令的 `$?` 置为 false。
pub(crate) fn encode_powershell_command(command: &str) -> String {
    use base64::Engine as _;
    let script = format!(
        "$ProgressPreference='SilentlyContinue'\n\
         [Console]::OutputEncoding=[System.Text.Encoding]::UTF8\n\
         $OutputEncoding=[System.Text.Encoding]::UTF8\n\
         $global:LASTEXITCODE=$null\n\
         {command}\n\
         if ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }}\n\
         if (-not $?) {{ exit 1 }}\n\
         exit 0"
    );
    let mut utf16 = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

pub(crate) async fn shell(args: &str, cfg: &ExecConfig) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let command = v
        .get("command")
        .and_then(Value::as_str)
        .ok_or("缺少 command 参数")?;
    if command.trim().is_empty() {
        return Err("command 为空".to_string());
    }
    // git 已并入 shell：命令涉及 git 时确保内置/探测到的 git 目录已注册进沙箱 PATH
    if command
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|tok| tok.eq_ignore_ascii_case("git"))
    {
        let _ = crate::tools::git_exe();
    }
    let is_daemon = v.get("is_daemon").and_then(Value::as_bool).unwrap_or(false);
    let background = is_daemon
        || v.get("background")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if background {
        let shell_kind = v
            .get("shell")
            .and_then(Value::as_str)
            .unwrap_or(if cfg!(windows) { "cmd" } else { "bash" })
            .trim()
            .to_ascii_lowercase();
        let label = v
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let wait_ms = v
            .get("wait_ms")
            .and_then(Value::as_u64)
            .unwrap_or(if is_daemon { 500 } else { 1500 });
        let session_id = crate::core::agent::current_tool_session().unwrap_or_default();
        let branch_epoch = crate::server::wakeup::current_branch_epoch(&session_id);
        let req = crate::bg_tasks::BgSpawnReq {
            session_id: session_id.clone(),
            workspace: cfg.workspace.clone(),
            command: command.to_string(),
            shell_kind,
            label,
            is_daemon,
            wait_ms,
            max_duration_secs: if is_daemon { 0 } else { 1800 },
            limits: SandboxLimits {
                timeout_ms: cfg.sandbox.timeout_ms,
                memory_mb: cfg.sandbox.memory_mb,
                active_processes: cfg.sandbox.active_processes,
                cpu_percent: cfg.cpu_percent,
            },
            branch_epoch,
        };
        let mgr = crate::bg_tasks::global();
        let outcome = spawn_blocking(move || mgr.spawn_and_wait(req))
            .await
            .map_err(|e| format!("后台任务调度失败: {e}"))??;
        return match outcome {
            crate::bg_tasks::BgSpawnOutcome::Finished {
                exit_code, output, ..
            } => {
                let mut text = format!("exit={exit_code} timed_out=false\n");
                if !output.trim().is_empty() {
                    text.push_str("--- output ---\n");
                    text.push_str(output.trim_end());
                    text.push('\n');
                }
                Ok(cap_named("shell", text.trim_end(), cfg.max_chars))
            }
            crate::bg_tasks::BgSpawnOutcome::Running {
                summary,
                initial_output,
            } => {
                crate::server::ui_events::emit(serde_json::json!({
                    "kind": "bg_tasks_changed",
                    "session_id": summary.session_id,
                }));
                let hint = if summary.is_daemon {
                    "常驻服务已在后台运行（不会自动唤醒；用 task(action=\"logs\") 看输出或 task(action=\"kill\") 停止）。"
                } else {
                    "任务已在后台运行，完成后系统会自动唤醒你继续处理，无需 sleep 轮询；可先结束本轮或处理其他独立工作。"
                };
                let mut text = format!(
                    "background_task_started id={} daemon={} log={}\n{hint}",
                    summary.id, summary.is_daemon, summary.log_path
                );
                if !initial_output.trim().is_empty() {
                    text.push_str("\n--- 初始输出 ---\n");
                    text.push_str(initial_output.trim_end());
                }
                Ok(cap_named("shell", &text, cfg.max_chars))
            }
        };
    }

    let timeout_ms = v
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .map(|t| t.clamp(1, 300_000) as u32)
        .unwrap_or(cfg.sandbox.timeout_ms);
    #[cfg(windows)]
    let (exe, command_line) = {
        let shell_kind = v
            .get("shell")
            .and_then(Value::as_str)
            .unwrap_or("cmd")
            .trim()
            .to_ascii_lowercase();
        match shell_kind.as_str() {
            "" | "cmd" => {
                let cmd = sandbox::system_cmd();
                // 外层再套一对双引号：cmd /C 遇到首尾均为引号的命令串（如 `"C:\Program Files\a.exe" "arg"`）
                // 会自动剥离最外层首尾双引号；多套一层可保留内层引号完整性。
                let line = format!("\"{}\" /C \"{command}\"", cmd.display());
                (cmd, line)
            }
            "powershell" | "pwsh" | "ps" => {
                let ps = sandbox::system_powershell();
                let encoded = encode_powershell_command(command);
                let line = format!(
                    "\"{}\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {encoded}",
                    ps.display()
                );
                (ps, line)
            }
            other => {
                return Err(format!(
                    "不支持的 shell 类型：{other}（可选：cmd、powershell）"
                ));
            }
        }
    };
    #[cfg(unix)]
    let (exe, command_line) = {
        let shell_kind = v
            .get("shell")
            .and_then(Value::as_str)
            .unwrap_or("bash")
            .trim()
            .to_ascii_lowercase();
        let sh = match shell_kind.as_str() {
            "" | "bash" | "sh" | "zsh" | "dash" => sandbox::system_shell(),
            other => {
                return Err(format!(
                    "不支持的 shell 类型：{other}（Unix 可选：bash、sh）"
                ));
            }
        };
        // 若开启了持久 Bash 模式且当前未使用 per-command bwrap 文件沙箱，直接复用到同一 Bash 会话
        if matches!(shell_kind.as_str(), "" | "bash")
            && crate::tools::persistent_bash::is_enabled()
            && crate::sandbox::unix_sandbox_mode() == crate::sandbox::UnixSandboxMode::Off
        {
            let sid = crate::tools::task_session_id().unwrap_or_else(|| "default".to_string());
            let ws = cfg.workspace.clone();
            let cmd = command.to_string();
            let cancel = cfg.cancel.clone();
            let (out, was_reset) = spawn_blocking(move || {
                crate::tools::persistent_bash::run(&sid, &ws, &cmd, timeout_ms, cancel)
            })
            .await
            .map_err(|e| format!("持久 Bash 任务失败: {e}"))??;
            let mut text = if out.cancelled {
                format!(
                    "exit={} timed_out={} cancelled=true [persistent shell reset]\n",
                    out.exit_code.unwrap_or(0),
                    out.timed_out
                )
            } else if out.timed_out {
                format!(
                    "exit={} timed_out=true [persistent shell reset]\n",
                    out.exit_code.unwrap_or(0)
                )
            } else if was_reset {
                format!(
                    "exit={} timed_out=false [persistent shell exited and reset]\n",
                    out.exit_code.unwrap_or(0)
                )
            } else if out.exit_code == Some(141) {
                "exit=141 timed_out=false (SIGPIPE: 下游提前关闭管道，如 `cmd | head`，通常不是命令失败)\n"
                    .to_string()
            } else {
                format!("exit={} timed_out=false\n", out.exit_code.unwrap_or(0))
            };
            if !out.stdout.trim().is_empty() {
                text.push_str("--- stdout ---\n");
                text.push_str(out.stdout.trim_end());
                text.push('\n');
            }
            if !out.stderr.trim().is_empty() {
                text.push_str("--- stderr ---\n");
                text.push_str(out.stderr.trim_end());
                text.push('\n');
            }
            return Ok(cap_named("shell", text.trim_end(), cfg.max_chars));
        }
        (sh, command.to_string())
    };
    run_in_sandbox(cfg, exe, command_line, timeout_ms).await
}

#[cfg(test)]
mod tests {
    use super::encode_powershell_command;
    use base64::Engine as _;

    #[test]
    fn encode_powershell_command_roundtrips_utf16le_and_sets_exit_handling() {
        let cmd = "Write-Output '你好 \"世界\"'";
        let encoded = encode_powershell_command(cmd);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(bytes.len() % 2, 0);
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let decoded = String::from_utf16(&units).unwrap();
        assert!(decoded.contains(cmd), "{decoded}");
        assert!(decoded.contains("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8"));
        assert!(decoded.contains("if ($null -ne $LASTEXITCODE) { exit $LASTEXITCODE }"));
        assert!(decoded.contains("if (-not $?) { exit 1 }"));
    }
}
