//! MCP 接入 + 插件清单/draft 隔离区/命名空间存储/静态资源服务（自 server.rs 按域拆出）

use super::*;

/// GET /api/mcp —— server 列表 + WASM 插件（配置/在线状态/工具清单）。
pub(super) async fn get_mcp(State(state): State<AppState>) -> Json<Value> {
    get_mcp_inner(&state)
}

#[derive(Debug, Deserialize)]
pub struct McpActionRequest {
    /// save（新增/更新）| remove | confirm（首装确认）| refresh（重连发现）| toggle（启停）
    pub action: String,
    #[serde(default)]
    pub server: Option<Value>,
    #[serde(default)]
    pub name: Option<String>,
}

/// POST /api/mcp —— 配置管理与生命周期动作（全部落 settings.json 并同步管理器）。
pub(super) async fn post_mcp(
    State(state): State<AppState>,
    Json(req): Json<McpActionRequest>,
) -> (StatusCode, Json<Value>) {
    let err = |m: String| (StatusCode::BAD_REQUEST, Json(json!({ "error": m })));
    // 2026-10-08 修：settings 写互斥——读-改-写整条链路持锁，防并发写者互覆盖。
    // 临界区只包同步段（clone→改→save→换内存→同步）；refresh 的 spawn_blocking
    // await 在锁外（std 守卫跨 await 会让 handler 的 future 非 Send，axum 不收）。
    {
        let _w = state
            .settings_write
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut s = state
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match req.action.as_str() {
            "save" => {
                let Some(srv) = req.server.clone() else {
                    return err("缺少 server 配置".into());
                };
                let mut cfg: crate::config::settings::McpServerCfg =
                    match serde_json::from_value(srv) {
                        Ok(c) => c,
                        Err(e) => return err(format!("server 配置不合法: {e}")),
                    };
                // 编辑时可以改名：req.name 是原始名称（新建为空），cfg.name 是新名称。
                let old_name = {
                    let n = req.name.clone().unwrap_or_default();
                    let n = n.trim().to_string();
                    if n.is_empty() { cfg.name.clone() } else { n }
                };
                if old_name != cfg.name && s.mcp_servers.iter().any(|c| c.name == cfg.name) {
                    return err(format!("MCP 名称已存在: {}", cfg.name));
                }
                // 2026-11-10：GET 不再回显 client_secret（前端圆点），编辑保存时回传
                // 空值/圆点占位 → 沿用旧 secret，别把已存密钥冲掉（与 API Key 同款）。
                if let Some(new_oauth) = cfg.oauth.as_mut()
                    && (new_oauth.client_secret.trim().is_empty()
                        || new_oauth.client_secret.trim() == "••••••••")
                    && let Some(old) = s.mcp_servers.iter().find(|c| c.name == old_name)
                    && let Some(old_oauth) = &old.oauth
                {
                    new_oauth.client_secret = old_oauth.client_secret.clone();
                }
                // env / headers 在 GET 里同样脱敏（只留尾巴）。编辑表单原样回传
                // 掩码时沿用旧值，避免把「••••xx」当成新密钥写回去。
                if let Some(old) = s.mcp_servers.iter().find(|c| c.name == old_name) {
                    for (k, v) in cfg.env.iter_mut() {
                        if let Some(ov) = old.env.get(k)
                            && *v == mask_value(ov)
                        {
                            *v = ov.clone();
                        }
                    }
                    for (k, v) in cfg.headers.iter_mut() {
                        if let Some(ov) = old.headers.get(k)
                            && *v == mask_value(ov)
                        {
                            *v = ov.clone();
                        }
                    }
                }
                // transport 合法性 + 必需字段 + 名称规则：与 settings 工具的整表替换
                // 共用同一份校验（mcp::validate_server_cfg）
                if let Err(e) = crate::mcp::validate_server_cfg(&cfg) {
                    return err(e);
                }
                if old_name != cfg.name {
                    // 名称是 OAuth token 的键；改名时把授权一起搬过去
                    crate::mcp::oauth::rename(&old_name, &cfg.name);
                }
                // 编辑已有服务时原位置替换，不把卡片挪到列表末尾（用户口径：位置不动）
                if let Some(pos) = s.mcp_servers.iter().position(|c| c.name == old_name) {
                    s.mcp_servers[pos] = cfg;
                } else {
                    s.mcp_servers.push(cfg);
                }
            }
            "remove" => {
                let Some(name) = &req.name else {
                    return err("缺少 name".into());
                };
                s.mcp_servers.retain(|c| &c.name != name);
                // 2026-11-10：删服务顺带撤销 OAuth token——否则 mcp_tokens.json 里
                // 永久残留，日后新建同名服务会静默继承旧授权（可能指向别的服务）。
                crate::mcp::oauth::revoke(name);
            }
            "toggle" => {
                let Some(name) = &req.name else {
                    return err("缺少 name".into());
                };
                let Some(c) = s.mcp_servers.iter_mut().find(|c| &c.name == name) else {
                    return err(format!("未知 server: {name}"));
                };
                c.enabled = !c.enabled;
            }
            "refresh" => {
                let Some(name) = &req.name else {
                    return err("缺少 name".into());
                };
                if !s.mcp_servers.iter().any(|c| &c.name == name) {
                    return err(format!("未知 server: {name}"));
                }
                // 只重连+重新发现；配置不动（ensure_online 用管理器内已同步的 cfg）
            }
            // OAuth：发起授权（后台线程跑 discovery→授权→换 token，立即返回快照）
            "oauth_authorize" => {
                let Some(name) = &req.name else {
                    return err("缺少 name".into());
                };
                let Some(c) = s.mcp_servers.iter().find(|c| &c.name == name) else {
                    return err(format!("未知 server: {name}"));
                };
                match crate::mcp::oauth::start_authorize(name, c) {
                    Ok(snap) => return (StatusCode::OK, Json(json!({ "ok": true, "tx": snap }))),
                    Err(e) => return err(e),
                }
            }
            // OAuth：撤销授权（删 token + 强制下线；下次调用回「未授权」人话）
            "oauth_revoke" => {
                let Some(name) = &req.name else {
                    return err("缺少 name".into());
                };
                if !s.mcp_servers.iter().any(|c| &c.name == name) {
                    return err(format!("未知 server: {name}"));
                }
                crate::mcp::oauth::revoke(name);
                crate::mcp::force_offline(name);
                observability::event(
                    observability::EventType::State,
                    json!({ "kind": "mcp.oauth.revoked", "server": name }),
                );
            }
            other => return err(format!("未知操作: {other}")),
        }

        if let Err(e) = s.save() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            );
        }
        *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
        // 存储一门/契约（027）：settings 变更即同步停用名单到工具插件（拒新调用）
        crate::plugin::wasm::set_disabled(&s.disabled_plugins);
        crate::plugin::ui::set_disabled(&s.disabled_plugins); // 生态轮：插件技能根同步停用
        crate::mcp::sync_configs(&s.mcp_servers);
    }

    // refresh：同步后拉起并重新发现工具（阻塞 IO 丢 blocking 池）
    crate::plugin::wasm::rescan(); // 017：顺带重扫 WASM 插件
    if req.action == "refresh" {
        let name = req.name.clone().unwrap_or_default();
        let r = tokio::task::spawn_blocking(move || crate::mcp::ensure_online_by_name(&name)).await;
        match r {
            Ok(Ok(n)) => {
                return (
                    StatusCode::OK,
                    Json(json!({ "ok": true, "tools_found": n })),
                );
            }
            Ok(Err(e)) => {
                return (StatusCode::OK, Json(json!({ "ok": false, "error": e })));
            }
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                );
            }
        }
    }

    (StatusCode::OK, get_mcp_inner(&state))
}

/// env/headers 脱敏（2026-10-08 修）：这两个映射里是第三方服务的密钥/token，
/// 明文回显等于把它们递给任何能调本机端口的调用方——与 settings 对 api_key
/// 只给尾 4 位（key_hint）的纪律不一致，也违反 McpServerCfg.headers 字段
/// 自述的「值绝不进日志」。前端编辑走 McpTab 自己的表单 textarea，不消费这里
/// 的值；留键名 + 尾 2 位只够确认「存没存」。
fn mask_value(v: &str) -> String {
    let n = v.chars().count();
    if n > 4 {
        let tail: String = v.chars().skip(n - 2).collect();
        format!("••••{tail}")
    } else if n > 0 {
        "••••".to_string()
    } else {
        String::new()
    }
}

fn mask_secret_map(m: &std::collections::BTreeMap<String, String>) -> Value {
    m.iter()
        .map(|(k, v)| {
            let hint = mask_value(v);
            json!({ "key": k, "hint": hint })
        })
        .collect()
}

fn get_mcp_inner(state: &AppState) -> Json<Value> {
    let wasm_list: Vec<Value> = crate::plugin::wasm::status()
        .into_iter()
        .map(|(stem, ok, tools, err)| {
            json!({
                "stem": stem, "ok": ok, "load_error": err,
                "tools": tools.iter().map(|(n, d)| json!({"name": n, "desc": d})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let status: std::collections::HashMap<String, (bool, Vec<(String, String)>)> =
        crate::mcp::status()
            .into_iter()
            .map(|(n, o, t)| (n, (o, t)))
            .collect();
    // resources / prompts 清单（声明了能力的 server 才有内容）
    let catalogs = crate::mcp::catalogs();
    let servers: Vec<Value> = s
        .mcp_servers
        .iter()
        .map(|c| {
            let (online, tools) = status
                .get(&c.name)
                .cloned()
                .unwrap_or((false, Vec::new()));
            let (res, prompts) = catalogs.get(&c.name).cloned().unwrap_or_default();
            json!({
                "name": c.name, "transport": c.transport, "command": c.command, "args": c.args,
                "env": mask_secret_map(&c.env), "url": c.url, "headers": mask_secret_map(&c.headers),
                "enabled": c.enabled,
                "online": online,
                "tools": tools.iter().map(|(n, d)| json!({"name": n, "desc": d})).collect::<Vec<_>>(),
                "resources": res,
                "prompts": prompts,
                // OAuth 配置 + 授权状态（tx=事务快照，oauth=token 态）。
                // 2026-11-10：client_secret 不回显明文——env/headers 早已脱敏，oauth 漏了；
                // 只给 has_client_secret，前端显示圆点、留空保存不覆盖。
                "oauth": c.oauth.as_ref().map(|o| json!({
                    "type": o.r#type,
                    "client_id": o.client_id,
                    "client_secret": "",
                    "has_client_secret": !o.client_secret.trim().is_empty(),
                    "scope": o.scope,
                    "redirect_path": o.redirect_path,
                })),
                "oauth_status": crate::mcp::oauth::tx_status(&c.name),
            })
        })
        .collect();
    Json(json!({
        "servers": servers,
        "wasm": wasm_list,
        // 设置页 MCP 底部的配置文件路径（mcp_servers 存在 settings.json）
        "settings_path": crate::config::data_root().join("settings.json").display().to_string(),
    }))
}

/// 把每个插件声明的 feature 键的**当前值**补进清单（界面开关要显示真实状态）。
/// 2026-11-01 真机实测：断线取消的开关在界面上是亮的（enabled=true），但运行时
/// `features.cancel_on_disconnect` 是 false——开关读的是停用名单，不是功能状态。
fn fill_feature_state(
    list: &mut [crate::plugin::ui::UiExt],
    features: &crate::config::settings::FeatureSettings,
) {
    for e in list.iter_mut() {
        if !e.feature.is_empty()
            && let Some(v) = features.get(&e.feature)
        {
            e.feature_on = v;
        }
    }
}

/// GET /api/plugins —— 组件总线 v0：UI 扩展清单（安装目录内置 + 数据目录用户插件）。
pub(super) async fn list_plugins(State(state): State<AppState>) -> Json<Value> {
    // 插件目录可能刚被写入（插件制作器生成、用户手放）：先重扫一次工具注册表，
    // 让新工具插件在下一次 open/调用前就位；旧工作区插件也在这一步迁到数据目录。
    crate::plugin::wasm::rescan();
    let s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let disabled = s.disabled_plugins.clone();
    // 二合一（027）：面板插件 + 工具插件（wasm 桥）+ 内存 draft，一份清单
    let mut extensions = crate::plugin::ui::scan_all(&disabled);
    fill_feature_state(&mut extensions, &s.features);
    // 能力授权（2026-12-04）：用户插件首次使用受控能力前由宿主展示能力清单并确认。
    // 指纹 = 版本 + 排序后的权限——插件升级或加权限就重新确认；内置插件随包审查，预授权。
    let plugins: Vec<Value> = extensions
        .into_iter()
        .map(|e| serde_json::to_value(&e).unwrap_or(Value::Null))
        .collect();
    Json(json!({
        "plugins": plugins,
        "dir": crate::plugin::ui::DIR,
        // 两个长期目录：随包内置 / 用户统一安装（不再有工作区插件目录）
        "builtin_dir": crate::config::app_root().join(crate::plugin::ui::DIR).display().to_string(),
        "user_dir": crate::config::data_root().join(crate::plugin::ui::DIR).display().to_string(),
        "app_dir": crate::config::data_root().join(crate::plugin::ui::DIR).display().to_string(),
        "workspace_dir": crate::tools::workspace_root().join(crate::plugin::ui::DIR).display().to_string(),
    }))
}

/// POST /api/plugins/remove {name} —— 删除插件（2026-10-06 插件重整：补上「新建插件
/// 只建不删」的缺口）。只让删 user/draft 来源，built_in 拒删
/// 并说人话（内核见 plugin::ui::remove，agent 的 plugin 工具 action=remove 走同一份）。
/// 删除类界面侧先弹 ConfirmModal（delete-class-confirm 纪律）。
pub(super) async fn remove_plugin(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let name = req
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 name" })),
        );
    }
    match crate::plugin::ui::remove(&name) {
        Ok(dir) => {
            // 目录没了 → 工具注册表重扫（它可能同时是个工具插件）+ 前端重拉清单
            crate::plugin::wasm::rescan();
            emit_plugin_settings_changed("");
            let disabled = state
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .disabled_plugins
                .clone();
            let list = crate::plugin::ui::scan_all(&disabled);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "dir": dir, "plugins": list })),
            )
        }
        Err((code, msg)) => (code, Json(json!({ "error": msg }))),
    }
}

/// POST /api/plugins/toggle —— 启用/停用扩展（落 settings.json 的停用名单）。
pub(super) async fn toggle_plugin(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let name = req
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 name" })),
        );
    }
    let enabled = req.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    // 2026-10-08 修：settings 写互斥（读-改-写整条链路持锁，防并发写者互覆盖）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    s.disabled_plugins.retain(|d| d != &name);
    if !enabled {
        s.disabled_plugins.push(name.clone());
    }
    // 权限放开轮：manifest 声明了 feature 的插件，它的启用开关
    // 就是那个功能的总开关——host 同步写 settings.features，一个能力只留一个开关
    // （否则「插件停了但功能还在跑」或反过来，用户看到的和实际发生的对不上）。
    let mut synced_feature = String::new();
    if let Some(e) = crate::plugin::ui::scan_all(&s.disabled_plugins)
        .into_iter()
        .find(|e| e.name == name)
        && !e.feature.is_empty()
    {
        synced_feature = e.feature.clone();
        if let Err(err) = s.set_feature(&e.feature, enabled) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })));
        }
    }
    if let Err(e) = s.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        );
    }
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
    // 存储一门/契约（027）：settings 变更即同步停用名单到工具插件（拒新调用）
    crate::plugin::wasm::set_disabled(&s.disabled_plugins);
    crate::plugin::ui::set_disabled(&s.disabled_plugins); // 生态轮：停用的插件不贡献技能
    emit_plugin_settings_changed(&synced_feature);
    observability::event(
        EventType::State,
        json!({ "kind": "plugin.toggle", "name": name, "enabled": enabled, "synced_feature": synced_feature }),
    );
    // 二合一：回包清单含工具插件（功能键当前值一并回给界面）
    let mut list = crate::plugin::ui::scan_all(&s.disabled_plugins);
    fill_feature_state(&mut list, &s.features);
    (StatusCode::OK, Json(json!({ "ok": true, "plugins": list })))
}

/// 插件开关落定后推给前端的 settings_changed。
///
/// 这个端点一直在写 settings（disabled_plugins，联动命中时还有 features），却曾是唯一
/// 不推 settings_changed 的写入面：前端 toggleExt 只把回包的插件清单塞进 extList，
/// settings 派生的界面状态就停在旧值。2026-10-06 真机实测——关掉星云插件，
/// 左下角「记忆库」按钮还在（它看的是 features.galaxy，那是联动写进去的）。
///
/// 前端 settings_changed 的 run 是 loadExt + loadSettings，所以事件一到，插件清单与
/// features 一起重拉，入口该收就收。keys 带上联动命中的功能键：现在只作排查线索，
/// 哪天前端要按 keys 做增量刷新，形状已经在这儿了。
fn emit_plugin_settings_changed(synced_feature: &str) {
    let mut keys = vec!["disabled_plugins".to_string()];
    if !synced_feature.is_empty() {
        keys.push(synced_feature.to_string());
    }
    crate::server::ui_events::emit(json!({ "kind": "settings_changed", "keys": keys }));
}

/// POST /api/plugins/draft —— 模型自产插件提交进 draft 隔离区（027）。
/// 规范化（source=model_generated、权限清空）在 draft::submit 里强制执行。
pub(super) async fn submit_draft(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let name = req
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let manifest = req.get("manifest").cloned().unwrap_or(json!({}));
    let mut files = std::collections::BTreeMap::new();
    if let Some(obj) = req.get("files").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                files.insert(k.clone(), s.to_string());
            }
        }
    }
    match crate::plugin::draft::submit(&name, &manifest, &files) {
        Ok(()) => {
            let disabled = state
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .disabled_plugins
                .clone();
            let list = crate::plugin::ui::scan_all(&disabled);
            (StatusCode::OK, Json(json!({ "ok": true, "plugins": list })))
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

/// POST /api/plugins/promote —— draft 一键转正（落盘持久化、来源改 user、重扫注册表）。
pub(super) async fn promote_draft(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let name = req
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    match crate::plugin::draft::promote(&name) {
        Ok(paths) => {
            let disabled = state
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .disabled_plugins
                .clone();
            let list = crate::plugin::ui::scan_all(&disabled);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "written": paths, "plugins": list })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

/// DELETE /api/plugins/draft?name= —— 丢弃 draft（内存即清，WASM 注册表同步回收）。
pub(super) async fn discard_draft(
    State(state): State<AppState>,
    Query(q): Query<PluginDataQueryName>,
) -> (StatusCode, Json<Value>) {
    if crate::plugin::draft::discard(&q.name) {
        let disabled = state
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .disabled_plugins
            .clone();
        let list = crate::plugin::ui::scan_all(&disabled);
        (StatusCode::OK, Json(json!({ "ok": true, "plugins": list })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("没有名为 {} 的 draft", q.name) })),
        )
    }
}

#[derive(Deserialize)]
pub(super) struct PluginDataQueryName {
    name: String,
}

#[derive(Deserialize)]
pub(super) struct PluginDataQuery {
    name: String,
    key: String,
}

/// GET /api/plugin/data?name=&key= —— 插件命名空间读（存储一门的插件侧 API）。
pub(super) async fn read_plugin_data(Query(q): Query<PluginDataQuery>) -> Response {
    match crate::storage::plugin_read(&q.name, &q.key) {
        Ok(Some(v)) => (StatusCode::OK, Json(json!({ "ok": true, "value": v }))).into_response(),
        // 2026-10-08 修：404 原是纯文本「键不存在」——该端点其余分支与全部其它 API
        // 错误都是 JSON，插件前端对 404 直接 resp.json() 会抛异常而不是走到空值分支。
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "键不存在" })),
        )
            .into_response(),
        Err(e) => (StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response(),
    }
}

/// PUT /api/plugin/data {name, key, value} —— 插件命名空间写（JSON ≤64KB；越权/超限审计拒绝）。
pub(super) async fn write_plugin_data(Json(req): Json<Value>) -> (StatusCode, Json<Value>) {
    let name = req.get("name").and_then(Value::as_str).unwrap_or("");
    let key = req.get("key").and_then(Value::as_str).unwrap_or("");
    let Some(value) = req.get("value") else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 value" })),
        );
    };
    match crate::storage::plugin_write(name, key, value) {
        Ok(bytes) => (StatusCode::OK, Json(json!({ "ok": true, "bytes": bytes }))),
        Err(e) => (StatusCode::FORBIDDEN, Json(json!({ "error": e }))),
    }
}

/// DELETE /api/plugin/data?name=&key= —— 插件命名空间删。
pub(super) async fn delete_plugin_data(
    Query(q): Query<PluginDataQuery>,
) -> (StatusCode, Json<Value>) {
    match crate::storage::plugin_delete(&q.name, &q.key) {
        Ok(found) => (StatusCode::OK, Json(json!({ "ok": true, "found": found }))),
        Err(e) => (StatusCode::FORBIDDEN, Json(json!({ "error": e }))),
    }
}

/// GET /plugins/{name} —— 插件静态资源；空路径取 manifest 的默认 UI 文件。
pub(super) async fn plugin_entry(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    serve_plugin(&state, &name, "")
}

/// GET /plugins/{name}/{*path} —— 扩展目录内的静态资源。
pub(super) async fn plugin_asset(
    State(state): State<AppState>,
    AxumPath((name, path)): AxumPath<(String, String)>,
) -> Response {
    serve_plugin(&state, &name, &path)
}

#[derive(Debug, Deserialize)]
pub struct PluginToolReq {
    /// 哪个插件发起的（审计与确认文案用）
    #[serde(default)]
    pub plugin: String,
    /// 当前会话：审批档位按会话取（缺省用全局默认档）
    #[serde(default)]
    pub session: String,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
    /// 前端已经向用户确认过（只有桥的 tool.run 会在 confirmAsk 之后带 true）
    #[serde(default)]
    pub approved: bool,
}

/// POST /api/plugins/tool —— 插件桥 `tool.run` 的服务端：插件调宿主工具。
///
/// 安全口径与 agent 走同一套单点：
/// - 风险分级 `rules::evaluate_risk`；
/// - 红线 `rules::red_line_hold` 必问；
/// - 档位映射 `rules::should_ask_approval`（含完全访问档的 unsandboxed_approval）；
/// - 本会话已授权的同类 scope 复用（与 ChatGate 同一份 approved_scopes）；
/// - 执行走 `tools::execute` + 同一套沙箱/工作区配置。
///   需要确认时先回 `need_approval`，前端确认后带 approved=true 重发——不在服务端挂起
///   等审批（插件桥没有 SSE 通道，挂起会死等）。
pub(super) async fn plugin_tool(
    State(state): State<AppState>,
    Json(req): Json<PluginToolReq>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let tool = req.tool.trim().to_string();
    if tool.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 tool" })),
        ));
    }
    let args_json = match &req.args {
        Value::Null => "{}".to_string(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let args_val: Value = serde_json::from_str(&args_json).unwrap_or_else(|_| json!({}));
    let ws = crate::tools::workspace_root();
    if crate::tools::find(&tool).is_none()
        && !tool.starts_with(crate::plugin::wasm::PREFIX)
        && !tool.starts_with(crate::mcp::PREFIX)
    {
        // 未知工具直接拒：执行层本来也会报「未知工具」，这里先把人话回给插件
        return Ok(Json(
            json!({ "ok": false, "error": format!("未知工具：{tool}") }),
        ));
    }
    let (risk, reason) = crate::core::rules::evaluate_risk(&tool, &args_val, &ws);
    let mode = {
        let m = state
            .session_approval
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&req.session)
            .cloned();
        m.unwrap_or_else(|| {
            state
                .approval_mode
                .read()
                .map(|m| m.clone())
                .unwrap_or_default()
        })
    };
    let unsandboxed_mode = matches!(mode.as_str(), "full-access" | "local");
    let need_approval = if crate::core::rules::red_line_hold(&tool, &args_val, &ws) {
        true
    } else if unsandboxed_mode && state.agent_cfg.unsandboxed_approval {
        risk >= crate::core::rules::RiskLevel::Dangerous
    } else {
        let scope = crate::core::rules::approval_scope(&tool, &args_val, risk);
        let remembered = state
            .approved_scopes
            .lock()
            .ok()
            .and_then(|m| m.get(&req.session).map(|s| s.contains(&scope)))
            .unwrap_or(false);
        !remembered && crate::core::rules::should_ask_approval(&mode, risk)
    };
    if need_approval && !req.approved {
        return Ok(Json(json!({
            "ok": false,
            "need_approval": true,
            "risk": risk.label(),
            "reason": reason,
            "mode": mode,
        })));
    }
    let cfg = crate::tools::ExecConfig {
        sandbox: (*state.sandbox_cfg).clone(),
        max_chars: state.agent_cfg.tool_result_max_chars.min(200_000),
        // 与 ChatGate::sandbox_enabled 同一口径：完全访问 + 显式开本机直跑才脱沙箱
        unsandboxed: unsandboxed_mode && state.agent_cfg.allow_unsandboxed,
        // 与 ChatGate::file_tools_unconfined 同一口径：auto / full-access 允许越出工作区
        fs_unconfined: matches!(
            mode.as_str(),
            "auto" | "full-auto" | "auto-edit" | "full-access" | "local"
        ),
        cpu_percent: crate::sandbox::SANDBOX_CPU_PERCENT,
        workspace: ws,
        // 插件调用是单次请求：没有停止信号/阻塞提问通道（ask 工具会按无人值守报错）
        cancel: None,
        ask: None,
    };
    let result = crate::tools::execute(&cfg, &tool, &args_json).await;
    let ok = result.is_ok();
    // 审计：哪个插件、在哪个会话、以什么档位调了什么工具、结果如何
    crate::observability::event(
        crate::observability::EventType::State,
        json!({
            "kind": "plugin.tool",
            "plugin": req.plugin,
            "session": req.session,
            "tool": tool,
            "risk": risk.label(),
            "mode": mode,
            "approved": req.approved,
            "ok": ok,
        }),
    );
    match result {
        Ok(text) => Ok(Json(json!({ "ok": true, "text": text }))),
        Err(e) => Ok(Json(json!({ "ok": false, "error": e }))),
    }
}

/// 分发扩展资产：越界/缺失一律 404（不区分，避免探测目录结构）；停用的也 404。
fn serve_plugin(state: &AppState, name: &str, rel: &str) -> Response {
    let disabled = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .disabled_plugins
        .clone();
    if disabled.iter().any(|d| d == name) {
        return (StatusCode::NOT_FOUND, "插件已停用").into_response();
    }
    // 清单拒载（manifest 坏了/入口缺失）与停用同一把尺子：不服务任何资产
    let list = crate::plugin::ui::scan(&disabled);
    if let Some(e) = list.iter().find(|e| e.name == name)
        && !e.ok
    {
        return (
            StatusCode::NOT_FOUND,
            format!(
                "插件未加载：{}",
                e.error.clone().unwrap_or_else(|| "清单不可用".into())
            ),
        )
            .into_response();
    }
    // （027）：draft 面板资产走内存 overlay——键必须与提交时的文件名完全一致，
    // 不做路径拼接（构造上无穿越）；命中即返回，未命中落回磁盘路径。
    let eff_rel = if rel.trim().is_empty() {
        crate::plugin::draft::default_ui_file(name)
    } else {
        Some(rel.to_string())
    };
    if let Some(eff) = eff_rel
        && let Some(bytes) = crate::plugin::draft::read_file(name, &eff)
    {
        let ct = crate::plugin::ui::content_type(std::path::Path::new(&eff));
        return ([(CONTENT_TYPE, ct)], bytes).into_response();
    }
    let rel = if rel.trim().is_empty() {
        list.iter()
            .find(|e| e.name == name)
            .map(|e| {
                if e.mount.is_empty() {
                    e.install.clone()
                } else {
                    e.mount.clone()
                }
            })
            .unwrap_or_default()
    } else {
        rel.to_string()
    };
    match crate::plugin::ui::resolve_asset(name, &rel) {
        Ok(p) => match std::fs::read(&p) {
            Ok(bytes) => {
                ([(CONTENT_TYPE, crate::plugin::ui::content_type(&p))], bytes).into_response()
            }
            Err(e) => (StatusCode::NOT_FOUND, format!("读文件失败: {e}")).into_response(),
        },
        Err(e) => (StatusCode::NOT_FOUND, e).into_response(),
    }
}

/// GET /api/plugin-maker/prompt —— 插件制作器的提示词模板。
/// 2026-12-05 插件制作器迁宿主 Svelte：模板从插件页搬到运行时可读文件
/// `prompts/plugin-maker.md`（WAT 示例 `prompts/plugin-maker.wat`）。
/// 数据目录优先、应用目录兜底——改模板不用重编译宿主。
pub(super) async fn maker_prompt() -> Json<Value> {
    fn read(name: &str) -> String {
        let data = crate::config::data_root().join("prompts").join(name);
        let app = crate::config::app_root().join("prompts").join(name);
        for p in [&data, &app] {
            if let Ok(t) = std::fs::read_to_string(p) {
                return t;
            }
        }
        String::new()
    }
    Json(json!({
        "ok": true,
        "prompt": read("plugin-maker.md"),
        "wat": read("plugin-maker.wat"),
        // 插件长期放数据目录，不跟工作区走（制作器提示词用）
        "plugins_dir": crate::config::data_root().join(crate::plugin::ui::DIR).display().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 插件开关必须推 settings_changed，且联动命中功能键时把它带在 keys 里。
    ///
    /// 回归的是 2026-10-06 的真机实测：关掉星云插件，左下角「记忆库」按钮还在。
    /// 后端联动早写对了 settings.features.galaxy（落盘为证），但这个端点是唯一
    /// 不推事件的写入面——前端 toggleExt 只更新 extList，settings 派生的界面状态
    /// （侧栏入口看 features.galaxy）停在旧值，直到重启才对上。
    ///
    /// 事件形状即前端契约：kind=settings_changed（UI_OPS 表里它的 run 是
    /// loadExt + loadSettings）。keys 的顺序与内容是断言对象——换形状前端就刷不到。
    ///
    /// 注：这里钉的是事件本身的形状与「确实推了」；handler 里那次调用靠 code review 兜
    /// （本仓无 HTTP 层测试基座，为一个 emit 造一套 AppState 不划算）。
    #[test]
    fn plugin_toggle_pushes_settings_changed_with_feature_key() {
        // 事件总线是进程级广播，别的测试也可能在推：只认形状完全对上的那条
        fn drain_for_galaxy(rx: &mut tokio::sync::broadcast::Receiver<Value>) -> Option<Value> {
            for _ in 0..64 {
                match rx.try_recv() {
                    Ok(v) => {
                        let keys = v.get("keys").and_then(Value::as_array);
                        let want = keys.is_some_and(|k| {
                            k.iter()
                                .filter_map(Value::as_str)
                                .eq(["disabled_plugins", "galaxy"])
                        });
                        if v.get("kind").and_then(Value::as_str) == Some("settings_changed") && want
                        {
                            return Some(v);
                        }
                    }
                    Err(_) => break,
                }
            }
            None
        }

        let mut rx = crate::server::ui_events::test_subscribe();
        emit_plugin_settings_changed("galaxy");
        let ev = drain_for_galaxy(&mut rx)
            .expect("必须推 settings_changed：前端靠它重拉 settings（侧栏入口看 features.galaxy）");
        assert_eq!(ev["kind"], "settings_changed");
        assert_eq!(
            ev["keys"].as_array().map(|a| a.len()).unwrap_or(0),
            2,
            "联动命中功能键时要带上它: {ev}"
        );

        // 没声明 feature 的普通插件也推（disabled_plugins 一直在变），只是 keys 只有一项
        let mut plain = crate::server::ui_events::test_subscribe();
        emit_plugin_settings_changed("");
        let ev2 = plain
            .try_recv()
            .expect("普通插件开关也要推 settings_changed");
        assert_eq!(
            ev2["keys"].as_array().map(|a| a.len()).unwrap_or(0),
            1,
            "无联动时 keys 只有 disabled_plugins: {ev2}"
        );
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;

    /// 2026-10-08 修：env/headers 明文回显把第三方密钥递给任何本机调用方。
    /// 脱敏后只剩键名 + 尾 2 位（短值全遮），键名保留供确认「存没存」。
    #[test]
    fn mcp_secret_maps_are_masked() {
        let mut m = std::collections::BTreeMap::new();
        m.insert(
            "API_KEY".to_string(),
            "sk-super-secret-token-1234".to_string(),
        );
        m.insert("SHORT".to_string(), "ab".to_string());
        m.insert("EMPTY".to_string(), String::new());
        let v = mask_secret_map(&m);
        let arr = v.as_array().unwrap();
        let find = |k: &str| arr.iter().find(|e| e["key"] == k).unwrap().clone();
        let api = find("API_KEY");
        let hint = api["hint"].as_str().unwrap();
        assert!(
            hint.starts_with("••••") && hint.ends_with("34"),
            "只留尾 2 位: {hint}"
        );
        assert!(!hint.contains("secret"), "正文不得泄露: {hint}");
        assert_eq!(find("SHORT")["hint"].as_str().unwrap(), "••••", "短值全遮");
        assert_eq!(find("EMPTY")["hint"].as_str().unwrap(), "", "空值留空");
        // 空映射 → 空数组（不是 null）
        let empty = mask_secret_map(&std::collections::BTreeMap::new());
        assert_eq!(empty.as_array().unwrap().len(), 0);
    }
}
