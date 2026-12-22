//! Unix (Linux / macOS) 进程执行沙箱实现。
//!
//! 使用 `setsid()` 建立独立进程组，超时或取消时对整个进程组发送
//! `SIGTERM` → 宽限 200ms → `SIGKILL`，保证整棵子进程树被回收不留孤儿。
//! 与 Windows 端 `proc.rs` 保持相同的对外签名（`SandboxChild` / `spawn` / `system_dir`）。

use std::{
    io::Read,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock, RwLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::{SandboxOutput, SandboxSpec};

const KILL_GRACE: Duration = Duration::from_millis(200);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// 父 shell 退出后等待 stdout/stderr 管道排空的上限：若后台守护进程继承了管道 fd，
/// 不能永久阻塞在 `read_to_end().join()` 上（2026-12-20 Runta `kv-store-grpc` 实测挂死）。
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(200);

/// 与 Windows `proc::register_path_dir` 对齐的运行期附加 PATH 目录列表。
static EXTRA_PATH_DIRS: OnceLock<RwLock<Vec<PathBuf>>> = OnceLock::new();

pub fn register_path_dir(dir: &std::path::Path) {
    let lock = EXTRA_PATH_DIRS.get_or_init(|| RwLock::new(Vec::new()));
    let mut dirs = lock.write().unwrap_or_else(|e| e.into_inner());
    if !dirs.iter().any(|d| d == dir) {
        dirs.push(dir.to_path_buf());
    }
}

/// Unix 下的系统命令目录（与 Windows `system_dir()` 签名对齐）。
pub(crate) fn system_dir() -> PathBuf {
    PathBuf::from("/bin")
}

/// 受控 Unix 子进程句柄（Drop 时整组击杀）。
pub struct SandboxChild {
    child: Option<std::process::Child>,
    pgid: i32,
    stdout_buf: Arc<Mutex<Vec<u8>>>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    stdout_done: Option<mpsc::Receiver<()>>,
    stderr_done: Option<mpsc::Receiver<()>>,
    cancel: Option<Arc<crate::core::cancel::CancelFlag>>,
}

impl SandboxChild {
    /// 等待子进程退出、超时或取消；超时/取消会向整个进程组发 SIGTERM→SIGKILL。
    pub fn wait(mut self, timeout_ms: u32) -> Result<SandboxOutput> {
        let mut child = self.child.take().context("SandboxChild already waited")?;
        let start = Instant::now();
        let timeout = Duration::from_millis(timeout_ms as u64);
        let mut timed_out = false;
        let mut cancelled = false;

        let status = loop {
            if let Some(flag) = &self.cancel
                && flag.is_set()
            {
                cancelled = true;
                kill_process_group(self.pgid);
                break child.wait().ok();
            }
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        timed_out = true;
                        kill_process_group(self.pgid);
                        break child.wait().ok();
                    }
                    thread::sleep(POLL_INTERVAL);
                }
                Err(_) => break None,
            }
        };

        // 最多等 PIPE_DRAIN_GRACE 排空剩余缓冲；后台进程若继承了管道 fd，不再永久卡死。
        if let Some(rx) = self.stdout_done.take() {
            let _ = rx.recv_timeout(PIPE_DRAIN_GRACE);
        }
        if let Some(rx) = self.stderr_done.take() {
            let _ = rx.recv_timeout(PIPE_DRAIN_GRACE);
        }
        let stdout_bytes = self
            .stdout_buf
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let stderr_bytes = self
            .stderr_buf
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        Ok(SandboxOutput {
            exit_code: status.and_then(|s| s.code().map(|c| c as u32)),
            timed_out,
            cancelled,
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        })
    }
}

impl Drop for SandboxChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_process_group(self.pgid);
            let _ = child.wait();
        }
    }
}

fn kill_process_group(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    unsafe {
        libc::killpg(pgid, libc::SIGTERM);
    }
    thread::sleep(KILL_GRACE);
    unsafe {
        libc::killpg(pgid, libc::SIGKILL);
    }
}

/// 按 `SandboxSpec` 拉起 Unix 子进程。
///
/// 统一经 `shell_command` 调用：bash 会附加 `--noprofile --norc -o pipefail -c`，
/// 避免 `cmd | tail` 把上游失败退出码吞成 0；其余 shell（sh / zsh / dash）仅加 `-c`。
/// 注意 `pipefail` 下下游提前关闭管道（如 `cmd | head`）会返回 exit 141（SIGPIPE），
/// 由 `tools/shell.rs` 在输出头标注提示，不掩盖退出码。
fn shell_command(shell: &std::path::Path, command_line: &str) -> Command {
    let mut c = Command::new(shell);
    if shell.file_name().and_then(|s| s.to_str()) == Some("bash") {
        c.arg("--noprofile").arg("--norc").arg("-o").arg("pipefail");
    }
    c.arg("-c").arg(command_line);
    c
}

pub(crate) fn spawn(spec: &SandboxSpec) -> Result<SandboxChild> {
    let mut cmd = if spec.application.as_os_str().is_empty() {
        shell_command(&system_shell(), &spec.command_line)
    } else {
        let exe_name = spec
            .application
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if matches!(exe_name, "bash" | "sh" | "zsh" | "dash") {
            shell_command(&spec.application, &spec.command_line)
        } else {
            shell_command(&system_shell(), &spec.command_line)
        }
    };

    cmd.current_dir(&spec.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // 附加运行期 PATH 目录（如有）
    if let Some(lock) = EXTRA_PATH_DIRS.get() {
        let extra = lock.read().unwrap_or_else(|e| e.into_inner());
        if !extra.is_empty() {
            let cur = std::env::var_os("PATH").unwrap_or_default();
            let mut parts: Vec<PathBuf> = extra.clone();
            parts.extend(std::env::split_paths(&cur));
            if let Ok(joined) = std::env::join_paths(parts) {
                cmd.env("PATH", joined);
            }
        }
    }

    // 自建进程组，方便超时/取消时整树击杀
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn unix command failed: {:?}", spec.application))?;
    let pgid = child.id() as i32;

    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stdout_done = child
        .stdout
        .take()
        .map(|pipe| spawn_pipe_reader(pipe, stdout_buf.clone()));
    let stderr_done = child
        .stderr
        .take()
        .map(|pipe| spawn_pipe_reader(pipe, stderr_buf.clone()));

    Ok(SandboxChild {
        child: Some(child),
        pgid,
        stdout_buf,
        stderr_buf,
        stdout_done,
        stderr_done,
        cancel: spec.cancel.clone(),
    })
}

fn spawn_pipe_reader<R: Read + Send + 'static>(
    mut pipe: R,
    buf: Arc<Mutex<Vec<u8>>>,
) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if let Ok(mut b) = buf.lock() {
                b.extend_from_slice(&chunk[..n]);
            }
        }
        let _ = tx.send(());
    });
    rx
}

/// 优先 `/bin/bash`，缺失时回退 `/bin/sh`。
pub fn system_shell() -> PathBuf {
    for cand in ["/bin/bash", "/usr/bin/bash", "/bin/sh", "/usr/bin/sh"] {
        let p = PathBuf::from(cand);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from("sh")
}
