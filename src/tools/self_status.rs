//! self_status：统一只读总账（按 `topic` 切片查询）。
//!
//! 系统提示词瘦身后，版本号、安装/数据目录及子目录说明、工作区路径、功能开关（含 `features.self_mod`）、
//! 技能索引、插件/UI 面板清单、MCP、定时任务与会话列表均不再硬塞进 `system`，统一由本工具按需切片读取。

use serde_json::{Value, json};

use crate::config::settings::Settings;

use super::ExecConfig;

pub const TOPICS: &[&str] = &[
    "summary",
    "workspace",
    "paths",
    "settings",
    "skills",
    "plugins",
    "mcp",
    "schedules",
    "ui",
    "sessions",
    "usage",
    "all",
];

pub(crate) fn run(cfg: &ExecConfig, args: &str) -> Result<String, String> {
    let v: Value = if args.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?
    };
    let topic = v
        .get("topic")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("summary")
        .to_ascii_lowercase();

    let out = match topic.as_str() {
        "summary" => slice_summary(cfg),
        "workspace" => slice_workspace(cfg),
        "paths" => slice_paths(),
        "settings" => slice_settings(),
        "skills" => slice_skills(),
        "plugins" => slice_plugins(),
        "mcp" => slice_mcp(),
        "schedules" => slice_schedules(),
        "ui" => slice_ui(),
        "sessions" => slice_sessions(),
        "usage" => slice_usage(),
        "all" => json!({
            "summary": slice_summary(cfg),
            "workspace": slice_workspace(cfg),
            "paths": slice_paths(),
            "settings": slice_settings(),
            "skills": slice_skills(),
            "plugins": slice_plugins(),
            "mcp": slice_mcp(),
            "schedules": slice_schedules(),
            "ui": slice_ui(),
            "sessions": slice_sessions(),
            "usage": slice_usage(),
        }),
        other => {
            return Err(format!(
                "未知 topic: {other:?}（可选：{}）",
                TOPICS.join(" / ")
            ));
        }
    };
    Ok(super::cap_named(
        "self_status",
        &out.to_string(),
        cfg.max_chars.max(12_000),
    ))
}

fn load_settings() -> Option<Settings> {
    crate::config::settings::shared_settings()
        .map(|h| h.read().unwrap_or_else(|e| e.into_inner()).clone())
}

fn active_port() -> u16 {
    let active = crate::server::port::active_http_port();
    if active != 0 {
        return active;
    }
    let install = crate::config::app_root();
    crate::config::load(&install.join("config.toml"))
        .ok()
        .map(|c| c.server.port)
        .unwrap_or(0)
}

fn key_hint_of(key: Option<String>) -> String {
    key.as_ref()
        .map(|k| {
            let n = k.chars().count();
            if n > 4 {
                k.chars().skip(n - 4).collect::<String>()
            } else {
                k.clone()
            }
        })
        .unwrap_or_default()
}

fn slice_summary(cfg: &ExecConfig) -> Value {
    let settings = load_settings();
    let features = settings
        .as_ref()
        .and_then(|s| serde_json::to_value(&s.features).ok())
        .unwrap_or(Value::Null);
    let compact = settings.as_ref().map(|s| {
        json!({
            "enabled": s.compact_enabled.unwrap_or(true),
            "percent": s.compact_percent.unwrap_or(85),
        })
    });
    let active_cfg = settings.as_ref().map(|s| {
        let c = s.active_or_default();
        json!({
            "id": c.id,
            "name": c.name,
            "provider_id": c.provider_id,
            "model": c.effective_model(),
        })
    });
    let skills_list = crate::skills::list_ui();
    let disabled_plugins = settings
        .as_ref()
        .map(|s| s.disabled_plugins.clone())
        .unwrap_or_else(crate::plugin::ui::disabled);
    let ui_exts = crate::plugin::ui::scan_all(&disabled_plugins);
    let wasm_exts = crate::plugin::wasm::scan_plugins(&disabled_plugins);
    let sessions_count = crate::server::shared_state()
        .map(|st| st.session.list().len())
        .unwrap_or(0);

    json!({
        "topic": "summary",
        "version": env!("CARGO_PKG_VERSION"),
        "port": active_port(),
        "workspace": cfg.workspace.display().to_string(),
        "active_config": active_cfg,
        "features": features,
        "compact": compact,
        "disabled_tools_count": settings.as_ref().map(|s| s.disabled_tools.len()).unwrap_or(0),
        "counts": {
            "skills": skills_list.len(),
            "skills_enabled": skills_list.iter().filter(|k| k.enabled).count(),
            "plugins": ui_exts.len() + wasm_exts.len(),
            "mcp_servers": settings.as_ref().map(|s| s.mcp_servers.len()).unwrap_or(0),
            "schedules": settings.as_ref().map(|s| s.schedules.len()).unwrap_or(0),
            "sessions": sessions_count,
            "configs": settings.as_ref().map(|s| s.configs.len()).unwrap_or(0),
        },
        "env": {
            "os": std::env::consts::OS,
            "host": std::env::var("COMPUTERNAME").unwrap_or_default(),
            "user": std::env::var("USERNAME").unwrap_or_default(),
            "git": git_version(),
        },
        "time": chrono::Local::now().to_rfc3339(),
        "available_topics": TOPICS,
    })
}

fn slice_workspace(cfg: &ExecConfig) -> Value {
    let settings = load_settings();
    let cur = cfg.workspace.display().to_string();
    let extra_folders: Vec<String> = crate::tools::workspace_extra_roots()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let sandbox = serde_json::to_value(&cfg.sandbox).unwrap_or(Value::Null);
    let aliases = settings
        .as_ref()
        .map(|s| s.workspace_aliases.clone())
        .unwrap_or_default();
    let norm = |x: &str| x.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let cur_n = norm(&cur);
    let current_alias = aliases
        .iter()
        .find(|(k, _)| norm(k) == cur_n)
        .map(|(_, v)| v.clone());
    let recent_workspaces = settings
        .as_ref()
        .map(|s| s.recent_workspaces.clone())
        .unwrap_or_default();
    json!({
        "topic": "workspace",
        "workspace": cur,
        "alias": current_alias,
        "default_workspace": crate::tools::default_workspace().display().to_string(),
        "extra_folders": extra_folders,
        "workspace_aliases": aliases,
        "recent_workspaces": recent_workspaces,
        "fs_unconfined": cfg.fs_unconfined,
        "unsandboxed": cfg.unsandboxed,
        "sandbox": sandbox,
    })
}

fn slice_paths() -> Value {
    let install = crate::config::app_root();
    let data = crate::config::data_root();
    json!({
        "topic": "paths",
        "version": env!("CARGO_PKG_VERSION"),
        "port": active_port(),
        "install_dir": install.display().to_string(),
        "data_dir": data.display().to_string(),
        "config_path": install.join("config.toml").display().to_string(),
        "settings_path": data.join("settings.json").display().to_string(),
        "data_dir_subdirs": {
            "logs/": "运行事件日志（agent.jsonl）与持久化任务账本（pawch.db）",
            "sessions/": "对话会话 JSON 快照与上下文压缩完整记录（transcripts/）",
            "exports/": "数据导出备份包与界面微调规则导出文件",
            "skills/": "用户自建技能目录（每个技能一个子目录，含 SKILL.md）",
            "plugins/": "用户安装与模型自产插件目录（UI 面板 / WASM 工具 / 技能插件）",
            "cache/": "运行时缓存（如内置精简 Git 运行时）",
            "workspace/": "未选择特定项目时的默认工作区根目录",
            "worktrees/": "Git Worktree 隔离分支目录（会话或子代理 worktree 隔离）",
            "tool-outputs/": "超长工具输出截断后的完整落盘原文（供分段回查）",
            "bg_tasks/": "异步后台 shell 任务的实时输出日志（位于 logs/bg_tasks/）",
            "AGENTS.md": "全局用户约定文件（每轮自动注入动态上下文）",
            "profile.md": "自动记忆档案（偏好区 / 教训区）",
        }
    })
}

fn slice_settings() -> Value {
    let Some(s) = load_settings() else {
        return json!({
            "topic": "settings",
            "initialized": false,
            "note": "共享设置尚未初始化",
        });
    };
    json!({
        "topic": "settings",
        "active_config_id": s.active_config_id,
        "configs": s.configs.iter().map(|c| {
            let k = s.config_key(c);
            json!({
                "id": c.id,
                "name": c.name,
                "provider_id": c.provider_id,
                "base_url": c.base_url,
                "model": c.model,
                "models": c.models,
                "has_key": k.is_some(),
                "key_hint": key_hint_of(k),
                "context_length": c.context_length,
                "max_output_tokens": c.max_output_tokens,
                "temperature": c.temperature,
                "top_p": c.top_p,
                "thinking": c.thinking,
                "thinking_style": c.thinking_style,
                "protocol": c.protocol,
                "auto_suffix": c.auto_suffix,
                "capabilities": c.capabilities,
            })
        }).collect::<Vec<Value>>(),
        "roles": s.roles,
        "features": s.features,
        "compact": {
            "enabled": s.compact_enabled.unwrap_or(true),
            "percent": s.compact_percent.unwrap_or(85),
        },
        "disabled_tools": s.disabled_tools,
        "ask_wait_forever": s.ask_wait_forever.unwrap_or(true),
        "ask_timeout_secs": s.ask_timeout_secs.unwrap_or(300),
        "browser_idle_reclaim": s.browser_idle_reclaim.unwrap_or(false),
        "browser_idle_reclaim_minutes": s.browser_idle_reclaim_minutes.unwrap_or(10),
        "max_retries": s.max_retries.unwrap_or(5),
        "subagent_max_concurrent": s.subagent_max_concurrent,
        "subagent_timeout_secs": s.subagent_timeout_secs.unwrap_or(0),
        "android": s.android,
    })
}

fn slice_skills() -> Value {
    let skills: Vec<Value> = crate::skills::list_ui()
        .into_iter()
        .map(|k| {
            json!({
                "name": k.name,
                "description": k.description,
                "source": k.source,
                "plugin": k.plugin,
                "enabled": k.enabled,
                "refs": k.refs,
            })
        })
        .collect();
    json!({
        "topic": "skills",
        "total": skills.len(),
        "disabled_skills": crate::skills::disabled(),
        "skills": skills,
        "note": "读取技能全文或参考资料请用 manage(domain=\"skill\", action=\"read\", name=\"...\", ref=\"可选\")",
    })
}

fn slice_plugins() -> Value {
    let settings = load_settings();
    let disabled = settings
        .as_ref()
        .map(|s| s.disabled_plugins.clone())
        .unwrap_or_else(crate::plugin::ui::disabled);
    let mut all = crate::plugin::ui::scan_all(&disabled);
    all.extend(crate::plugin::wasm::scan_plugins(&disabled));
    let items: Vec<Value> = all
        .into_iter()
        .map(|p| {
            let feature_on = if !p.feature.is_empty() {
                settings
                    .as_ref()
                    .and_then(|s| s.features.get(&p.feature))
                    .unwrap_or(p.enabled)
            } else {
                p.enabled
            };
            json!({
                "name": p.name,
                "title": p.title,
                "description": p.description,
                "version": p.version,
                "source": p.source,
                "origin": p.origin,
                "enabled": p.enabled,
                "ok": p.ok,
                "error": p.error,
                "feature": p.feature,
                "feature_on": feature_on,
                "mount": p.mount,
                "skills": p.skills,
                "tools": p.tools.iter().map(|t| &t.0).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "topic": "plugins",
        "total": items.len(),
        "disabled_plugins": disabled,
        "plugins": items,
    })
}

fn slice_mcp() -> Value {
    let settings = load_settings();
    let configured: Vec<Value> = settings
        .as_ref()
        .map(|s| {
            s.mcp_servers
                .iter()
                .map(|c| {
                    json!({
                        "name": c.name,
                        "transport": c.transport,
                        "command": c.command,
                        "args": c.args,
                        "url": c.url,
                        "enabled": c.enabled,
                        "has_oauth": c.oauth.is_some(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let runtime: Vec<Value> = crate::mcp::status()
        .into_iter()
        .map(|(name, online, tools)| {
            json!({
                "name": name,
                "online": online,
                "tools": tools.into_iter().map(|t| json!({
                    "name": t.0,
                    "description": t.1,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "topic": "mcp",
        "configured": configured,
        "runtime": runtime,
    })
}

fn slice_schedules() -> Value {
    let schedules = load_settings().map(|s| s.schedules).unwrap_or_default();
    json!({
        "topic": "schedules",
        "total": schedules.len(),
        "schedules": schedules,
    })
}

fn slice_ui() -> Value {
    let settings = load_settings();
    let disabled = settings
        .as_ref()
        .map(|s| s.disabled_plugins.clone())
        .unwrap_or_else(crate::plugin::ui::disabled);
    let ui_plugins: Vec<Value> = crate::plugin::ui::scan_all(&disabled)
        .into_iter()
        .map(|p| {
            json!({
                "name": p.name,
                "title": p.title,
                "description": p.description,
                "enabled": p.enabled,
                "ok": p.ok,
                "has_panel": !p.mount.is_empty(),
                "has_install": !p.install.is_empty(),
                "skills": p.skills,
            })
        })
        .collect();
    let builtin_tabs = json!([
        { "key": "artifacts", "title": "产物" },
        { "key": "git", "title": "Git（审查与提交）" },
        { "key": "web", "title": "内置网页浏览器" },
        { "key": "trace", "title": "时间线" },
        { "key": "board", "title": "项目文件" },
        { "key": "usage", "title": "使用统计" },
        { "key": "android", "title": "安卓模拟器" },
    ]);
    let live_state = crate::server::ui_events::last_state();
    json!({
        "topic": "ui",
        "builtin_panels": builtin_tabs,
        "ui_plugins": ui_plugins,
        "live_state": live_state,
    })
}

fn slice_sessions() -> Value {
    let Some(state) = crate::server::shared_state() else {
        return json!({
            "topic": "sessions",
            "total": 0,
            "sessions": [],
            "note": "会话子系统尚未初始化",
        });
    };
    let all = state.session.list();
    let total = all.len();
    let running = state.cancel.running_ids();
    let sessions: Vec<Value> = all
        .into_iter()
        .take(50)
        .map(|m| {
            json!({
                "id": m.id,
                "title": m.title,
                "workspace": m.workspace,
                "updated_at": m.updated_at,
                "pinned": m.pinned,
                "count": m.count,
                "running": running.contains(&m.id),
            })
        })
        .collect();
    json!({
        "topic": "sessions",
        "total": total,
        "running_count": running.len(),
        "sessions": sessions,
    })
}

fn agg_detail(a: &crate::usage::Agg) -> Value {
    let hit_rate = if a.prompt_tokens > 0 {
        Some((a.cached_tokens as f64 / a.prompt_tokens as f64) * 100.0)
    } else {
        None
    };
    json!({
        "prompt_tokens": a.prompt_tokens,
        "completion_tokens": a.completion_tokens,
        "cached_tokens": a.cached_tokens,
        "cost_usd": a.cost_usd,
        "requests": a.requests,
        "errors": a.errors,
        "cancelled": a.cancelled,
        "avg_ttft_ms": a.avg_ttft_ms,
        "avg_out_tps": a.avg_out_tps,
        "cache_hit_rate_pct": hit_rate,
    })
}

fn slice_usage() -> Value {
    let session = crate::tools::task_session_id().unwrap_or_default();
    let r = crate::usage::report(crate::usage::GROUP_MODEL, "all", &session);
    json!({
        "topic": "usage",
        "session": session,
        "scope": if session.is_empty() { "all" } else { "current_session" },
        "main": agg_detail(&r.totals_only_main),
        "media": agg_detail(&r.totals_media),
        "compact": agg_detail(&r.totals_compact),
        "subagent": agg_detail(&r.totals_subagent),
        "total": agg_detail(&r.totals),
        "spend_total_usd": r.spend_total_usd,
        "spend_cap_usd": r.spend_cap_usd,
        "priced": r.priced,
    })
}

fn git_version() -> String {
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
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

    fn test_cfg() -> ExecConfig {
        ExecConfig {
            sandbox: crate::config::SandboxConfig::default(),
            max_chars: 8000,
            unsandboxed: false,
            fs_unconfined: false,
            cpu_percent: 0,
            workspace: std::env::temp_dir(),
            cancel: None,
            ask: None,
        }
    }

    #[test]
    fn default_topic_returns_summary_slice() {
        let cfg = test_cfg();
        let v: Value = serde_json::from_str(&run(&cfg, "{}").expect("self_status")).expect("json");
        assert_eq!(v["topic"], json!("summary"));
        for key in [
            "version",
            "workspace",
            "counts",
            "env",
            "time",
            "available_topics",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn each_topic_slice_returns_expected_fields() {
        let cfg = test_cfg();
        let paths: Value =
            serde_json::from_str(&run(&cfg, r#"{"topic":"paths"}"#).unwrap()).unwrap();
        assert_eq!(paths["topic"], json!("paths"));
        assert!(paths["install_dir"].is_string());
        assert!(paths["data_dir"].is_string());
        assert!(paths["data_dir_subdirs"]["logs/"].is_string());
        assert!(paths["data_dir_subdirs"]["worktrees/"].is_string());

        let ws: Value =
            serde_json::from_str(&run(&cfg, r#"{"topic":"workspace"}"#).unwrap()).unwrap();
        assert_eq!(ws["topic"], json!("workspace"));
        assert!(ws["workspace"].is_string());
        assert!(ws["sandbox"].is_object());

        let ui: Value = serde_json::from_str(&run(&cfg, r#"{"topic":"ui"}"#).unwrap()).unwrap();
        assert_eq!(ui["topic"], json!("ui"));
        assert!(ui["builtin_panels"].is_array());
        assert!(ui["ui_plugins"].is_array());

        for t in [
            "settings",
            "skills",
            "plugins",
            "mcp",
            "schedules",
            "sessions",
        ] {
            let arg = json!({ "topic": t }).to_string();
            let v: Value = serde_json::from_str(&run(&cfg, &arg).unwrap()).unwrap();
            assert_eq!(v["topic"], json!(t));
        }

        let all: Value = serde_json::from_str(&run(&cfg, r#"{"topic":"all"}"#).unwrap()).unwrap();
        for t in [
            "summary",
            "workspace",
            "paths",
            "settings",
            "skills",
            "plugins",
            "mcp",
            "schedules",
            "ui",
            "sessions",
        ] {
            assert!(all.get(t).is_some(), "all missing {t}");
        }
    }

    #[test]
    fn unknown_topic_returns_clear_error() {
        let cfg = test_cfg();
        let err = run(&cfg, r#"{"topic":"bogus"}"#).unwrap_err();
        assert!(
            err.contains("未知 topic") && err.contains("summary"),
            "{err}"
        );
    }
}
