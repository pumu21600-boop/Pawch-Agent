use super::*;

/// 面板默认视口尺寸（launch 的 --window-size 一致；前端按比例换算点击坐标）。
pub const VIEWPORT_W: i64 = 1280;
pub const VIEWPORT_H: i64 = 900;

/// 面板地址栏准入：用户自主输入，file:// 放行（开自己的本地文件/agent 生成的
/// HTML 报告是正当场景）；其余规则与 agent 工具侧一致（http(s)/about:blank）。
pub(crate) fn check_panel_url(url: &str) -> Result<(), BrowserError> {
    if url.starts_with("file://") {
        return Ok(());
    }
    check_url(url)
}

/// 面板状态：浏览器是否在跑 + 全部标签页（含可见/加载/挂起）+ 可见页弹窗。
///
/// 2026-10-30：原先整段持着全局 SESSION 锁做三件慢事（3s 探活、逐 tab 关页、
/// 每 tab 两次 CDP evaluate），而前端每 2s 轮询一次——页面一卡死，agent 的
/// browser 工具（走 current_session）就排在锁后面无限等。现在锁内只做快照
/// （克隆 Arc），探活/摘死页/取标题全部在锁外做。
pub async fn panel_state() -> Value {
    let snapshot = SESSION.lock().await.clone();
    let Some(s) = snapshot else {
        return json!({ "running": false, "tabs": [], "dialog": null, "mode": "headless" });
    };
    let mode = mode_name(s.mode);
    if !session_alive(&s).await {
        // 端口没了（壳关了/浏览器进程死了）：会话整体作废——下次动作会自动重建。
        // 只摘「全局登记仍是它」的会话，kill 在锁外做（避免误杀别人刚重建的新会话）。
        log("browser.stale", json!({}));
        if let Some(dead) = take_session_if_current(&s).await {
            kill_child(&dead);
        }
        return json!({ "running": false, "tabs": [], "dialog": null, "mode": mode });
    }
    // 端口活着也要摘僵尸 tab：壳重启后 9223 复生，但旧连接的 actor 早退了。
    // 同样不持全局锁：先只读算清单，再逐个关。
    let dead: Vec<String> = s
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|t| !t.cdp.is_alive())
        .map(|t| t.id.clone())
        .collect();
    for id in &dead {
        close_tab(&s, id).await;
    }
    // 只有在「确实摘掉了死页」后才判定全死并回收会话：shell_launch 起步本来就是 0 标签，
    // 建第一页期间（最多等 8s）前端 2s 轮询不应把刚建好的空会话误杀（2026-12-10 实锤）。
    if !dead.is_empty() && s.tabs.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        // 全死：摘除登记并回收（下一次动作 ensure_session 会重建，这里不抢着拉）
        log("browser.stale", json!({ "reason": "tabs-dead" }));
        if let Some(dead_session) = take_session_if_current(&s).await {
            kill_child(&dead_session);
        }
        return json!({ "running": false, "tabs": [], "dialog": null, "mode": mode });
    }
    let mut briefs = s.tab_briefs().await;
    let visible = s.visible();
    // loading / dialog 只对可见页细算（其余页不值得花 CDP 往返）
    let mut dialog = Value::Null;
    if let Some(vid) = &visible {
        let tab = s
            .tabs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|t| &t.id == vid)
            .cloned();
        if let Some(tab) = tab {
            // 弹窗开着时先报弹窗（页面脚本阻塞，readyState 求值会白等超时）
            if let Some(d) = tab.dialog.lock().await.clone() {
                dialog = json!({ "kind": d.kind, "message": d.message, "defaultPrompt": d.default_prompt });
            } else if let Ok(Ok(ready)) = tokio::time::timeout(
                std::time::Duration::from_millis(1200),
                tab.cdp
                    .evaluate_in_isolated_world(ISOLATED_WORLD, "document.readyState"),
            )
            .await
                && let Some(st) = ready.as_str()
            {
                for b in briefs.iter_mut() {
                    if b.id == tab.id {
                        b.loading = st != "complete";
                    }
                }
            }
        }
    }
    let viewport_mode = s.viewport_preset();
    let viewport_zoom = s
        .last_rect
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map(|(x, y, w, h)| compute_layout(x, y, w, h, viewport_mode).zoom)
        .unwrap_or(1.0);
    json!({
        "running": true,
        "mode": mode_name(s.mode),
        "port": s.port,
        "tabs": briefs.iter().map(TabBrief::to_json).collect::<Vec<_>>(),
        "dialog": dialog,
        "viewportMode": viewport_mode.as_str(),
        "viewportZoom": viewport_zoom,
        // agent 工具最近一次碰浏览器的时间戳（0 = 没有过）——前端据此自动唤起面板
        "agentTouched": s.agent_touched_ms.load(Ordering::Relaxed),
        "agentTab": s.agent_tab_now(),
        // 壳主窗口是否「看得见」（未最小化、未被完全遮挡；2026-11-09）：看不见时
        // 可见网页的动画会被冻结。前端与真机排障都看这个字段，缺了「面板开着
        // 却不动」就分不清是冻结门还是矩形问题。
        "windowVisible": crate::browser::shell::window_visible(),
    })
}

/// 宿主模式名（透给前端：shell = 壳里托管真 webview，headless = 截图帧流）。
pub(crate) fn mode_name(mode: HostMode) -> &'static str {
    match mode {
        HostMode::Shell => "shell",
        HostMode::Headless => "headless",
    }
}

/// 面板开新标签页（可选直接导航）。`native` = 调用方就是桌面壳里的那个客户端
/// （见 BrowserSession::panel_showing 的注释）——只有它能置「面板在看」。
pub async fn panel_new(url: Option<String>, native: bool) -> Result<Value, String> {
    let url = url.unwrap_or_else(|| "about:blank".into());
    if url != "about:blank" {
        check_panel_url(&url).map_err(|e| e.to_string())?;
    }
    let session = ensure_session().await?;
    session.touch();
    let tab = create_tab(&session, &url, false).await?;
    session.set_visible(&tab.id);
    if native {
        session.set_shell_tab(&tab.id);
        session.set_showing(true); // 面板在建页 = 人在看
    }
    sweep_session(&session).await;
    Ok(json!({ "id": tab.id }))
}

/// 面板导航（地址栏回车）。`native` 见 `panel_viewport`：只有壳里那个客户端的导航
/// 该把壳里的 webview 显示出来。
pub async fn panel_navigate(id: &str, url: &str, native: bool) -> Result<Value, String> {
    check_panel_url(url).map_err(|e| e.to_string())?;
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    if native {
        session.set_shell_tab(id);
        session.set_showing(true);
    }
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    match navigate_tab(&tab, url).await {
        Ok(_) => {
            sweep_session(&session).await;
            // 落点检查：面板用户手输的 URL 停在错误页时，红字给出人话 + 代理诊断
            if let Some(msg) = chrome_error_note(&tab).await {
                return Err(msg);
            }
            Ok(json!({ "ok": true }))
        }
        Err(e) => {
            if e.contains("连接已断开") {
                close_internal("dead").await;
                return Err(format!("导航失败: {}", friendly_backend_error(&e)));
            }
            // 失败也先查落点（CDP 超时时 Chromium 往往还在连接，错误页稍后才落地）
            let msg = chrome_error_note_wait(&tab, 12_000)
                .await
                .unwrap_or_else(|| friendly_backend_error(&e));
            Err(format!("导航失败: {msg}"))
        }
    }
}

/// 面板截图：PNG 字节（旧路径保留；帧流不可用时回落）。
pub async fn panel_screenshot(id: &str) -> Result<Vec<u8>, String> {
    let session = current_session().await?;
    // 渲染/截图轮询不算用户操作（2026-12-11）：否则空闲回收永远等不到空闲。
    session.set_visible(id);
    let tab = get_tab(&session, id)?;
    ensure_live(&tab).await?;
    // 弹窗开着时页面脚本阻塞，readyState 求值会白等超时——直接跳过等待
    let dialog_open = tab.dialog.lock().await.is_some();
    for _ in 0..4 {
        if dialog_open {
            break;
        }
        let st = tab
            .cdp
            .call(
                "Runtime.evaluate",
                json!({ "expression": "document.readyState", "returnByValue": true }),
            )
            .await
            .ok()
            .and_then(|v| {
                v.get("result")
                    .and_then(|r| r.get("value"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        match st.as_deref() {
            Some("loading") => tokio::time::sleep(Duration::from_millis(200)).await,
            _ => break,
        }
    }
    let res = tab
        .cdp
        .call("Page.captureScreenshot", json!({ "format": "png" }))
        .await?;
    let data = res
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "截图结果缺 data".to_string())?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| format!("截图 base64 解码失败: {e}"))
}

/// 面板帧：screencast 最新 JPEG（内存直出，零 CDP 往返）；
/// 没有帧（screencast 刚起步/失败）时回落 captureScreenshot（PNG）。
/// 轮询即「有客户端要帧」的信号，驱动 screencast 门控（壳里看真页面不编码）。
/// `native` = 调用方就是壳里那个客户端：轮询帧对它来说是"壳里看真页面"，本来就不该
/// 因此把壳的 webview 显示出来（显示只归壳面板自己的 activate/viewport 管）。
pub async fn panel_frame(id: &str, native: bool) -> Result<(Vec<u8>, &'static str), String> {
    let session = current_session().await?;
    // 帧轮询不算用户操作：只有真实交互（点击/输入/导航/滚动…）才刷新活跃时间，
    // 否则面板每帧 polling 会把空闲时间一直压回 0，空闲回收永远不会触发。
    session
        .last_frame_poll_ms
        .store(now_ms(), Ordering::Relaxed);
    session.set_visible(id);
    if native {
        session.set_shell_tab(id);
        session.set_showing(true); // 轮询帧 = 有客户端在面板里看
    }
    let tab = get_tab(&session, id)?;
    ensure_live(&tab).await?;
    sweep_session(&session).await; // 可见页 screencast 拉起；首帧到达前走下面的回落
    if let Some(f) = tab.frame.lock().await.clone() {
        return Ok((f.data, "image/jpeg"));
    }
    Ok((panel_screenshot(id).await?, "image/png"))
}

/// 面板设置标签页视口（截图尺寸跟随面板大小——固定 1280×900 会在窄面板里
/// 显示得又小又留大黑边，视口=面板尺寸才对）。x/y 是面板
/// 内容区在壳窗口里的左上角（shell 模式据此把 child webview 摆到面板位置上）。
/// `native` = 调用方就是壳里那个客户端（见 BrowserSession::panel_showing 的注释）——
/// **只有它的 x/y 是壳窗口坐标**。浏览器直开 5173 的第二个客户端也走这个接口（截图要跟
/// 它自己的面板尺寸），但它的 x/y 是那个浏览器窗口的坐标：拿来挪壳里的 webview，页面就
/// 整体漂到别的位置上去（真机实测「界面卡位」：壳里网页浮在错误位置、盖住聊天列右侧）。
pub async fn panel_viewport(
    id: &str,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    device: Option<&str>,
    native: bool,
) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    if native {
        session.set_shell_tab(id);
        session.set_showing(true);
    }
    let tab = get_tab(&session, id)?;
    ensure_live(&tab).await?;
    let w = w.clamp(200, 1600);
    let h = h.clamp(200, 2400);
    let prev_preset = session.viewport_preset();
    let preset = device
        .and_then(ViewportPreset::parse)
        .unwrap_or(prev_preset);
    if device.is_some() && preset != prev_preset {
        session.set_viewport_preset(preset);
    }
    let layout = compute_layout(x, y, w, h, preset);
    let is_shell = session.mode == HostMode::Shell;
    apply_tab_emulation(&tab, layout, is_shell, preset != prev_preset).await?;
    // shell 模式：把壳里的 webview 挪到面板内容区并应用四态硬件缩放（用户看到的就是
    // CDP 驱动的那个页面）。非壳客户端（浏览器直开 5173）的矩形只用于它自己的截图尺寸，
    // **不碰壳的 webview**。
    if is_shell
        && native
        && let Some(label) = tab.shell_label.as_deref()
    {
        if !(x >= 0 && y >= 0 && w >= 200 && h >= 200) {
            return Ok(json!({
                "ok": true,
                "skipped": "rect-insane",
                "w": layout.logical_w,
                "h": layout.logical_h,
                "displayX": layout.display_x,
                "displayY": layout.display_y,
                "displayW": layout.display_w,
                "displayH": layout.display_h,
                "zoom": layout.zoom,
                "device": layout.preset.as_str(),
            }));
        }
        *session.last_rect.lock().unwrap_or_else(|e| e.into_inner()) = Some((x, y, w, h));
        if !session.shell_suppressed() {
            shell::rect_with_zoom(
                label,
                layout.display_x as f64,
                layout.display_y as f64,
                layout.display_w as f64,
                layout.display_h as f64,
                layout.zoom,
            );
        }
        let tabs = session
            .tabs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let shell_tab = session.shell_tab();
        sync_shell_visibility(&session, &tabs, &shell_tab).await;
    }
    Ok(json!({
        "ok": true,
        "w": layout.logical_w,
        "h": layout.logical_h,
        "displayX": layout.display_x,
        "displayY": layout.display_y,
        "displayW": layout.display_w,
        "displayH": layout.display_h,
        "zoom": layout.zoom,
        "device": layout.preset.as_str(),
    }))
}

/// 解析「在默认浏览器中打开」的目标参数：
/// - `http` / `https` 原样交给 `explorer.exe`；
/// - 本地 `file://` 放行存在的普通本地文件，并转成本地文件路径交给 `explorer.exe`
///   （避免含 `#hash` 或中文百分号编码的 `file://` URL 被 explorer 吞掉）；
///   拒绝远程 UNC 共享路径与非 http(s)/file 协议。
fn resolve_external_open_target(url: &str) -> Result<std::ffi::OsString, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("地址不合法: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed.as_str().into()),
        "file" => {
            if parsed
                .host_str()
                .is_some_and(|h| !h.is_empty() && !h.eq_ignore_ascii_case("localhost"))
            {
                return Err("拒绝打开远程 UNC 文件路径".into());
            }
            let path = parsed
                .to_file_path()
                .map_err(|_| "本地文件路径不合法".to_string())?;
            if !path.is_file() {
                return Err("本地文件不存在或不是普通文件".into());
            }
            Ok(path.into_os_string())
        }
        other => Err(format!(
            "只允许在系统浏览器打开 http(s) 或本地文件（当前 {other}）"
        )),
    }
}

/// 用系统默认浏览器打开一个地址（优先经前台桌面壳转发以把目标浏览器带到前台，
/// 壳不在时回退本进程直接调 explorer.exe）。
pub(crate) fn open_url_in_system(url: &str) -> Result<Value, String> {
    let target = resolve_external_open_target(url)?;
    if let Some(s) = target.to_str()
        && shell::open_external(s)
    {
        return Ok(json!({ "ok": true }));
    }
    Command::new("explorer")
        .arg(target)
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    Ok(json!({ "ok": true }))
}

/// 「在默认浏览器中打开」当前标签页。
pub async fn panel_open_external(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    let url = tab
        .cdp
        .evaluate_in_isolated_world(ISOLATED_WORLD, "location.href")
        .await
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    if url.is_empty() || url == "about:blank" {
        return Err("当前是空白页，没有可打开的地址".into());
    }
    open_url_in_system(&url)
}

/// 「打开调试工具」：打开 CDP 自带的调试端点页（`http://127.0.0.1:端口/json`）——
/// 页面里每个标签的 inspect 链接就是真正的 DevTools（Chromium 官方远程调试流程）。
/// 不直接用 /json/list 返回的 devtoolsFrontendUrl：Edge 新版把它指向 aka.ms 短链，
/// 该短链已失效（302 跳必应，真机踩过）；devtools:// scheme 不是系统注册 scheme，
/// 外链起不来。
pub async fn panel_devtools_url(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    let tab = touch_tab(&session, id)?;
    // shell 模式：child webview 支持真 DevTools——直接指挥壳开（无头时代做不到的事）
    if session.mode == HostMode::Shell {
        let Some(label) = tab.shell_label.as_deref() else {
            return Err("该标签页不在桌面壳里（无头模式）".into());
        };
        shell::devtools(label, true);
        return Ok(json!({ "ok": true, "opened": true }));
    }
    Ok(json!({
        "ok": true,
        "opened": false,
        "hint": "无头模式的页面没有真 DevTools；点「在默认浏览器中打开」后按 F12"
    }))
}

/// 面板点击（视口坐标）→ 等可能的导航沉降。
pub async fn panel_click(id: &str, x: i64, y: i64) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    click_and_settle(&tab, x, y, MouseButton::Left, 0)
        .await
        .map_err(|e| format!("点击失败: {e}"))?;
    Ok(json!({ "ok": true }))
}

/// 面板输入：向当前聚焦元素插文本（点过输入框后用）。
pub async fn panel_type(id: &str, text: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    if !text.is_empty() {
        tab.cdp
            .call("Input.insertText", json!({ "text": text }))
            .await?;
    }
    Ok(json!({ "ok": true }))
}

/// 面板按键（如 Enter 提交搜索）。
pub async fn panel_key(id: &str, key: &str, code: i64) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    for t in ["rawKeyDown", "keyUp"] {
        tab.cdp
            .call(
                "Input.dispatchKeyEvent",
                json!({ "type": t, "key": key, "windowsVirtualKeyCode": code }),
            )
            .await?;
    }
    Ok(json!({ "ok": true }))
}

/// 面板滚轮。
pub async fn panel_scroll(id: &str, delta_y: i64) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    tab.cdp
        .call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseWheel", "x": VIEWPORT_W / 2, "y": VIEWPORT_H / 2, "deltaX": 0, "deltaY": delta_y }),
        )
        .await?;
    Ok(json!({ "ok": true }))
}

pub async fn panel_back(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    history_go(&tab, -1).await.map_err(|e| e.to_string())?;
    tab.cdp.invalidate_worlds();
    Ok(json!({ "ok": true }))
}

pub async fn panel_forward(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    history_go(&tab, 1).await.map_err(|e| e.to_string())?;
    tab.cdp.invalidate_worlds();
    Ok(json!({ "ok": true }))
}

pub async fn panel_reload(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    session.set_visible(id);
    let tab = touch_tab(&session, id)?;
    ensure_live(&tab).await?;
    tab.cdp.call("Page.reload", json!({})).await?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    tab.cdp.invalidate_worlds();
    Ok(json!({ "ok": true }))
}

/// 面板关标签页；全部关完浏览器进程自然退出。
pub async fn panel_close_tab(id: &str) -> Result<Value, String> {
    let session = current_session().await?;
    close_tab(&session, id).await;
    Ok(json!({ "ok": true }))
}

/// 关闭除 keep_id 以外的所有标签页（没有活跃会话时直接返回 ok）。
pub async fn panel_close_other_tabs(keep_id: &str) -> Result<Value, String> {
    let Ok(session) = current_session().await else {
        return Ok(json!({ "ok": true, "closed": 0 }));
    };
    let victims: Vec<String> = session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|t| t.id != keep_id)
        .map(|t| t.id.clone())
        .collect();
    let count = victims.len();
    for id in victims {
        close_tab(&session, &id).await;
    }
    Ok(json!({ "ok": true, "closed": count }))
}

/// 关闭当前会话的全部标签页。
pub async fn panel_close_all_tabs() -> Result<Value, String> {
    let Ok(session) = current_session().await else {
        return Ok(json!({ "ok": true, "closed": 0 }));
    };
    let victims: Vec<String> = session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|t| t.id.clone())
        .collect();
    let count = victims.len();
    for id in victims {
        close_tab(&session, &id).await;
    }
    Ok(json!({ "ok": true, "closed": count }))
}

/// 菜单浮层当前打开的类型（None = 关闭，Some("more") = 「⋯」更多菜单，
/// Some("viewport") = 四态视口下拉菜单）。壳侧菜单关闭由浮层页回传，服务端是唯一真相源；
/// 按 kind 区分后，开着视口菜单时直接点「⋯」会无缝切换而不是误关。
pub(crate) fn menu_kind_slot() -> &'static std::sync::Mutex<Option<String>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

/// 面板浮层菜单开合（支持「⋯」更多菜单与四态视口下拉菜单）。
pub async fn panel_overlay(
    open: bool,
    toggle: bool,
    kind: Option<&str>,
    device: Option<&str>,
    req_tab: Option<&str>,
    panel: Option<(f64, f64, f64, f64)>,
    anchor: Option<(f64, f64, f64, f64)>,
) -> Result<Value, String> {
    let kind_str = match kind.map(str::trim) {
        Some("viewport") => "viewport",
        Some("rp-add") => "rp-add",
        _ => "more",
    };
    let should_open = {
        let mut g = menu_kind_slot().lock().unwrap_or_else(|e| e.into_inner());
        if toggle {
            if g.as_deref() == Some(kind_str) {
                *g = None;
                false
            } else {
                *g = Some(kind_str.to_string());
                true
            }
        } else if open {
            *g = Some(kind_str.to_string());
            true
        } else {
            *g = None;
            false
        }
    };
    if !should_open {
        shell::menu_close();
        return Ok(json!({ "ok": true, "open": false }));
    }
    let (Some(panel), Some(anchor)) = (panel, anchor) else {
        *menu_kind_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
        return Err("开菜单需要面板矩形与按钮锚点".into());
    };
    let req_tab_clean = req_tab
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (tab, session_device) = match current_session().await {
        Ok(session) => {
            session.touch();
            if session.mode != HostMode::Shell {
                return Ok(json!({ "ok": true, "open": true, "shell": false, "kind": kind_str }));
            }
            let active_tab = req_tab_clean
                .or_else(|| session.shell_tab())
                .or_else(|| {
                    session
                        .tabs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .first()
                        .map(|t| t.id.clone())
                })
                .unwrap_or_default();
            (active_tab, session.viewport_preset().as_str().to_string())
        }
        Err(_) => (req_tab_clean.unwrap_or_default(), "auto".to_string()),
    };
    let active_device = device
        .and_then(ViewportPreset::parse)
        .map(ViewportPreset::as_str)
        .unwrap_or(session_device.as_str());
    shell::menu(panel, anchor, &tab, kind_str, active_device);
    Ok(json!({
        "ok": true,
        "open": true,
        "shell": true,
        "kind": kind_str,
        "tab": tab,
        "device": active_device
    }))
}

/// 浏览器尚未启动前由前端上报的抑制期望：新建 `BrowserSession` 时直接继承，
/// 避免开着设置弹窗期间后台 Agent 首次拉起内置浏览器把网页弹到弹窗上空。
static DESIRED_SHELL_SUPPRESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn desired_shell_suppress() -> bool {
    DESIRED_SHELL_SUPPRESS.load(Ordering::Relaxed)
}

/// 壳 webview 抑制开关（2026-10-31 真机实测「设置弹窗被网页面板盖住一角」）：
/// 前端出现/关闭全屏弹层（.modal-backdrop：设置、确认、大图预览等）时上报。
/// 壳里的 child webview 是原生窗口，永远浮在 DOM 之上，前端 z-index 盖不住——
/// 只能由这里把显示收掉。只影响显示，网页与页签状态不动；suppress 变化立即
/// 触发一次可见性同步，弹层关闭后 webview 按原矩形回来。
pub async fn panel_shell_suppress(on: bool) -> Result<Value, String> {
    DESIRED_SHELL_SUPPRESS.store(on, Ordering::Relaxed);
    let Some(session) = SESSION.lock().await.clone() else {
        // 没开浏览器也先记住期望，待新会话拉起时直接继承
        return Ok(json!({ "ok": true, "suppressed": on, "idle": true }));
    };
    session.set_shell_suppress(on);
    let tabs = session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let shell_tab = session.shell_tab();
    sync_shell_visibility(&session, &tabs, &shell_tab).await;
    Ok(json!({ "ok": true, "suppressed": on }))
}

/// 面板上报可见标签页（驱动 screencast 与驻留）。
/// 空 id = 「面板不看了」——shell 模式下这是壳里 webview 隐藏的唯一信号。
/// `hide_shell = true` 且 `id` 非空 = 用户当前正停在浏览器面板的空白页（about:blank）：
/// 仍记录 `visible_tab = id`（让 `browser list` 的 `[可见]` 与 `close { others: true }` 准确知道用户当前选中页），
/// 但同时藏掉壳里的白底原生 WebView2，避免盖住空白引导页。
/// `native` = 调用方就是壳里那个客户端：只有它的「在看/不看」能置壳里 webview 的显隐
/// （浏览器直开 5173 的第二个客户端切走页签，不该把壳里的网页一起藏了）。
pub async fn panel_activate(id: &str, native: bool, hide_shell: bool) -> Result<Value, String> {
    // 「面板不看了」在根本没开浏览器时是 no-op：current_session 失败也别 400——
    // 前端关面板/切走页签都会发空 id，没有网页可藏就是成功
    if id.is_empty() {
        if let Ok(session) = current_session().await {
            session.touch();
            session.clear_visible();
            if native {
                session.clear_shell_tab();
                session.set_showing(false);
            }
            sweep_session(&session).await;
        }
        return Ok(json!({ "ok": true }));
    }
    if hide_shell {
        if let Ok(session) = current_session().await {
            if get_tab(&session, id).is_ok() {
                session.set_visible(id);
            }
            if native {
                session.clear_shell_tab();
                session.set_showing(false);
            }
            sweep_session(&session).await;
        }
        return Ok(json!({ "ok": true }));
    }
    let session = current_session().await?;
    // 菜单开着时激活/切页签 = 浮层锚定的那一页失效了，顺手关掉壳里浮层（幂等）
    if menu_kind_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .is_some()
    {
        shell::menu_close();
    }
    // 切会话/切页签只切换显示，不刷新活跃时间（否则切回来看一眼就把空闲回收计时清零了）
    let tab = get_tab(&session, id)?;
    ensure_live(&tab).await?;
    session.set_visible(id);
    if native {
        session.set_shell_tab(id);
        session.set_showing(true);
    }
    sweep_session(&session).await;
    Ok(json!({ "ok": true }))
}

/// 面板处理 JS 弹窗（页面被 alert/confirm 卡住时，用户直接在这里确定/取消）。
pub async fn panel_dialog(
    id: &str,
    accept: bool,
    prompt_text: Option<String>,
) -> Result<Value, String> {
    let session = current_session().await?;
    session.touch();
    let tab = touch_tab(&session, id)?;
    if tab.dialog.lock().await.is_none() {
        return Err("当前没有弹窗".into());
    }
    let mut params = json!({ "accept": accept });
    if let Some(t) = prompt_text {
        params["promptText"] = json!(t);
    }
    tab.cdp.call("Page.handleJavaScriptDialog", params).await?;
    *tab.dialog.lock().await = None;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::resolve_external_open_target;

    #[test]
    fn external_open_allows_http_and_safe_local_html_but_blocks_dangerous_targets() {
        assert_eq!(
            resolve_external_open_target("https://example.com/a?x=1&y=2").unwrap(),
            "https://example.com/a?x=1&y=2"
        );
        assert!(resolve_external_open_target("javascript:alert(1)").is_err());
        assert!(resolve_external_open_target("file://attacker/share/evil.html").is_err());

        let dir = std::env::temp_dir().join(format!("pawch-open-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("demo.html");
        let exe = dir.join("evil.exe");
        std::fs::write(&html, "<h1>ok</h1>").unwrap();
        std::fs::write(&exe, b"MZ").unwrap();

        let html_url = reqwest::Url::from_file_path(&html).unwrap();
        let mut with_hash = html_url.clone();
        with_hash.set_fragment(Some("pos=1,2"));
        assert_eq!(
            resolve_external_open_target(with_hash.as_str()).unwrap(),
            html.as_os_str()
        );

        let exe_url = reqwest::Url::from_file_path(&exe).unwrap();
        assert_eq!(
            resolve_external_open_target(exe_url.as_str()).unwrap(),
            exe.as_os_str()
        );
        let missing = dir.join("missing.txt");
        let missing_url = reqwest::Url::from_file_path(&missing).unwrap();
        assert!(resolve_external_open_target(missing_url.as_str()).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
