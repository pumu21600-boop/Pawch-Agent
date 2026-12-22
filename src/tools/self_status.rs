//! self_status：一次读全本应用自身的状态（只读）。
//!
//! 为什么不塞系统提示：路径/版本是稳定的，功能开关、数量、时间会变；每次变都改
//! system 前缀会把缓存区整段作废。静态的路径放在 `turn_system_prompt` 的【本机位置】，
//! 其余半静态/诊断信息走这个工具，模型问「开了哪些功能/环境怎样/有多少插件」时一次拿全。

use serde_json::{Value, json};

use super::ExecConfig;

pub(crate) fn run(cfg: &ExecConfig) -> Result<String, String> {
    let install = crate::config::app_root();
    let data = crate::config::data_root();
    let config = crate::config::load(&install.join("config.toml")).ok();
    let port = {
        let active = crate::server::port::active_http_port();
        if active != 0 {
            active
        } else {
            config.as_ref().map(|c| c.server.port).unwrap_or(0)
        }
    };

    let settings = crate::config::settings::shared_settings()
        .map(|h| h.read().unwrap_or_else(|e| e.into_inner()).clone());

    let features = settings
        .as_ref()
        .and_then(|s| serde_json::to_value(&s.features).ok())
        .unwrap_or(Value::Null);
    let compact = settings.as_ref().map(|s| {
        json!({
            "enabled": s.compact_enabled,
            "percent": s.compact_percent,
        })
    });
    let settings_counts = settings.as_ref().map(|s| {
        json!({
            "configs": s.configs.len(),
            "mcp_servers": s.mcp_servers.len(),
            "schedules": s.schedules.len(),
            "disabled_plugins": s.disabled_plugins.len(),
            "disabled_skills": s.disabled_skills.len(),
        })
    });

    let counts = json!({
        "skill_dirs": dir_count(&data.join("skills")) + dir_count(&install.join("skills")),
        "plugin_dirs": dir_count(&data.join("plugins")) + dir_count(&install.join("plugins")),
        "settings": settings_counts,
    });

    let sandbox = serde_json::to_value(&cfg.sandbox).unwrap_or(Value::Null);
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "install_dir": install.display().to_string(),
        "data_dir": data.display().to_string(),
        "config_path": install.join("config.toml").display().to_string(),
        "settings_path": data.join("settings.json").display().to_string(),
        "port": port,
        "workspace": cfg.workspace.display().to_string(),
        "fs_unconfined": cfg.fs_unconfined,
        "unsandboxed": cfg.unsandboxed,
        "sandbox": sandbox,
        "features": features,
        "compact": compact,
        "counts": counts,
        "env": {
            "os": std::env::consts::OS,
            "host": std::env::var("COMPUTERNAME").unwrap_or_default(),
            "user": std::env::var("USERNAME").unwrap_or_default(),
            "git": git_version(),
        },
        "time": chrono::Local::now().to_rfc3339(),
    })
    .to_string())
}

fn dir_count(p: &std::path::Path) -> usize {
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .count()
}

fn git_version() -> String {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    std::process::Command::new("git")
        .arg("--version")
        .creation_flags(0x0800_0000)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "未安装".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_has_core_fields() {
        let cfg = ExecConfig {
            sandbox: crate::config::SandboxConfig::default(),
            max_chars: 8000,
            unsandboxed: false,
            fs_unconfined: false,
            cpu_percent: 0,
            workspace: std::env::temp_dir(),
            cancel: None,
            ask: None,
        };
        let v: Value = serde_json::from_str(&run(&cfg).expect("self_status")).expect("json");
        for key in [
            "version",
            "install_dir",
            "data_dir",
            "config_path",
            "settings_path",
            "workspace",
            "time",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
    }
}
