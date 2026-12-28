//! Pawch Agent 共享库：供桌面服务二进制（`pawch-agent`）与 Linux/跨平台无头评测 CLI（`pawch-headless`）共用。

pub mod android;
pub mod artifacts;
pub mod bg_tasks;
pub mod bootstrap;
pub mod browser;
pub mod compact;
pub mod computer;
pub mod config;
pub mod context;
pub mod core;
pub mod db;
pub mod doctext;
pub mod fsx;
pub mod gateway;
pub mod hooks;
pub mod jobguard;
pub mod mcp;
pub mod memory;
pub mod observability;
pub mod plugin;
pub mod recovery;
pub mod sandbox;
pub mod schedule;
pub mod server;
pub mod service;
pub mod session;
pub mod skills;
pub mod storage;
pub mod tools;
pub mod usage;
pub mod worktree;

/// 非 Windows 平台的 `Command::creation_flags(0x0800_0000)` 空实现，
/// 让跨平台模块无需在每个调用点重复包 `#[cfg(windows)]`。
#[cfg(not(windows))]
pub mod unix_cmd {
    pub trait CommandExt {
        fn creation_flags(&mut self, _flags: u32) -> &mut Self {
            self
        }
    }
    impl CommandExt for std::process::Command {}
    impl CommandExt for tokio::process::Command {}
}
