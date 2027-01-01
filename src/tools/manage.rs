//! manage 工具：合并 `settings` + `skill`（含 `read_skill`）+ `plugin` + `mcp` + `schedule` + `session`。
//!
//! 统一通过 `domain` + `action` 分发到既有内核与写锁路径，所有只读动作不受自改闸，
//! 改动类动作统一过 `selfmod_gate()` 与 `core::rules::evaluate_risk` 细粒度分级。

use serde_json::{Value, json};

use crate::config::settings::{self, McpServerCfg};
use crate::schedule::ScheduleTask;

pub(crate) async fn run(args: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let domain = v
        .get("domain")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();
    let action = v
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();

    match domain.as_str() {
        "settings" => run_settings(&v, &action).await,
        "skill" => run_skill(&v, &action).await,
        "plugin" => run_plugin(&v, &action).await,
        "mcp" => run_mcp(&v, &action).await,
        "schedule" => run_schedule(&v, &action).await,
        "session" => run_session(&v, &action).await,
        other => Err(format!(
            "manage 缺少合法 domain（settings / skill / plugin / mcp / schedule / session），收到 {other:?}"
        )),
    }
}

async fn run_settings(v: &Value, action: &str) -> Result<String, String> {
    let mut mapped = v.clone();
    if let Some(obj) = mapped.as_object_mut() {
        match action {
            "config_new" => {
                obj.insert("action".into(), json!("config"));
                obj.insert("op".into(), json!("new"));
            }
            "config_delete" => {
                obj.insert("action".into(), json!("config"));
                obj.insert("op".into(), json!("delete"));
            }
            "memory_reindex" => {
                obj.insert("action".into(), json!("memory"));
                obj.insert("op".into(), json!("reindex"));
            }
            _ => {
                obj.insert("action".into(), json!(action));
            }
        }
    }
    super::settings::run(&mapped.to_string()).await
}

async fn run_skill(v: &Value, action: &str) -> Result<String, String> {
    match action {
        "read" => {
            let name = v
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("缺少 name 参数（技能名）")?;
            match v
                .get("ref")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(r) => crate::skills::read_ref(name, r),
                None => crate::skills::read_for_agent(name),
            }
        }
        "list" | "save" | "delete" => {
            let mut mapped = v.clone();
            if let Some(obj) = mapped.as_object_mut() {
                obj.insert("action".into(), json!(action));
            }
            super::skill::run(&mapped.to_string()).await
        }
        other => Err(format!(
            "manage(domain=\"skill\") 未知 action: {other:?}（list / read / save / delete）"
        )),
    }
}

async fn run_plugin(v: &Value, action: &str) -> Result<String, String> {
    match action {
        "list" => {
            let disabled = settings::shared_settings()
                .map(|h| {
                    h.read()
                        .unwrap_or_else(|e| e.into_inner())
                        .disabled_plugins
                        .clone()
                })
                .unwrap_or_else(crate::plugin::ui::disabled);
            let mut all = crate::plugin::ui::scan_all(&disabled);
            all.extend(crate::plugin::wasm::scan_plugins(&disabled));
            let items: Vec<Value> = all
                .into_iter()
                .map(|p| {
                    json!({
                        "name": p.name,
                        "title": p.title,
                        "description": p.description,
                        "source": p.source,
                        "origin": p.origin,
                        "enabled": p.enabled,
                        "ok": p.ok,
                        "feature": p.feature,
                        "skills": p.skills,
                        "tools": p.tools.iter().map(|t| &t.0).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({ "plugins": items, "disabled_plugins": disabled }).to_string())
        }
        "install" | "remove" => {
            let mut mapped = v.clone();
            if let Some(obj) = mapped.as_object_mut() {
                obj.insert("action".into(), json!(action));
            }
            super::plugin::run(&mapped.to_string()).await
        }
        "enable" | "disable" => {
            super::selfmod_gate()?;
            let name = v
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("缺少 name 参数（插件 id）")?;
            let handle = settings::shared_settings()
                .ok_or_else(|| "设置子系统尚未初始化（共享句柄缺失）".to_string())?;
            let write_lock = crate::server::shared_state()
                .map(|s| s.settings_write.clone())
                .ok_or_else(|| "设置子系统尚未初始化".to_string())?;
            let _w = write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = handle.read().unwrap_or_else(|e| e.into_inner()).clone();
            let mut next = s.disabled_plugins.clone();
            if action == "disable" {
                if !next.iter().any(|x| x == name) {
                    next.push(name.to_string());
                }
            } else {
                next.retain(|x| x != name);
            }
            super::settings::apply_disabled_plugins(&mut s, &next)?;
            s.save().map_err(|e| format!("保存设置失败: {e}"))?;
            *handle.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
            crate::server::settings::sync_runtime(&s);
            crate::server::ui_events::emit(
                json!({ "kind": "settings_changed", "keys": ["disabled_plugins"] }),
            );
            Ok(format!(
                "已{}插件「{name}」并即时生效",
                if action == "enable" {
                    "启用"
                } else {
                    "停用"
                }
            ))
        }
        other => Err(format!(
            "manage(domain=\"plugin\") 未知 action: {other:?}（list / install / remove / enable / disable）"
        )),
    }
}

async fn run_mcp(v: &Value, action: &str) -> Result<String, String> {
    match action {
        "list" => {
            let configured: Vec<Value> = settings::shared_settings()
                .map(|h| {
                    h.read()
                        .unwrap_or_else(|e| e.into_inner())
                        .mcp_servers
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
                        "tools": tools.into_iter().map(|t| t.0).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({ "configured": configured, "runtime": runtime }).to_string())
        }
        "refresh" => {
            let name = v
                .get("name")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            super::settings::run(
                &json!({ "action": "mcp", "op": "refresh", "name": name }).to_string(),
            )
            .await
        }
        "save" => {
            super::selfmod_gate()?;
            let raw_srv = v.get("server").cloned().ok_or(
                "save 需要 server 对象（含 name、transport、command/args 或 url、enabled）",
            )?;
            let srv: McpServerCfg =
                serde_json::from_value(raw_srv).map_err(|e| format!("server 参数不合法: {e}"))?;
            crate::mcp::validate_server_cfg(&srv)
                .map_err(|e| format!("MCP server「{}」不合法: {e}", srv.name))?;
            let handle = settings::shared_settings()
                .ok_or_else(|| "设置子系统尚未初始化（共享句柄缺失）".to_string())?;
            let write_lock = crate::server::shared_state()
                .map(|s| s.settings_write.clone())
                .ok_or_else(|| "设置子系统尚未初始化".to_string())?;
            let _w = write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = handle.read().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(pos) = s.mcp_servers.iter().position(|x| x.name == srv.name) {
                s.mcp_servers[pos] = srv.clone();
            } else {
                s.mcp_servers.push(srv.clone());
            }
            s.save().map_err(|e| format!("保存设置失败: {e}"))?;
            *handle.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
            crate::server::settings::sync_runtime(&s);
            crate::server::ui_events::emit(
                json!({ "kind": "settings_changed", "keys": ["mcp_servers"] }),
            );
            Ok(format!(
                "已保存 MCP server「{}」，可用 manage(domain=\"mcp\", action=\"refresh\", name=\"{}\") 验证重连",
                srv.name, srv.name
            ))
        }
        "remove" => {
            super::selfmod_gate()?;
            let name = v
                .get("name")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("remove 需要 name（MCP server 名称）")?;
            let handle = settings::shared_settings()
                .ok_or_else(|| "设置子系统尚未初始化（共享句柄缺失）".to_string())?;
            let write_lock = crate::server::shared_state()
                .map(|s| s.settings_write.clone())
                .ok_or_else(|| "设置子系统尚未初始化".to_string())?;
            let _w = write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = handle.read().unwrap_or_else(|e| e.into_inner()).clone();
            let before = s.mcp_servers.len();
            s.mcp_servers.retain(|x| x.name != name);
            if s.mcp_servers.len() == before {
                return Err(format!("未找到 MCP server: {name}"));
            }
            s.save().map_err(|e| format!("保存设置失败: {e}"))?;
            *handle.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
            crate::server::settings::sync_runtime(&s);
            crate::server::ui_events::emit(
                json!({ "kind": "settings_changed", "keys": ["mcp_servers"] }),
            );
            Ok(format!("已删除 MCP server「{name}」"))
        }
        other => Err(format!(
            "manage(domain=\"mcp\") 未知 action: {other:?}（list / refresh / save / remove）"
        )),
    }
}

async fn run_schedule(v: &Value, action: &str) -> Result<String, String> {
    match action {
        "list" => {
            let schedules = settings::shared_settings()
                .map(|h| {
                    h.read()
                        .unwrap_or_else(|e| e.into_inner())
                        .schedules
                        .clone()
                })
                .unwrap_or_default();
            Ok(json!({ "schedules": schedules }).to_string())
        }
        "run" => {
            let id = v.get("id").and_then(Value::as_str).unwrap_or("");
            super::settings::run(&json!({ "action": "schedule_run", "id": id }).to_string()).await
        }
        "save" => {
            super::selfmod_gate()?;
            let raw_task = v
                .get("task")
                .cloned()
                .ok_or("save 需要 task 对象（name、message、cron 或 once_ts、enabled 等）")?;
            let mut t: ScheduleTask =
                serde_json::from_value(raw_task).map_err(|e| format!("task 参数不合法: {e}"))?;
            t.name = t.name.trim().to_string();
            t.cron = t.cron.trim().to_string();
            t.message = t.message.trim().to_string();
            t.session_id = t.session_id.trim().to_string();

            let handle = settings::shared_settings()
                .ok_or_else(|| "设置子系统尚未初始化（共享句柄缺失）".to_string())?;
            let write_lock = crate::server::shared_state()
                .map(|s| s.settings_write.clone())
                .ok_or_else(|| "设置子系统尚未初始化".to_string())?;
            let _w = write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = handle.read().unwrap_or_else(|e| e.into_inner()).clone();

            let prev = s
                .schedules
                .iter()
                .find(|x| !t.id.trim().is_empty() && x.id == t.id);
            let posture_changed = match prev {
                Some(old) => {
                    !old.on_approval.eq_ignore_ascii_case(&t.on_approval)
                        || !old.approval_mode.eq_ignore_ascii_case(&t.approval_mode)
                }
                None => {
                    t.on_approval.eq_ignore_ascii_case("approve")
                        || t.approval_mode.eq_ignore_ascii_case("full-access")
                }
            };
            if posture_changed {
                return Err(format!(
                    "定时任务「{}」的审批策略（on_approval / approval_mode）只能由用户在设置→定时的高级选项里改：请保留原值或留空。",
                    t.name
                ));
            }
            t.validate()
                .map_err(|e| format!("定时任务「{}」不合法: {e}", t.name))?;
            if t.id.trim().is_empty() {
                t.id = uuid::Uuid::new_v4().to_string();
                t.created_ts = chrono::Local::now().timestamp();
                s.schedules.push(t.clone());
            } else if let Some(pos) = s.schedules.iter().position(|x| x.id == t.id) {
                let old = &s.schedules[pos];
                t.created_ts = old.created_ts;
                t.last_run_ts = old.last_run_ts;
                t.last_manual_ts = old.last_manual_ts;
                t.last_status = old.last_status.clone();
                t.last_error = old.last_error.clone();
                t.last_session_id = old.last_session_id.clone();
                s.schedules[pos] = t.clone();
            } else {
                return Err(format!("定时任务 id 不存在: {}（新增请把 id 留空）", t.id));
            }
            s.save().map_err(|e| format!("保存设置失败: {e}"))?;
            *handle.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
            crate::server::settings::sync_runtime(&s);
            crate::server::ui_events::emit(
                json!({ "kind": "settings_changed", "keys": ["schedules"] }),
            );
            Ok(format!("已保存定时任务「{}」（id={}）", t.name, t.id))
        }
        "delete" => {
            super::selfmod_gate()?;
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("delete 需要 id（定时任务 id）")?;
            let handle = settings::shared_settings()
                .ok_or_else(|| "设置子系统尚未初始化（共享句柄缺失）".to_string())?;
            let write_lock = crate::server::shared_state()
                .map(|s| s.settings_write.clone())
                .ok_or_else(|| "设置子系统尚未初始化".to_string())?;
            let _w = write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = handle.read().unwrap_or_else(|e| e.into_inner()).clone();
            let before = s.schedules.len();
            s.schedules.retain(|x| x.id != id);
            if s.schedules.len() == before {
                return Err(format!("未找到定时任务: {id}"));
            }
            s.save().map_err(|e| format!("保存设置失败: {e}"))?;
            *handle.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
            crate::server::settings::sync_runtime(&s);
            crate::server::ui_events::emit(
                json!({ "kind": "settings_changed", "keys": ["schedules"] }),
            );
            Ok(format!("已删除定时任务 {id}"))
        }
        other => Err(format!(
            "manage(domain=\"schedule\") 未知 action: {other:?}（list / run / save / delete）"
        )),
    }
}

async fn run_session(v: &Value, action: &str) -> Result<String, String> {
    let mut mapped = v.clone();
    if let Some(obj) = mapped.as_object_mut() {
        obj.insert("method".into(), json!(action));
    }
    super::session::run(&mapped.to_string()).await
}
