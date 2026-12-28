//! 执行沙箱
//!
//! Job Objects 管进程树生命周期与资源上限（kill-on-close 团灭、内存/进程数/CPU 上限、UI 限制），
//! 受限 token 管权限面（剥光全部特权 + 受限 SID 白名单）。真实隔离、不依赖管理员权限。
//! 同步阻塞实现：工具层接入时用 tokio::task::spawn_blocking 包裹调用。
//!
//! 留口：网络出向限制目前只有 appcontainer 档的能力 SID 路径（默认断网）；
//! restricted 档不隔离网络，要真断网需另接防火墙/驱动层（未做）。

#[cfg(windows)]
mod appcontainer;
pub mod backend;
#[cfg(windows)]
pub(crate) mod job;
#[cfg(windows)]
pub mod probes;
#[cfg(not(windows))]
pub mod probes {
    use super::SandboxLimits;
    pub struct ProbeResult {
        pub name: &'static str,
        pub ok: bool,
        pub detail: String,
    }
    pub fn run_fast_suite(_cfg: &crate::config::SandboxConfig) -> Vec<ProbeResult> {
        vec![]
    }
    pub fn run_fast_suite_for_tier(
        _tier: &dyn super::backend::SandboxTier,
        _limits: SandboxLimits,
    ) -> Vec<ProbeResult> {
        vec![]
    }
    pub fn canary_unsandboxed(_limits: SandboxLimits) -> ProbeResult {
        ProbeResult {
            name: "echo",
            ok: true,
            detail: "unix headless".to_string(),
        }
    }
    pub fn effective_tier(
        _cfg: &crate::config::SandboxConfig,
        _unsandboxed: bool,
    ) -> Box<dyn super::backend::SandboxTier> {
        Box::new(super::backend::UnsandboxedTier)
    }
    pub struct TierReport {
        pub requested: String,
        pub effective: String,
        pub label: String,
        pub describe: String,
        pub fallback_reason: Option<String>,
        pub probes: Vec<ProbeResult>,
        pub probed_at_ms: u64,
    }
    impl TierReport {
        pub fn to_json(&self) -> serde_json::Value {
            serde_json::json!({
                "requested": self.requested,
                "effective": self.effective,
                "label": self.label,
                "describe": self.describe,
                "fallback_reason": self.fallback_reason,
                "probes": self.probes.iter().map(|p| serde_json::json!({
                    "name": p.name, "ok": p.ok, "detail": p.detail
                })).collect::<Vec<_>>(),
                "probed_at_ms": self.probed_at_ms,
            })
        }
    }
    pub fn cached_tier_report(
        _cfg: &crate::config::SandboxConfig,
        _unsandboxed: bool,
        _refresh: bool,
    ) -> TierReport {
        #[cfg(unix)]
        {
            let mode = super::unix::unix_sandbox_mode();
            let bwrap_probe = super::unix::probe_bwrap();
            let (effective, label, describe, fallback) = match (mode, bwrap_probe) {
                (super::unix::UnixSandboxMode::ReadOnly, Ok(_)) => (
                    "bwrap-ro",
                    "Linux bwrap (只读)",
                    "bubblewrap 全盘只读挂载 + 独立进程组超时击杀",
                    None,
                ),
                (super::unix::UnixSandboxMode::WorkspaceWrite, Ok(_))
                | (super::unix::UnixSandboxMode::Auto, Ok(_)) => (
                    "bwrap-ws",
                    "Linux bwrap (工作区可写)",
                    "bubblewrap 根只读 + 仅工作区与 /tmp 可写 + 独立进程组超时击杀",
                    None,
                ),
                (super::unix::UnixSandboxMode::Auto, Err(reason)) => (
                    "unix",
                    "Unix 进程组（bwrap 不可用回退）",
                    "bash/sh + setsid/killpg 进程组超时整树击杀",
                    Some(reason),
                ),
                (
                    super::unix::UnixSandboxMode::WorkspaceWrite
                    | super::unix::UnixSandboxMode::ReadOnly,
                    Err(reason),
                ) => (
                    "unavailable",
                    "bwrap 不可用",
                    "已要求文件系统沙箱但 bwrap 探测失败",
                    Some(reason),
                ),
                (super::unix::UnixSandboxMode::Off, _) => (
                    "unix",
                    "Unix 进程组",
                    "bash/sh + setsid/killpg 进程组超时整树击杀",
                    None,
                ),
            };
            return TierReport {
                requested: mode.as_str().into(),
                effective: effective.into(),
                label: label.into(),
                describe: describe.into(),
                fallback_reason: fallback,
                probes: vec![],
                probed_at_ms: 0,
            };
        }
        #[cfg(not(unix))]
        TierReport {
            requested: "unix".into(),
            effective: "unix".into(),
            label: "Unix 进程组".into(),
            describe: "bash/sh + setsid/killpg 进程组超时整树击杀".into(),
            fallback_reason: None,
            probes: vec![],
            probed_at_ms: 0,
        }
    }
}
#[cfg(windows)]
mod proc;
#[cfg(windows)]
mod token;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as proc;

pub use proc::{SandboxChild, register_path_dir};
#[cfg(unix)]
pub use unix::{
    UnixSandboxMode, detect_bwrap, probe_bwrap, set_unix_sandbox_mode, unix_sandbox_mode,
};

/// 沙箱整树 CPU 硬上限的固定值（单核百分比）：「设置一个合适
/// 的数值然后不留」——可调滑块（sandbox_cpu_percent 设置键）已撤，这个值直接生效。
/// 80 = 单核八成、留两成兜底交互响应；改它是一个代码决定，不再面向用户。
pub const SANDBOX_CPU_PERCENT: u32 = 80;

/// 沙箱资源上限（config.toml [sandbox]；cpu_percent 现为固定值，见 SANDBOX_CPU_PERCENT）。
#[derive(Debug, Clone, Copy)]
pub struct SandboxLimits {
    /// 墙钟超时：到点整树击杀
    pub timeout_ms: u32,
    /// 单进程 commit 内存上限（MB）
    pub memory_mb: u32,
    /// 进程树内活跃进程数上限
    pub active_processes: u32,
    /// 整树 CPU 硬上限（单核的百分比，0 = 不限；调用方传 SANDBOX_CPU_PERCENT）
    pub cpu_percent: u32,
}

/// 一次受限拉起的完整描述（持有所有权，构造方便）。
/// 派生 Clone：tier.spawn 内部按档位归一标志位时要基于调用方的 spec 出副本。
#[derive(Clone)]
pub struct SandboxSpec {
    /// exe 绝对路径（如 C:\Windows\System32\cmd.exe）
    pub application: std::path::PathBuf,
    /// 完整命令行（首 token 为 application 的带引号路径）
    pub command_line: String,
    /// 工作目录（必须已存在）
    pub working_dir: std::path::PathBuf,
    pub limits: SandboxLimits,
    /// true=权限笼（受限 token + 白名单环境 + 资源/UI 上限）；
    /// false=本机直跑（完整用户 token + 继承父环境，仅留超时团灭保险丝）
    pub restricted: bool,
    /// 019：AppContainer 模式（LowBox token + 能力 SID；restricted 被忽略）
    pub appcontainer: bool,
    /// 019：AppContainer 网络出向（false=断网；true=授予 INTERNET_CLIENT 能力）
    pub allow_network: bool,
    /// 用户点「停止」时置位：wait 期间轮询它，置位立即整树击杀子进程
    /// （2026-11-02 审计：exec_with_cancel 只丢 future，spawn_blocking 里的进程
    /// 会继续跑到超时，停止/回滚后旧命令还在写文件）。
    pub cancel: Option<std::sync::Arc<crate::core::cancel::CancelFlag>>,
}

/// 一次受限运行的产出。
pub struct SandboxOutput {
    pub exit_code: Option<u32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub stdout: String,
    pub stderr: String,
}

impl SandboxOutput {
    /// 正常退出且退出码为 0（工具层判定用）。
    #[allow(dead_code)]
    pub fn ok(&self) -> bool {
        !self.timed_out && !self.cancelled && self.exit_code == Some(0)
    }
}

/// 系统目录下的 cmd.exe 绝对路径（Windows 探针 / shell 工具用；Unix 下返回 /bin/sh）。
pub fn system_cmd() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        proc::system_dir().join("cmd.exe")
    }
    #[cfg(unix)]
    {
        unix::system_shell()
    }
}

/// Unix 下的默认 shell（优先 bash，回退 sh）。
#[cfg(unix)]
pub fn system_shell() -> std::path::PathBuf {
    unix::system_shell()
}

/// 探测本机 PowerShell 可执行文件：优先 `pwsh.exe`（PowerShell 7+），缺失时回退系统 `powershell.exe`（5.1）。
#[cfg(windows)]
pub fn system_powershell() -> std::path::PathBuf {
    static PS_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PS_PATH
        .get_or_init(|| {
            if let Some(paths) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&paths) {
                    let cand = dir.join("pwsh.exe");
                    if cand.is_file() {
                        return cand;
                    }
                }
            }
            proc::system_dir()
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .clone()
}

/// 拉起受限进程树；返回可 wait 的句柄。Drop 即团灭。
/// shell 工具接入；探针与测试已在用（bin 构建不链接测试代码故此处告警）。
#[allow(dead_code)]
pub fn spawn(spec: &SandboxSpec) -> anyhow::Result<SandboxChild> {
    proc::spawn(spec)
}

/// spawn + 等待到退出（或超时团灭）。阻塞调用，见模块注释。
#[allow(dead_code)]
pub fn run(spec: &SandboxSpec) -> anyhow::Result<SandboxOutput> {
    let timeout = spec.limits.timeout_ms;
    proc::spawn(spec)?.wait(timeout)
}
