//! search 工具：ripgrep 优先、纯 Rust 文本遍历兜底的工作区内容搜索。
//!
//! - 自由上下文行范围：`context_lines` / `before_lines` / `after_lines`（0..=100，模型可按需取几行或几十行）；
//! - 路径过滤 `glob`（如 `*.rs`、`web/src/**/*.svelte`）与每文件命中上限 `max_matches`（1..=200）；
//! - 纯 Rust 兜底按 NUL 字节自动跳过图片/压缩包等二进制文件，同样支持上下文行与 glob（不再用 findstr 扫出 PNG 乱码）。

use super::*;

#[cfg(not(windows))]
use crate::unix_cmd::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const MAX_CONTEXT_LINES: usize = 100;
const MAX_FALLBACK_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FALLBACK_OUTPUT_LINES: usize = 1200;

/// ripgrep 可用性（父进程 PATH 里找一次）。
pub(crate) fn rg_available() -> bool {
    static RG: OnceLock<bool> = OnceLock::new();
    *RG.get_or_init(|| {
        std::process::Command::new("rg")
            .arg("--version")
            .creation_flags(0x0800_0000) // 不闪控制台窗口
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

pub(crate) fn search(
    ws: &Path,
    args: &str,
    max_chars: usize,
    unconfined: bool,
) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let query = v
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("缺少 query 参数")?;
    let glob = v
        .get("glob")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let context_lines = v
        .get("context_lines")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(MAX_CONTEXT_LINES));
    let before_lines = v
        .get("before_lines")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(MAX_CONTEXT_LINES))
        .or(context_lines)
        .unwrap_or(0);
    let after_lines = v
        .get("after_lines")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(MAX_CONTEXT_LINES))
        .or(context_lines)
        .unwrap_or(0);
    let max_matches = v
        .get("max_matches")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 200) as usize;

    let sub = v.get("path").and_then(Value::as_str).unwrap_or(".");
    let target = resolve_readable_path(ws, sub, unconfined)?;
    // 统一用 canonicalize 后的工作区根计算相对路径，杜绝 Windows 输出 `//?/C:/...` UNC 丑路径；
    // 除非用户显式指定搜 `.agent`，否则默认跳过避免 Pawch 内部日志/截图污染搜索结果。
    let ws_canon = std::fs::canonicalize(ws).unwrap_or_else(|_| ws.to_path_buf());
    let explicit_agent = sub
        .replace('\\', "/")
        .split('/')
        .any(|seg| seg.eq_ignore_ascii_case(".agent"));

    if rg_available() {
        let mut cmd = Command::new("rg");
        cmd.args(["-n", "--no-heading", "-m", &max_matches.to_string()]);
        if before_lines > 0 && before_lines == after_lines {
            cmd.arg(format!("-C{before_lines}"));
        } else {
            if before_lines > 0 {
                cmd.arg(format!("-B{before_lines}"));
            }
            if after_lines > 0 {
                cmd.arg(format!("-A{after_lines}"));
            }
        }
        if !explicit_agent {
            cmd.arg("--glob=!.agent/**");
        }
        if let Some(g) = glob {
            // `--glob=<pattern>` 单参数写法防止 pattern 被当其他 flag 解析
            cmd.arg(format!("--glob={g}"));
        }
        let rg_target = target.strip_prefix(&ws_canon).unwrap_or(&target);
        let rg_arg = if rg_target.as_os_str().is_empty() {
            Path::new(".")
        } else {
            rg_target
        };
        // `-e` 显式声明模式：query 以 `-` 开头时（`--pre=del.exe` 这类）
        // 裸传会被 rg 当选项解析——`--pre` 会导致借搜索通道执行任意命令（2026-10-08 修）
        cmd.args(["-e", query])
            .arg(rg_arg)
            .current_dir(&ws_canon)
            .stdin(Stdio::null())
            .creation_flags(0x0800_0000);
        let output = cmd.output().map_err(|e| format!("启动搜索失败: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        if text.trim().is_empty() {
            if !err.trim().is_empty() {
                return Err(cap(err.trim(), 500));
            }
            return Ok("（无匹配）".to_string());
        }
        return Ok(cap_named("search", text.trim_end(), max_chars));
    }

    // 纯 Rust 兜底搜索（无 rg 环境）：按 NUL 字节自动跳过二进制/图片文件，
    // 完整支持 context_lines / before_lines / after_lines / glob / max_matches。
    let text = fallback_search(
        &ws_canon,
        &target,
        query,
        glob,
        before_lines,
        after_lines,
        max_matches,
        explicit_agent,
    );
    if text.is_empty() {
        return Ok("（无匹配）".to_string());
    }
    Ok(cap_named("search", &text, max_chars))
}

#[allow(clippy::too_many_arguments)]
fn fallback_search(
    ws: &Path,
    target: &Path,
    query: &str,
    glob: Option<&str>,
    before: usize,
    after: usize,
    max_matches: usize,
    include_agent_dir: bool,
) -> String {
    let needle = query.to_lowercase();
    let mut files = Vec::new();
    if target.is_file() {
        files.push(target.to_path_buf());
    } else {
        collect_text_candidates(ws, target, glob, include_agent_dir, &mut files, 5000);
    }

    let mut out_lines: Vec<String> = Vec::new();
    for path in files {
        if out_lines.len() >= MAX_FALLBACK_OUTPUT_LINES {
            break;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_FALLBACK_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // 同 ripgrep：前 8KB 含 NUL 字节即视为二进制（跳过 PNG/ZIP/EXE 等），杜绝乱码命中
        if bytes.iter().take(8192).any(|&b| b == 0) {
            continue;
        }
        let Ok(content) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let lines: Vec<&str> = content.lines().collect();
        let mut hit_indices = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            if line.to_lowercase().contains(&needle) {
                hit_indices.push(idx);
                if hit_indices.len() >= max_matches {
                    break;
                }
            }
        }
        if hit_indices.is_empty() {
            continue;
        }
        let rel = path
            .strip_prefix(ws)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let rel = rel.strip_prefix("//?/").unwrap_or(&rel);
        let hit_set: std::collections::HashSet<usize> = hit_indices.iter().copied().collect();
        let mut last_emitted: Option<usize> = None;
        for &hi in &hit_indices {
            if out_lines.len() >= MAX_FALLBACK_OUTPUT_LINES {
                break;
            }
            let start = hi.saturating_sub(before);
            let end = (hi + after).min(lines.len().saturating_sub(1));
            if let Some(prev) = last_emitted
                && start > prev + 1
                && (before > 0 || after > 0)
            {
                out_lines.push("--".to_string());
            }
            let from = last_emitted.map(|p| start.max(p + 1)).unwrap_or(start);
            for (i, line) in lines.iter().enumerate().take(end + 1).skip(from) {
                let sep = if hit_set.contains(&i) { ':' } else { '-' };
                out_lines.push(format!("{rel}{sep}{}{sep}{line}", i + 1));
                last_emitted = Some(i);
                if out_lines.len() >= MAX_FALLBACK_OUTPUT_LINES {
                    break;
                }
            }
        }
    }
    out_lines.join("\n")
}

fn collect_text_candidates(
    ws: &Path,
    dir: &Path,
    glob: Option<&str>,
    include_agent_dir: bool,
    out: &mut Vec<std::path::PathBuf>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if out.len() >= limit {
            break;
        }
        let p = entry.path();
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if p.is_dir() {
            if (!include_agent_dir && name_s.eq_ignore_ascii_case(".agent"))
                || matches!(
                    name_s.as_ref(),
                    ".git"
                        | "node_modules"
                        | "target"
                        | "dist"
                        | "__pycache__"
                        | ".next"
                        | ".attachments"
                        | "screenshots"
                )
            {
                continue;
            }
            collect_text_candidates(ws, &p, glob, include_agent_dir, out, limit);
        } else if p.is_file() {
            let rel = p
                .strip_prefix(ws)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if let Some(g) = glob
                && !simple_glob_match(g, &rel)
                && !simple_glob_match(g, &name_s)
            {
                continue;
            }
            out.push(p);
        }
    }
}

fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.replace('\\', "/");
    let t = text.replace('\\', "/");
    let (pb, tb) = (p.as_bytes(), t.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < tb.len() {
        if pi < pb.len() && (pb[pi] == b'?' || pb[pi].eq_ignore_ascii_case(&tb[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < pb.len() && pb[pi] == b'*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < pb.len() && pb[pi] == b'*' {
        pi += 1;
    }
    pi == pb.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_rejects_option_injection_in_query() {
        let ws = std::env::temp_dir().join(format!("agent-search-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("a.txt"), "hello world\n--pre=echo\n").unwrap();
        let res = search(&ws, r#"{"query":"--pre=echo"}"#, 1000, false).unwrap();
        assert!(res.contains("--pre=echo"), "got: {res}");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn search_supports_context_lines_glob_and_skips_binary() {
        let ws = std::env::temp_dir().join(format!("agent-search-ctx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(ws.join("sub")).unwrap();
        let mut lines = String::new();
        for i in 1..=30 {
            if i == 15 {
                lines.push_str("line-15-TARGET-NEEDLE\n");
            } else {
                lines.push_str(&format!("line-{i:02}-filler\n"));
            }
        }
        std::fs::write(ws.join("sub").join("demo.rs"), &lines).unwrap();
        std::fs::write(ws.join("sub").join("other.txt"), "TARGET-NEEDLE\n").unwrap();
        // 含 NUL 字节的伪造 PNG 二进制文件：绝不该被搜出乱码
        std::fs::write(
            ws.join("sub").join("fake.png"),
            b"\x89PNG\r\n\x1a\n\x00TARGET-NEEDLE\x00",
        )
        .unwrap();
        // 内部 .agent 日志：默认不应污染工作区搜索
        std::fs::create_dir_all(ws.join(".agent").join("memory")).unwrap();
        std::fs::write(
            ws.join(".agent").join("memory").join("events.log"),
            "TARGET-NEEDLE\n",
        )
        .unwrap();

        // 纯 Rust 兜底测试：跳过二进制与 .agent、支持 glob 与自由上下文行、输出干净相对路径
        let ws_canon = std::fs::canonicalize(&ws).unwrap();
        let fb = fallback_search(
            &ws_canon,
            &ws_canon,
            "TARGET-NEEDLE",
            Some("*.rs"),
            5,
            5,
            50,
            false,
        );
        assert!(fb.contains("sub/demo.rs:15:line-15-TARGET-NEEDLE"), "{fb}");
        assert!(!fb.contains("//?/"), "不应泄漏 Windows UNC 前缀: {fb}");
        assert!(fb.contains("sub/demo.rs-10-line-10-filler"), "{fb}");
        assert!(fb.contains("sub/demo.rs-20-line-20-filler"), "{fb}");
        assert!(!fb.contains("other.txt"), "glob 应过滤 txt: {fb}");
        assert!(!fb.contains("fake.png"), "应自动跳过二进制文件: {fb}");
        assert!(
            !fb.contains("events.log"),
            "默认应跳过 .agent 内部日志: {fb}"
        );

        // 完整 search 入口
        let ctx = search(
            &ws,
            r#"{"query":"TARGET-NEEDLE","context_lines":10,"glob":"*.rs"}"#,
            8000,
            false,
        )
        .unwrap();
        assert!(
            ctx.contains("line-05-filler"),
            "应包含前 10 行上下文: {ctx}"
        );
        assert!(
            ctx.contains("line-25-filler"),
            "应包含后 10 行上下文: {ctx}"
        );
        assert!(!ctx.contains("//?/"), "不应泄漏 Windows UNC 前缀: {ctx}");
        assert!(!ctx.contains("fake.png"), "不应命中二进制: {ctx}");
        assert!(!ctx.contains("events.log"), "默认不应命中 .agent: {ctx}");

        let _ = std::fs::remove_dir_all(&ws);
    }
}
