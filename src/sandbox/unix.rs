//! Unix (Linux / macOS) 进程执行沙箱实现。
//!
//! 两层能力：
//! 1. **进程组整树击杀（默认始终开启）**：使用 `setsid()` 建立独立进程组，超时或取消时
//!    对整个进程组发送 `SIGTERM` → 宽限 200ms → `SIGKILL`，保证整棵子进程树被回收不留孤儿。
//! 2. **可选 Linux `bwrap` (bubblewrap) 文件系统隔离（借鉴 DSH `dsh-sandbox-local` / `dsh-bash-sandbox`）**：
//!    - `Off`（默认，兼容容器/Harbor）：仅做进程组隔离；
//!    - `Auto`：探测 `bwrap` 可用时自动启用 `WorkspaceWrite`，不可用时降级为进程组隔离；
//!    - `WorkspaceWrite`：根文件系统只读挂载，仅工作区目录与 `/tmp` 可写；无可用 `bwrap` 直接报
//!      `SANDBOX_UNAVAILABLE`，绝不静默降级裸跑；
//!    - `ReadOnly`：全盘只读挂载（仅 `/dev/null` 等设备节点可写）；无可用 `bwrap` 直接报错。

use std::{
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use super::{SandboxOutput, SandboxSpec};

const KILL_GRACE: Duration = Duration::from_millis(200);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// 父 shell 退出后等待 stdout/stderr 管道排空的上限：若后台守护进程继承了管道 fd，
/// 不能永久阻塞在 `read_to_end().join()` 上（2026-12-20 Runta `kv-store-grpc` 实测挂死）。
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(200);

/// Unix 沙箱隔离模式（默认 `Off` 保持 Harbor/Docker 容器兼容）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UnixSandboxMode {
    Off = 0,
    Auto = 1,
    WorkspaceWrite = 2,
    ReadOnly = 3,
}

impl UnixSandboxMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "off" | "none" | "full-access" | "unsandboxed" => Ok(Self::Off),
            "auto" => Ok(Self::Auto),
            "workspace-write" | "workspace" | "bwrap" => Ok(Self::WorkspaceWrite),
            "read-only" | "ro" => Ok(Self::ReadOnly),
            other => bail!(
                "不支持的 --sandbox 模式：{other}（可选：off | auto | workspace-write | read-only）"
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::WorkspaceWrite => "workspace-write",
            Self::ReadOnly => "read-only",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Auto,
            2 => Self::WorkspaceWrite,
            3 => Self::ReadOnly,
            _ => Self::Off,
        }
    }
}

static UNIX_SANDBOX_MODE: AtomicU8 = AtomicU8::new(UnixSandboxMode::Off as u8);
static BWRAP_PROBE_CACHE: OnceLock<std::result::Result<PathBuf, String>> = OnceLock::new();

pub fn set_unix_sandbox_mode(mode: UnixSandboxMode) {
    UNIX_SANDBOX_MODE.store(mode as u8, Ordering::SeqCst);
}

pub fn unix_sandbox_mode() -> UnixSandboxMode {
    UnixSandboxMode::from_u8(UNIX_SANDBOX_MODE.load(Ordering::SeqCst))
}

/// 在 PATH 与常见位置查找 `bwrap` 可执行文件。
pub fn detect_bwrap() -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join("bwrap");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for cand in ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"] {
        let p = PathBuf::from(cand);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// 真实探测 `bwrap` 在当前内核/容器下能否建立用户命名空间并执行命令（结果进程内缓存）。
pub fn probe_bwrap() -> std::result::Result<PathBuf, String> {
    BWRAP_PROBE_CACHE
        .get_or_init(|| {
            let Some(bwrap) = detect_bwrap() else {
                return Err(
                    "SANDBOX_UNAVAILABLE: 未找到 bubblewrap (`bwrap`) 可执行文件（Linux 可通过 `apt install bubblewrap` 安装）"
                        .to_string(),
                );
            };
            let out = Command::new(&bwrap)
                .args([
                    "--ro-bind",
                    "/",
                    "/",
                    "--dev",
                    "/dev",
                    "--proc",
                    "/proc",
                    "--die-with-parent",
                    "--",
                    "/bin/true",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output();
            match out {
                Ok(o) if o.status.success() => Ok(bwrap),
                Ok(o) => {
                    let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    Err(format!(
                        "SANDBOX_UNAVAILABLE: bwrap 探测失败（当前容器/内核可能禁用 user namespaces）：{stderr}"
                    ))
                }
                Err(e) => Err(format!("SANDBOX_UNAVAILABLE: 启动 bwrap 探测失败：{e}")),
            }
        })
        .clone()
}

/// 为 `bwrap` 组装隔离参数（纯函数，便于单测验证挂载顺序与边界）。
pub(crate) fn build_bwrap_args(
    mode: UnixSandboxMode,
    working_dir: &Path,
    shell: &Path,
    command_line: &str,
) -> Vec<String> {
    let ws = working_dir.display().to_string();
    let mut args: Vec<String> = vec![
        "--ro-bind".into(),
        "/".into(),
        "/".into(),
        "--dev".into(),
        "/dev".into(),
        "--proc".into(),
        "/proc".into(),
    ];
    match mode {
        UnixSandboxMode::WorkspaceWrite | UnixSandboxMode::Auto => {
            // 先挂 /tmp 为临时可写目录，再挂载工作区目录（即使工作区位于 /tmp 下也能保持真实可写）
            args.extend(["--tmpfs".into(), "/tmp".into()]);
            args.extend(["--bind".into(), ws.clone(), ws.clone()]);
        }
        UnixSandboxMode::ReadOnly => {
            // 只读模式：不给任何目录写权限（/dev/null 仍可写）
        }
        UnixSandboxMode::Off => {}
    }
    args.extend([
        "--chdir".into(),
        ws,
        "--die-with-parent".into(),
        "--".into(),
    ]);
    args.push(shell.display().to_string());
    if shell.file_name().and_then(|s| s.to_str()) == Some("bash") {
        args.extend([
            "--noprofile".into(),
            "--norc".into(),
            "-o".into(),
            "pipefail".into(),
        ]);
    }
    args.push("-c".into());
    args.push(command_line.to_string());
    args
}

/// 与 Windows `proc::register_path_dir` 对齐的运行期附加 PATH 目录列表。
static EXTRA_PATH_DIRS: OnceLock<RwLock<Vec<PathBuf>>> = OnceLock::new();

pub fn register_path_dir(dir: &Path) {
    let lock = EXTRA_PATH_DIRS.get_or_init(|| RwLock::new(Vec::new()));
    let mut dirs = lock.write().unwrap_or_else(|e| e.into_inner());
    if !dirs.iter().any(|d| d == dir) {
        dirs.push(dir.to_path_buf());
    }
}

/// Unix 下的系统命令目录（与 Windows `system_dir()` 签名对齐）。
#[allow(dead_code)]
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
fn shell_command(shell: &Path, command_line: &str) -> Command {
    let mut c = Command::new(shell);
    if shell.file_name().and_then(|s| s.to_str()) == Some("bash") {
        c.arg("--noprofile").arg("--norc").arg("-o").arg("pipefail");
    }
    c.arg("-c").arg(command_line);
    c
}

fn resolve_target_shell(spec: &SandboxSpec) -> PathBuf {
    if spec.application.as_os_str().is_empty() {
        return system_shell();
    }
    let exe_name = spec
        .application
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if matches!(exe_name, "bash" | "sh" | "zsh" | "dash") {
        spec.application.clone()
    } else {
        system_shell()
    }
}

pub(crate) fn spawn(spec: &SandboxSpec) -> Result<SandboxChild> {
    let target_shell = resolve_target_shell(spec);
    let mode = unix_sandbox_mode();

    let mut cmd = match mode {
        UnixSandboxMode::Off => shell_command(&target_shell, &spec.command_line),
        UnixSandboxMode::Auto => match probe_bwrap() {
            Ok(bwrap) => {
                let mut c = Command::new(bwrap);
                c.args(build_bwrap_args(
                    UnixSandboxMode::WorkspaceWrite,
                    &spec.working_dir,
                    &target_shell,
                    &spec.command_line,
                ));
                c
            }
            Err(_) => shell_command(&target_shell, &spec.command_line),
        },
        UnixSandboxMode::WorkspaceWrite | UnixSandboxMode::ReadOnly => {
            let bwrap = probe_bwrap().map_err(|e| anyhow::anyhow!(e))?;
            let mut c = Command::new(bwrap);
            c.args(build_bwrap_args(
                mode,
                &spec.working_dir,
                &target_shell,
                &spec.command_line,
            ));
            c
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_sandbox_mode_parses_aliases() {
        assert_eq!(UnixSandboxMode::parse("off").unwrap(), UnixSandboxMode::Off);
        assert_eq!(
            UnixSandboxMode::parse("auto").unwrap(),
            UnixSandboxMode::Auto
        );
        assert_eq!(
            UnixSandboxMode::parse("workspace-write").unwrap(),
            UnixSandboxMode::WorkspaceWrite
        );
        assert_eq!(
            UnixSandboxMode::parse("read-only").unwrap(),
            UnixSandboxMode::ReadOnly
        );
        assert!(UnixSandboxMode::parse("invalid").is_err());
    }

    #[test]
    fn build_bwrap_args_orders_tmpfs_before_workspace_bind() {
        let ws = Path::new("/tmp/my-ws");
        let sh = Path::new("/bin/bash");
        let args = build_bwrap_args(UnixSandboxMode::WorkspaceWrite, ws, sh, "echo ok");
        let tmpfs_pos = args.iter().position(|a| a == "--tmpfs").unwrap();
        let bind_pos = args.iter().position(|a| a == "--bind").unwrap();
        assert!(
            tmpfs_pos < bind_pos,
            "workspace 在 /tmp 下时必须先 --tmpfs /tmp 再 --bind workspace"
        );
        assert!(args.contains(&"--die-with-parent".to_string()));
        assert!(args.contains(&"pipefail".to_string()));

        let ro_args = build_bwrap_args(UnixSandboxMode::ReadOnly, ws, sh, "ls");
        assert!(!ro_args.contains(&"--bind".to_string()));
        assert!(!ro_args.contains(&"--tmpfs".to_string()));
    }
}
