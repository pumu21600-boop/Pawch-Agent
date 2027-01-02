use super::*;

pub(crate) async fn current_session() -> Result<Arc<BrowserSession>, String> {
    // 2026-10-30：锁内只取快照，探活/摘死页都在锁外——全局 SESSION 锁不再跨网络 await
    // （否则一个卡死的页面让所有 browser 工具排队）。
    let Some(s) = SESSION.lock().await.clone() else {
        return Err("浏览器未打开：先打开一个网页".into());
    };
    // 先自愈：壳重启后旧会话里的 tab 可能全死了，不清就会把僵尸 tab 给出去
    if !session_alive(&s).await {
        log("browser.stale", json!({}));
        if let Some(dead) = take_session_if_current(&s).await {
            kill_child(&dead);
        }
        return Err("浏览器未打开：先打开一个网页".into());
    }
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
    // 仅在确实摘掉了死页且无活页剩余时重建，避免误杀刚启动尚在建首页的 shell 会话
    if !dead.is_empty() && s.tabs.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        // 全死：回收旧会话后按原语义重建一个（工具调用拿到可用会话，而不是报错）
        log("browser.stale", json!({ "reason": "tabs-dead" }));
        if let Some(dead_session) = take_session_if_current(&s).await {
            kill_child(&dead_session);
        }
        return ensure_session().await;
    }
    Ok(s)
}

/// 页面状态（隔离世界求值 + 导航历史）。
pub(crate) async fn page_state(tab: &WebTab) -> Result<PageState, BrowserError> {
    let (title, url) = tab_title_url(tab).await;
    let mut st = PageState {
        url,
        title,
        ..Default::default()
    };
    if let Ok(hist) = tab.cdp.call("Page.getNavigationHistory", json!({})).await {
        let index = hist
            .get("currentIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let count = hist
            .get("entries")
            .and_then(Value::as_array)
            .map(|a| a.len() as i64)
            .unwrap_or(0);
        st.can_go_back = index > 0;
        st.can_go_forward = index + 1 < count;
    }
    let ready = tab
        .cdp
        .evaluate_in_isolated_world(ISOLATED_WORLD, "document.readyState")
        .await
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    st.loading = !ready.is_empty() && ready != "complete";
    if let Some((w, h)) = *tab.viewport.lock().await {
        st.viewport_w = w;
        st.viewport_h = h;
    }
    st.viewport_preset = tab.viewport_preset_now().as_str().to_string();
    st.viewport_zoom = tab.viewport_zoom_now();
    st.error_count = tab.error_count().await;
    Ok(st)
}

/// Agent 工具侧 URL 准入：放行 http(s)、file:// 与 about:blank（不限制工作区内外）。
pub(crate) fn check_url(url: &str) -> Result<(), BrowserError> {
    if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("file://")
        || url == "about:blank"
    {
        return Ok(());
    }
    Err(BrowserError::new(
        ErrorCode::NavigationBlocked,
        "地址必须以 http:// / https:// / file:// 开头（或 about:blank）；工作区文件用 preview_file 方法",
    ))
}

/// file:/// URL 是否落在工作区根内（纯函数好单测；路径断言要 canonicalize 的老教训）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn file_url_in_workspace(url: &str, ws: &std::path::Path) -> Result<(), String> {
    let u = url::Url::parse(url).map_err(|_| "不是合法地址".to_string())?;
    if u.scheme() != "file" {
        return Err("非 file 地址".into());
    }
    let p = u
        .to_file_path()
        .map_err(|_| "file 地址解析失败".to_string())?;
    let p = p.canonicalize().map_err(|_| "文件不存在".to_string())?;
    let ws_canon = ws.canonicalize().map_err(|_| "工作区不存在".to_string())?;
    if p.starts_with(&ws_canon) {
        Ok(())
    } else {
        Err("工作区外".into())
    }
}

/// 工作区相对路径 → file:/// URL（preview_file 的纯函数部分，好单测）。
/// canonicalize 防相对段/符号链接漂移（「路径断言要 canonicalize」的老教训）。
pub(crate) fn workspace_file_url(ws: &std::path::Path, rel: &str) -> Result<String, String> {
    let rel_trim = rel.trim();
    if rel_trim.is_empty() {
        return Err("path 不能为空：传工作区相对路径，如 index.html 或 dist/页面.html".into());
    }
    let canon = ws.join(rel_trim).canonicalize().map_err(|_| {
        format!("工作区里没有这个文件：{rel_trim}（先确认文件名/目录，或先把文件写出来再预览）")
    })?;
    if !canon.is_file() {
        return Err(format!(
            "「{rel_trim}」不是文件（可能是目录），preview_file 只收文件"
        ));
    }
    // Windows canonicalize 给 verbatim 路径（\\?\C:\...），url crate 不认，剥掉前缀
    let plain = canon.to_string_lossy();
    let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain);
    url::Url::from_file_path(plain)
        .map(|u| u.to_string())
        .map_err(|_| format!("转本地地址失败：{plain} 不是标准绝对路径"))
}

/// 在标签页里导航并等加载完成；返回超时提示（None=正常）。会话死了返回 Err。
pub(crate) async fn navigate_tab(tab: &WebTab, url: &str) -> Result<Option<&'static str>, String> {
    let nav = tab
        .cdp
        .call_and_wait_event(
            "Page.navigate",
            json!({ "url": url }),
            "Page.loadEventFired",
            LOAD_TIMEOUT,
        )
        .await;
    match nav {
        Ok(_) => {
            tab.cdp.invalidate_worlds(); // 导航销毁了旧的隔离世界 context
            tab.reset_snapshot_state().await; // ref/diff 基线按页编号，换页即废（2026-10-08 修）
            Ok(None)
        }
        Err(e) if e.contains("等待事件超时") => {
            Ok(Some("（页面加载未在预算内完成，以下为当前状态）\n"))
        }
        Err(e) => Err(e),
    }
}

/// 历史导航（后退/前进）：Page.getNavigationHistory + navigateToHistoryEntry。
pub(crate) async fn history_go(tab: &WebTab, offset: i64) -> Result<(), BrowserError> {
    let hist = tab
        .cdp
        .call("Page.getNavigationHistory", json!({}))
        .await
        .map_err(exec_err)?;
    let index = hist
        .get("currentIndex")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let entries = hist.get("entries").and_then(Value::as_array);
    let target = index + offset;
    if let Some(entries) = entries
        && target >= 0
        && let Some(entry) = entries.get(target as usize)
        && let Some(entry_id) = entry.get("id").and_then(Value::as_i64)
    {
        tab.cdp
            .call(
                "Page.navigateToHistoryEntry",
                json!({ "entryId": entry_id }),
            )
            .await
            .map_err(exec_err)?;
        // 给导航一点沉降时间（不硬等 load：历史条目可能早已缓存）
        tokio::time::sleep(Duration::from_millis(400)).await;
        return Ok(());
    }
    Err(BrowserError::new(
        ErrorCode::CapabilityUnsupported,
        "没有更早/更晚的历史页",
    ))
}

/// wait_for 轮询 JS（隔离世界，穿透 Open Shadow DOM 与同源 iframe）：selector 出现/消失、文本出现/消失。
pub(crate) const WAIT_FOR_JS: &str = r#"((mode, needle) => {
  const roots = [];
  const collect = (r) => {
    if (!r) return;
    roots.push(r);
    const all = r.querySelectorAll ? r.querySelectorAll('*') : [];
    for (let i = 0; i < all.length; i++) {
      const n = all[i];
      if (n.shadowRoot) collect(n.shadowRoot);
      if (n.tagName === 'IFRAME') {
        try { if (n.contentDocument) collect(n.contentDocument); } catch (e) {}
      }
    }
  };
  collect(document);
  if (mode === 'selector' || mode === 'selectorGone') {
    let found = false;
    for (const r of roots) {
      try { if (r.querySelector && r.querySelector(needle)) { found = true; break; } } catch (e) {}
    }
    return mode === 'selector' ? found : !found;
  }
  let found = false;
  for (const r of roots) {
    const txt = r.body ? r.body.innerText : (r.textContent || '');
    if (txt && txt.includes(needle)) { found = true; break; }
  }
  return mode === 'text' ? found : !found;
})"#;

pub(crate) async fn wait_for(tab: &WebTab, cmd: &BrowserCommand) -> Result<String, BrowserError> {
    let (selector, text, text_gone, timeout_ms) = match cmd {
        BrowserCommand::WaitFor {
            selector,
            text,
            text_gone,
            timeout_ms,
            ..
        } => (
            selector.clone(),
            text.clone(),
            text_gone.clone(),
            *timeout_ms,
        ),
        _ => unreachable!(),
    };
    let (mode, needle) = if let Some(s) = selector {
        ("selector", s)
    } else if let Some(t) = text {
        ("text", t)
    } else if let Some(t) = text_gone {
        ("textGone", t)
    } else {
        return Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            "wait_for 需要 selector / text / text_gone 之一",
        ));
    };
    let budget = Duration::from_millis(
        timeout_ms
            .unwrap_or(WAIT_FOR_DEFAULT_MS)
            .min(WAIT_FOR_MAX_MS),
    );
    let expr = format!(
        "{WAIT_FOR_JS}({}, {})",
        serde_json::to_string(mode).unwrap(),
        serde_json::to_string(&needle).unwrap()
    );
    let deadline = Instant::now() + budget;
    loop {
        let hit = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if hit {
            return Ok(match mode {
                "selector" => format!("已出现：selector「{needle}」"),
                "selectorGone" => format!("已消失：selector「{needle}」"),
                "text" => format!("已出现：文本「{needle}」"),
                _ => format!("已消失：文本「{needle}」"),
            });
        }
        if Instant::now() > deadline {
            return Err(BrowserError::new(
                ErrorCode::Timeout,
                format!(
                    "等待超时（{}ms）：{mode}「{needle}」未满足。可先 snapshot 看当前页面",
                    budget.as_millis()
                ),
            ));
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}

/// 跨 Shadow DOM / 同源 iframe 按 ref 查找元素（供 select/check/scroll/upload/clip 共用）。
pub(crate) const FIND_REF_HELPER_JS: &str = r#"const __findRef = (ref) => {
  const cached = globalThis.__pawchRefs && globalThis.__pawchRefs[ref];
  if (cached && cached.el && cached.el.isConnected) return cached.el;
  const search = (root) => {
    if (!root || !root.querySelectorAll) return null;
    for (const n of root.querySelectorAll('[data-agent-ref]')) {
      if (n.getAttribute('data-agent-ref') === ref) return n;
    }
    for (const n of root.querySelectorAll('*')) {
      if (n.shadowRoot) { const hit = search(n.shadowRoot); if (hit) return hit; }
      if (n.tagName === 'IFRAME') {
        try { if (n.contentDocument) { const hit = search(n.contentDocument); if (hit) return hit; } } catch (e) {}
      }
    }
    return null;
  };
  return search(document);
};
const __frameOffset = (node) => {
  let ox = 0, oy = 0, win = node && node.ownerDocument && node.ownerDocument.defaultView;
  while (win && win !== window) {
    const fe = win.frameElement;
    if (!fe) break;
    const fr = fe.getBoundingClientRect();
    ox += fr.left; oy += fr.top;
    win = win.parent;
  }
  return [ox, oy];
};"#;

/// element_info：给坐标反查命中元素（穿透 Open Shadow DOM 与同源 iframe）。
pub(crate) const ELEMENT_INFO_JS: &str = r#"((x, y) => {
  const roleOf = (el) => el.getAttribute('role')
    ?? (el.matches('button,input[type=button],input[type=submit]') ? 'button'
      : el.matches('a[href]') ? 'link'
      : el.matches('input:not([type]),input[type=text],textarea') ? 'textbox' : null);
  const interactable = (el) => Boolean(roleOf(el) || el.matches('input,select,textarea,[tabindex],[contenteditable],[data-agent-ref]'));
  const hits = [];
  const seen = new Set();
  const collect = (doc, cx, cy, offX, offY) => {
    if (!doc || !doc.elementsFromPoint) return;
    for (const el of doc.elementsFromPoint(cx, cy)) {
      if (seen.has(el)) continue;
      seen.add(el);
      if (el.tagName === 'IFRAME') {
        try {
          const r = el.getBoundingClientRect();
          if (el.contentDocument) collect(el.contentDocument, cx - r.left, cy - r.top, offX + r.left, offY + r.top);
        } catch (e) {}
      }
      if (el.shadowRoot && el.shadowRoot.elementsFromPoint) {
        collect(el.shadowRoot, cx, cy, offX, offY);
      }
      if (interactable(el)) {
        const r = el.getBoundingClientRect();
        hits.push({
          ref: el.getAttribute('data-agent-ref') || null,
          tag: el.tagName.toLowerCase(),
          role: roleOf(el),
          name: (el.getAttribute('aria-label') || el.getAttribute('placeholder') || (el.innerText || '').trim() || el.value || '').slice(0, 60),
          rect: [Math.round(r.x + offX), Math.round(r.y + offY), Math.round(r.width), Math.round(r.height)],
        });
      }
    }
  };
  collect(document, x, y, 0, 0);
  return hits.slice(0, 6);
})"#;

/// select：对 <select> 按 value 或可见文本选择（支持 Shadow DOM / 同源 iframe）。
pub(crate) const SELECT_JS: &str = r#"((sel, values) => {
  const cached = globalThis.__pawchRefs && globalThis.__pawchRefs[sel];
  let el = (cached && cached.el && cached.el.isConnected) ? cached.el : null;
  if (!el) {
    const search = (root) => {
      if (!root || !root.querySelectorAll) return null;
      for (const n of root.querySelectorAll('[data-agent-ref]')) if (n.getAttribute('data-agent-ref') === sel) return n;
      for (const n of root.querySelectorAll('*')) {
        if (n.shadowRoot) { const h = search(n.shadowRoot); if (h) return h; }
        if (n.tagName === 'IFRAME') { try { if (n.contentDocument) { const h = search(n.contentDocument); if (h) return h; } } catch (e) {} }
      }
      return null;
    };
    el = search(document);
  }
  if (!el || el.tagName !== 'SELECT') return { ok: false, why: 'ref 不是 select' };
  const want = new Set(values);
  let hit = 0;
  for (const o of el.options) {
    const match = want.has(o.value) || want.has((o.text || '').trim());
    if (el.multiple) { o.selected = match; if (match) hit++; }
    else if (match) { el.value = o.value; hit++; break; }
  }
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return { ok: hit > 0, value: el.value };
})"#;

/// check：设置 checkbox/radio 勾选态（支持 Shadow DOM / 同源 iframe）。
pub(crate) const CHECK_JS: &str = r#"((sel, checked) => {
  const cached = globalThis.__pawchRefs && globalThis.__pawchRefs[sel];
  let el = (cached && cached.el && cached.el.isConnected) ? cached.el : null;
  if (!el) {
    const search = (root) => {
      if (!root || !root.querySelectorAll) return null;
      for (const n of root.querySelectorAll('[data-agent-ref]')) if (n.getAttribute('data-agent-ref') === sel) return n;
      for (const n of root.querySelectorAll('*')) {
        if (n.shadowRoot) { const h = search(n.shadowRoot); if (h) return h; }
        if (n.tagName === 'IFRAME') { try { if (n.contentDocument) { const h = search(n.contentDocument); if (h) return h; } } catch (e) {} }
      }
      return null;
    };
    el = search(document);
  }
  if (!el) return { ok: false, why: 'ref 不存在' };
  if (el.type !== 'checkbox' && el.type !== 'radio') return { ok: false, why: 'ref 不是 checkbox/radio' };
  el.checked = checked;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return { ok: true, checked: el.checked };
})"#;

/// 统一命令分发：agent 工具唯一入口。缺省 tab = agent 专用页。
///
/// 能力总闸（「插件开关就是能力总闸，关掉就是没有了」）：
/// 「浏览器」插件被停用时 agent 一律拒动。此前只有技能被收回（agent 少了说明书），
/// 工具本身照旧能跑——于是「停了还能用」，与用户看到的开关语义对不上。
/// 静默渲染抓正文（供 `web_fetch` 的 JS 渲染回退专用）：
/// 建专属后台临时标签页加载并提取 `innerText`，**不调用 `agent_activate`、不打开侧栏面板、
/// 不切换用户当前标签页**，并在返回前（无论成功或失败）销毁临时页。
pub(crate) async fn silent_render_page_text(
    url: &str,
    max_chars: usize,
) -> Result<(String, Option<String>), String> {
    if !capability_on() {
        return Err(BROWSER_OFF_MSG.to_string());
    }
    check_url(url).map_err(String::from)?;
    let session = ensure_session().await?;
    session.touch();
    let tab = create_tab(&session, "about:blank", false).await?;
    let res = async {
        navigate_tab(&tab, url)
            .await
            .map_err(|e| friendly_backend_error(&e))?;
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        let final_url = current_page_url(&tab).await;
        let val = tab
            .cdp
            .evaluate_in_isolated_world(
                ISOLATED_WORLD,
                "document.body ? document.body.innerText : ''",
            )
            .await?;
        let text = val.as_str().unwrap_or("");
        if text.trim().is_empty() {
            return Err("页面正文为空（可能还在加载或要求登录）".to_string());
        }
        Ok((truncate_str(text, max_chars), final_url))
    }
    .await;
    close_tab(&session, &tab.id).await;
    res
}

pub async fn command(args: &str, max_chars: usize) -> Result<String, String> {
    if !capability_on() {
        return Err(BROWSER_OFF_MSG.to_string());
    }
    let cmd = commands::parse(args).map_err(String::from)?;
    // preview_file 在入口折算成 navigate（file:/// 工作区文件地址）：后面的标签页解析、
    // 落点检查、快照全走同一条路，零分叉
    let cmd = match cmd {
        BrowserCommand::PreviewFile {
            path,
            screenshot,
            wait_ms,
            silent,
            full_page,
            annotate,
            tab_id,
        } => {
            let url = workspace_file_url(&crate::tools::workspace_root().to_path_buf(), &path)
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            BrowserCommand::Navigate {
                url,
                screenshot,
                wait_ms,
                silent,
                full_page,
                annotate,
                tab_id,
            }
        }
        other => other,
    };
    // 先记时间戳再执行：窗口失焦时 agent 页的「不藏」判定要在本条命令开始前就生效
    // （否则第一条 screenshot 会在隐藏的 webview 上挂住）。
    if let Ok(s) = current_session().await {
        s.agent_touched_ms.store(now_ms(), Ordering::Relaxed);
    }
    let out = dispatch(cmd, max_chars).await.map_err(String::from);
    // agent 碰过浏览器（不论成败）就记时间戳——面板据此自动唤起右侧栏。
    // 与面板显隐分开：agent 的触碰只唤醒界面，不直接把 webview 弹到聊天区上空。
    if let Ok(s) = current_session().await {
        s.agent_touched_ms.store(now_ms(), Ordering::Relaxed);
    }
    out
}

/// agent 工具的 tab 切换（new_tab / activate_tab / 显式 tab_id 交互）。
/// - 面板没开（`!session.showing()`）时不置 `panel_showing`，绝不把 webview 弹到聊天区上空；
/// - 面板**正在展示网页**（`session.showing()`）时，在壳模式下立即同步 `shell_tab`，
///   让面板瞬间跟到 agent 正在操作的那一页——否则 agent 在后台隐藏标签页里点视频播放时，
///   WebView2 会节流隐藏窗口的媒体解码（2026-12-25 超星实测卡死在 readyState=0），
///   同时用户眼前也停在旧页看不到进展。
pub(crate) async fn agent_activate(session: &Arc<BrowserSession>, id: &str) {
    session.set_agent_tab(id);
    if session.mode == HostMode::Shell {
        if session.showing() {
            session.set_shell_tab(id);
            let tabs = session
                .tabs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let shell_tab = session.shell_tab();
            sync_shell_visibility(session, &tabs, &shell_tab).await;
        }
    } else {
        session.set_visible(id);
    }
}

pub(crate) async fn dispatch(
    cmd: BrowserCommand,
    max_chars: usize,
) -> Result<String, BrowserError> {
    // 会话级命令（不作用单 tab）
    match &cmd {
        BrowserCommand::NewTab {
            url,
            screenshot,
            wait_ms,
            silent,
            full_page,
            annotate,
        } => {
            if let Some(u) = url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                check_url(u)?;
            }
            let session = ensure_session()
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            session.touch();
            let tab = create_tab(&session, "about:blank", false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            agent_activate(&session, &tab.id).await;
            sweep_session(&session).await;
            if let Some(u) = url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let err_before = tab.errors_snapshot().await.len();
                let note = navigate_tab(&tab, u)
                    .await
                    .map_err(|e| {
                        BrowserError::new(ErrorCode::BackendUnavailable, friendly_backend_error(&e))
                    })?
                    .unwrap_or("");
                if let Some(msg) = chrome_error_note(&tab).await {
                    return Err(BrowserError::new(ErrorCode::BackendUnavailable, msg));
                }
                if let Some(ms) = *wait_ms
                    && ms > 0
                {
                    tokio::time::sleep(Duration::from_millis(ms.min(15_000))).await;
                }
                let snap = take_snapshot(&tab, max_chars, None, false)
                    .await
                    .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
                let err_note = format_new_errors_since(&tab, err_before).await;
                let shot_tail = if *screenshot == Some(true) {
                    let s =
                        capture_tab_screenshot(&tab, None, *full_page, None, *annotate, *silent)
                            .await?;
                    format!("\n{s}")
                } else {
                    String::new()
                };
                return Ok(format!(
                    "已新建标签页 {} 并打开 {u}。\n{note}{snap}{err_note}{shot_tail}",
                    tab.id
                ));
            }
            return Ok(format!(
                "已新建标签页 {}（about:blank）。browser navigate 可加载地址。",
                tab.id
            ));
        }
        BrowserCommand::List => {
            let session = current_session()
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            session.touch();
            let briefs = session.tab_briefs().await;
            if briefs.is_empty() {
                return Ok("当前没有标签页。".into());
            }
            let mut out = String::from("标签页：\n");
            for b in &briefs {
                out.push_str(&format!(
                    "  {} {}{}{} 「{}」 {}\n",
                    b.id,
                    if b.agent { "[agent] " } else { "" },
                    if b.visible { "[可见] " } else { "" },
                    if b.suspended { "[已挂起] " } else { "" },
                    if b.title.is_empty() {
                        "（无标题）"
                    } else {
                        &b.title
                    },
                    if b.url.is_empty() {
                        "about:blank".to_string()
                    } else {
                        b.url.clone()
                    },
                ));
            }
            return Ok(out);
        }
        BrowserCommand::ActivateTab { tab_id } => {
            let session = current_session()
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            session.touch();
            let tab = get_tab(&session, tab_id)
                .map_err(|e| BrowserError::new(ErrorCode::CapabilityUnsupported, e))?;
            ensure_live(&tab)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            agent_activate(&session, tab_id).await;
            sweep_session(&session).await;
            return Ok(format!("已切换到标签页 {tab_id}（面板可见）。"));
        }
        BrowserCommand::Capabilities => {
            let host = match current_session().await {
                Ok(s) if s.mode == HostMode::Shell => {
                    "桌面壳 child webview（真页面）+ 页面级 CDP".to_string()
                }
                _ => "无头 Edge/Chrome + 页面级 CDP".to_string(),
            };
            return Ok(format!(
                "内置浏览器（{host}）。方法: {}。\n定位优先级: ref → selector → text/label 语义 → x/y 坐标；快照/定位/求值均在隔离世界执行，页面脚本无法篡改。截图默认把图片放进对话（silent=true 只给模型看、不展示）；agent 侧读取页面请用 snapshot。",
                ALL_METHODS.join(" / ")
            ));
        }
        BrowserCommand::Close {
            tab_id,
            tab_ids,
            others,
        } => {
            let session = current_session()
                .await
                .map_err(|e| BrowserError::new(ErrorCode::BackendUnavailable, e))?;
            session.touch();
            if let Some(ids) = tab_ids
                && !ids.is_empty()
            {
                let mut seen = std::collections::HashSet::new();
                let mut closed = Vec::new();
                let mut missing = Vec::new();
                for id in ids {
                    let id = id.trim();
                    if id.is_empty() || !seen.insert(id.to_string()) {
                        continue;
                    }
                    if close_tab(&session, id).await {
                        closed.push(id.to_string());
                    } else {
                        missing.push(id.to_string());
                    }
                }
                if closed.is_empty() {
                    return Err(BrowserError::new(
                        ErrorCode::CapabilityUnsupported,
                        format!("指定标签页均不存在: {}", missing.join(" / ")),
                    ));
                }
                let mut msg = format!(
                    "已批量关闭 {} 个标签页：{}",
                    closed.len(),
                    closed.join("、")
                );
                if !missing.is_empty() {
                    msg.push_str(&format!("（未找到：{}）", missing.join("、")));
                }
                return Ok(msg);
            }
            if *others == Some(true) {
                // 用户说「关闭其他标签页」时，未显式传 tab_id 必须优先保留用户当前正在看的 [可见] 页，
                // 其次才回退到 agent 绑定页或首个标签页（避免反客为主把用户正在看的页关掉）。
                let keep = tab_id
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| session.visible())
                    .or_else(|| session.agent_tab_now())
                    .or_else(|| {
                        session
                            .tabs
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .first()
                            .map(|t| t.id.clone())
                    });
                let Some(keep_id) = keep else {
                    return Ok("当前没有打开的标签页。".into());
                };
                let (keep_exists, victims): (bool, Vec<String>) = {
                    let g = session.tabs.lock().unwrap_or_else(|e| e.into_inner());
                    let exists = g.iter().any(|t| t.id == keep_id);
                    let vs = g
                        .iter()
                        .filter(|t| t.id != keep_id)
                        .map(|t| t.id.clone())
                        .collect();
                    (exists, vs)
                };
                if !keep_exists {
                    return Err(BrowserError::new(
                        ErrorCode::CapabilityUnsupported,
                        format!("要保留的标签页不存在: {keep_id}，未关闭任何标签页"),
                    ));
                }
                if victims.is_empty() {
                    return Ok(format!("当前只有标签页 {keep_id}，没有其他标签页可关闭。"));
                }
                for id in &victims {
                    close_tab(&session, id).await;
                }
                return Ok(format!(
                    "已保留标签页 {keep_id}，关闭其余 {} 个标签页。",
                    victims.len()
                ));
            }
            let target = tab_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| session.agent_tab_now())
                .or_else(|| session.visible());
            let Some(target) = target else {
                return Err(BrowserError::new(
                    ErrorCode::CapabilityUnsupported,
                    "当前没有可关闭的标签页",
                ));
            };
            if close_tab(&session, &target).await {
                return Ok(format!("已关闭标签页 {target}"));
            }
            return Err(BrowserError::new(
                ErrorCode::CapabilityUnsupported,
                format!("标签页不存在: {target}"),
            ));
        }
        BrowserCommand::CloseBrowser => {
            let mode = current_session().await.ok().map(|s| s.mode);
            let alive = mode.is_some();
            close_internal("tool").await;
            if alive {
                let how = if mode == Some(HostMode::Shell) {
                    "壳内页面已全部关闭"
                } else {
                    "进程已退出"
                };
                return Ok(format!("浏览器已关闭（{how}；下次命令会自动重新拉起）。"));
            }
            return Ok("浏览器本来就没在运行。".into());
        }
        _ => {}
    }

    // tab 级命令：解析目标页（缺省 = agent 专用页）
    let session = ensure_session().await.map_err(|e| {
        BrowserError::new(ErrorCode::BackendUnavailable, friendly_backend_error(&e))
    })?;
    session.touch();
    let tab = match cmd.tab_id() {
        Some(id) => get_tab(&session, id)
            .map_err(|e| BrowserError::new(ErrorCode::CapabilityUnsupported, e))?,
        // navigate 且没指定页：跨站点开新标签（同站点/空白页复用）；
        // 只读检查类命令（get_state/snapshot/page_text/get_errors/screenshot/element_info/evaluate）
        // 没指定页时优先复用当前会话已绑页、用户可见页或已有标签页，绝不凭空多建一个空白页；
        // 其余交互命令走 agent_tab。
        None => match &cmd {
            BrowserCommand::Navigate { url, .. } => {
                check_url(url)?; // 先验地址，别为非法 URL 白开一页
                agent_tab_for_navigate(&session, url)
                    .await
                    .map_err(|e| {
                        BrowserError::new(ErrorCode::BackendUnavailable, friendly_backend_error(&e))
                    })?
                    .0
            }
            BrowserCommand::GetState { .. }
            | BrowserCommand::Snapshot { .. }
            | BrowserCommand::PageText { .. }
            | BrowserCommand::GetErrors { .. }
            | BrowserCommand::Screenshot { .. }
            | BrowserCommand::ElementInfo { .. }
            | BrowserCommand::Evaluate { .. } => {
                let existing = {
                    let tabs = session
                        .tabs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let bound = crate::tools::task_session_id()
                        .and_then(|sid| session.agent_tab_for_session(&sid))
                        .and_then(|id| tabs.iter().find(|t| t.id == id).cloned());
                    bound
                        .or_else(|| {
                            session
                                .visible()
                                .and_then(|id| tabs.iter().find(|t| t.id == id).cloned())
                        })
                        .or_else(|| {
                            session
                                .agent_tab_now()
                                .and_then(|id| tabs.iter().find(|t| t.id == id).cloned())
                        })
                        .or_else(|| tabs.first().cloned())
                };
                match existing {
                    Some(t) => t,
                    None => agent_tab(&session).await.map_err(|e| {
                        BrowserError::new(ErrorCode::BackendUnavailable, friendly_backend_error(&e))
                    })?,
                }
            }
            _ => agent_tab(&session).await.map_err(|e| {
                BrowserError::new(ErrorCode::BackendUnavailable, friendly_backend_error(&e))
            })?,
        },
    };
    tab.touch();
    ensure_live(&tab).await.map_err(|e| {
        BrowserError::new(
            ErrorCode::BackendUnavailable,
            format!("恢复挂起标签页失败: {e}"),
        )
    })?;
    // 当 agent 显式传 tab_id 做导航/页面交互时，同步把该页记为 agent 当前工作页并在面板已开时
    // 切到前台，避免躲在后台隐藏标签页操作导致用户看不到进度或视频/动画被 WebView2 节流卡死。
    if matches!(
        cmd,
        BrowserCommand::Navigate { .. }
            | BrowserCommand::Click { .. }
            | BrowserCommand::Fill { .. }
            | BrowserCommand::Type { .. }
            | BrowserCommand::Press { .. }
            | BrowserCommand::Select { .. }
            | BrowserCommand::Check { .. }
            | BrowserCommand::Drag { .. }
            | BrowserCommand::Batch { .. }
            | BrowserCommand::UploadFile { .. }
    ) && session.agent_tab_now().as_deref() != Some(tab.id.as_str())
    {
        agent_activate(&session, &tab.id).await;
    }

    match cmd {
        // preview_file 在入口（command）已折算成 Navigate；这里兜底防御
        BrowserCommand::PreviewFile { .. } => Err(BrowserError::new(
            ErrorCode::ExecutionError,
            "preview_file 内部折叠失败，请直接重试",
        )),
        BrowserCommand::Navigate {
            url,
            screenshot,
            wait_ms,
            silent,
            full_page,
            annotate,
            ..
        } => {
            check_url(&url)?;
            log("browser.navigate", json!({ "url": url, "tab": tab.id }));
            let err_before = tab.errors_snapshot().await.len();
            let note = match navigate_tab(&tab, &url).await {
                Ok(note) => note.unwrap_or(""),
                Err(e) => {
                    if e.contains("连接已断开") {
                        close_internal("dead").await;
                        // 标签已死：落点无从查起，直接给 friendly 文案
                        return Err(BrowserError::new(
                            ErrorCode::BackendUnavailable,
                            friendly_backend_error(&e),
                        ));
                    }
                    // 失败也先查落点：CDP 超时时 Chromium 往往还在连接，
                    // 错误页几秒后才落地——等它，拿到「别再重试 + 代理诊断」
                    let msg = chrome_error_note_wait(&tab, 12_000)
                        .await
                        .unwrap_or_else(|| friendly_backend_error(&e));
                    return Err(BrowserError::new(ErrorCode::BackendUnavailable, msg));
                }
            };
            // 落点检查（成功路径也要查——错误页同样会触发 load 事件）：
            // 页面停在 chrome-error = 站点连不上，给模型「别再重试」的人话 + 代理诊断，
            // 免得它在网络不通时反复烧 20-40 秒重试（2026-09-27 真机实测）。
            if let Some(msg) = chrome_error_note(&tab).await {
                return Err(BrowserError::new(ErrorCode::BackendUnavailable, msg));
            }
            if let Some(ms) = wait_ms
                && ms > 0
            {
                tokio::time::sleep(Duration::from_millis(ms.min(15_000))).await;
            }
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let err_note = format_new_errors_since(&tab, err_before).await;
            let shot_tail = if screenshot == Some(true) {
                let s =
                    capture_tab_screenshot(&tab, None, full_page, None, annotate, silent).await?;
                format!("\n{s}")
            } else {
                String::new()
            };
            Ok(format!("{note}{snap}{err_note}{shot_tail}"))
        }
        BrowserCommand::Back { .. } | BrowserCommand::Forward { .. } => {
            let back = matches!(cmd, BrowserCommand::Back { .. });
            history_go(&tab, if back { -1 } else { 1 }).await?;
            tab.cdp.invalidate_worlds();
            let st = page_state(&tab).await?;
            Ok(format!(
                "已{}。\n{}",
                if back { "后退" } else { "前进" },
                st.render()
            ))
        }
        BrowserCommand::Reload {
            screenshot,
            wait_ms,
            silent,
            full_page,
            annotate,
            ..
        } => {
            let err_before = tab.errors_snapshot().await.len();
            tab.cdp
                .call("Page.reload", json!({}))
                .await
                .map_err(exec_err)?;
            tokio::time::sleep(Duration::from_millis(
                wait_ms.unwrap_or(400).clamp(200, 15_000),
            ))
            .await;
            tab.cdp.invalidate_worlds();
            settle_dom_quiet(&tab).await;
            let st = page_state(&tab).await?;
            let err_note = format_new_errors_since(&tab, err_before).await;
            let shot_tail = if screenshot == Some(true) {
                let s =
                    capture_tab_screenshot(&tab, None, full_page, None, annotate, silent).await?;
                format!("\n{s}")
            } else {
                String::new()
            };
            Ok(format!("已刷新。\n{}{err_note}{shot_tail}", st.render()))
        }
        BrowserCommand::Snapshot {
            max_elements,
            include_hidden,
            ..
        } => take_snapshot(&tab, max_chars, max_elements, include_hidden == Some(true))
            .await
            .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e)),
        BrowserCommand::Click {
            reference,
            x,
            y,
            text,
            button,
            double_click,
            modifiers,
            ..
        } => {
            let target = match (reference.as_deref(), text.as_deref(), x, y) {
                (None, None, Some(x), Some(y)) => LocatedTarget {
                    x: x as i64,
                    y: y as i64,
                    desc: format!("坐标 ({x},{y})"),
                    occluded_by: None,
                },
                (r, t, _, _) => locate(&tab, r.unwrap_or(""), t.unwrap_or(""), "").await?,
            };
            let err_before = tab.errors_snapshot().await.len();
            let button = button.unwrap_or_default();
            let mask = modifier_mask(&modifiers);
            if double_click == Some(true) {
                dispatch_click(&tab, target.x, target.y, button, mask)
                    .await
                    .map_err(exec_err)?;
                dispatch_click(&tab, target.x, target.y, button, mask)
                    .await
                    .map_err(exec_err)?;
                settle_dom_quiet(&tab).await;
            } else {
                click_and_settle(&tab, target.x, target.y, button, mask)
                    .await
                    .map_err(exec_err)?;
            }
            log(
                "browser.click",
                json!({ "target": target.desc, "x": target.x, "y": target.y, "tab": tab.id }),
            );
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let warn = occlusion_note(target.occluded_by.as_deref());
            let err_note = format_new_errors_since(&tab, err_before).await;
            Ok(format!(
                "已点击 {}（{},{}）{warn}\n{snap}{err_note}",
                target.desc, target.x, target.y
            ))
        }
        BrowserCommand::Fill {
            reference, value, ..
        } => {
            let target = locate(&tab, &reference, "", "").await?;
            input_into(&tab, target.x, target.y, &value, false)
                .await
                .map_err(exec_err)?;
            settle_dom_quiet(&tab).await;
            log(
                "browser.fill",
                json!({ "target": target.desc, "chars": value.chars().count(), "tab": tab.id }),
            );
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let warn = occlusion_note(target.occluded_by.as_deref());
            Ok(format!(
                "已填入 {}：{} 字符{warn}\n{snap}",
                target.desc,
                value.chars().count()
            ))
        }
        BrowserCommand::Type {
            reference,
            text,
            label,
            submit,
            ..
        } => {
            let target = locate(
                &tab,
                reference.as_deref().unwrap_or(""),
                "",
                label.as_deref().unwrap_or(""),
            )
            .await?;
            input_into(&tab, target.x, target.y, &text, submit == Some(true))
                .await
                .map_err(exec_err)?;
            settle_dom_quiet(&tab).await;
            log(
                "browser.type",
                json!({ "target": target.desc, "chars": text.chars().count(), "tab": tab.id }),
            );
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let warn = occlusion_note(target.occluded_by.as_deref());
            Ok(format!(
                "已向 {} 输入 {} 字符{}{warn}\n{snap}",
                target.desc,
                text.chars().count(),
                if submit == Some(true) {
                    " 并回车"
                } else {
                    ""
                }
            ))
        }
        BrowserCommand::Press {
            key,
            reference,
            modifiers,
            ..
        } => {
            let mask = modifier_mask(&modifiers);
            if let Some(r) = reference.as_deref()
                && !r.is_empty()
                && let Ok(t) = locate(&tab, r, "", "").await
            {
                let _ = dispatch_click(&tab, t.x, t.y, MouseButton::Left, 0).await;
            }
            press_key(&tab, &key, mask).await.map_err(exec_err)?;
            tokio::time::sleep(Duration::from_millis(180)).await;
            settle_dom_quiet(&tab).await;
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            Ok(format!("已按键 {key}。\n{snap}"))
        }
        BrowserCommand::Scroll {
            reference,
            x,
            y,
            delta_x,
            delta_y,
            ..
        } => {
            let msg = exec_scroll(&tab, reference.as_deref(), x, y, delta_x, delta_y).await?;
            Ok(msg)
        }
        BrowserCommand::Hover {
            reference, x, y, ..
        } => {
            let target = match (reference.as_deref(), x, y) {
                (Some(r), _, _) if !r.is_empty() => locate(&tab, r, "", "").await?,
                (None, Some(x), Some(y)) => LocatedTarget {
                    x: x as i64,
                    y: y as i64,
                    desc: format!("坐标 ({x},{y})"),
                    occluded_by: None,
                },
                _ => {
                    return Err(BrowserError::new(
                        ErrorCode::CapabilityUnsupported,
                        "hover 需要 ref 或 x/y",
                    ));
                }
            };
            tab.cdp
                .call(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseMoved", "x": target.x as f64, "y": target.y as f64 }),
                )
                .await
                .map_err(exec_err)?;
            let warn = occlusion_note(target.occluded_by.as_deref());
            Ok(format!("已悬停 {}{warn}", target.desc))
        }
        BrowserCommand::Select {
            reference, values, ..
        } => {
            let expr = format!(
                "{SELECT_JS}({}, {})",
                serde_json::to_string(&reference).unwrap(),
                serde_json::to_string(&values).unwrap()
            );
            let res = tab
                .cdp
                .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                let why = res
                    .get("why")
                    .and_then(Value::as_str)
                    .unwrap_or("没有匹配选项");
                return Err(BrowserError::new(
                    ErrorCode::RefNotFound,
                    format!("select 失败: {why}"),
                ));
            }
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            Ok(format!("已选择 {}。\n{snap}", values.join(" / ")))
        }
        BrowserCommand::Check {
            reference, checked, ..
        } => {
            let expr = format!(
                "{CHECK_JS}({}, {})",
                serde_json::to_string(&reference).unwrap(),
                serde_json::to_string(&checked.unwrap_or(true)).unwrap()
            );
            let res = tab
                .cdp
                .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                let why = res
                    .get("why")
                    .and_then(Value::as_str)
                    .unwrap_or("ref 不存在");
                return Err(BrowserError::new(
                    ErrorCode::RefNotFound,
                    format!("check 失败: {why}"),
                ));
            }
            let snap = take_snapshot(&tab, max_chars, None, false)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            Ok(format!(
                "已{}。\n{snap}",
                if checked.unwrap_or(true) {
                    "勾选"
                } else {
                    "取消勾选"
                }
            ))
        }
        BrowserCommand::Drag {
            from_reference,
            to_reference,
            from,
            to,
            ..
        } => {
            let (fx, fy, _) = resolve_point(&tab, from_reference.as_deref(), from, "起点").await?;
            let (tx, ty, _) = resolve_point(&tab, to_reference.as_deref(), to, "终点").await?;
            tab.cdp
                .call(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mousePressed", "x": fx as f64, "y": fy as f64, "button": "left", "clickCount": 1 }),
                )
                .await
                .map_err(exec_err)?;
            // 中间插几步 move：只发首尾的拖拽很多站点不认
            let (fx, fy, tx, ty) = (fx as f64, fy as f64, tx as f64, ty as f64);
            for i in 1..=4 {
                let mx = fx + (tx - fx) * i as f64 / 5.0;
                let my = fy + (ty - fy) * i as f64 / 5.0;
                tab.cdp
                    .call(
                        "Input.dispatchMouseEvent",
                        json!({ "type": "mouseMoved", "x": mx, "y": my, "button": "left" }),
                    )
                    .await
                    .map_err(exec_err)?;
            }
            tab.cdp
                .call(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseReleased", "x": tx, "y": ty, "button": "left", "clickCount": 1 }),
                )
                .await
                .map_err(exec_err)?;
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(format!("已从 ({fx},{fy}) 拖到 ({tx},{ty})"))
        }
        BrowserCommand::Screenshot {
            reference,
            full_page,
            clip,
            annotate,
            silent,
            ..
        } => {
            capture_tab_screenshot(
                &tab,
                reference.as_deref(),
                full_page,
                clip,
                annotate,
                silent,
            )
            .await
        }
        BrowserCommand::SetViewport {
            preset,
            width,
            height,
            ..
        } => {
            let parsed_preset = match preset.as_deref() {
                Some(p) => Some(ViewportPreset::parse(p).ok_or_else(|| {
                    BrowserError::new(
                        ErrorCode::CapabilityUnsupported,
                        format!("未知视口预设「{p}」，可用: auto / desktop / tablet / mobile"),
                    )
                })?),
                None => None,
            };
            if parsed_preset.is_none() && width.is_none() && height.is_none() {
                return Err(BrowserError::new(
                    ErrorCode::CapabilityUnsupported,
                    "set_viewport 需要 preset（auto/desktop/tablet/mobile）或 width/height 之一",
                ));
            }
            let target_preset = parsed_preset.unwrap_or_else(|| session.viewport_preset());
            if let Some(p) = parsed_preset {
                session.set_viewport_preset(p);
            }
            let layout = if width.is_some() || height.is_some() {
                let w = width
                    .or_else(|| target_preset.target_width())
                    .unwrap_or(VIEWPORT_W);
                let h = height.unwrap_or(VIEWPORT_H);
                apply_custom_viewport(&session, &tab, w, h, target_preset)
                    .await
                    .map_err(exec_err)?
            } else {
                let is_shell = session.mode == HostMode::Shell;
                let (rx, ry, pw, ph) = session
                    .last_rect
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .unwrap_or((0, 0, VIEWPORT_W, VIEWPORT_H));
                let layout = compute_layout(rx, ry, pw, ph, target_preset);
                apply_tab_emulation(&tab, layout, is_shell, true)
                    .await
                    .map_err(exec_err)?;
                if is_shell {
                    sync_tab_shell_layout(&session, &tab, layout);
                }
                layout
            };
            let pct = (layout.zoom * 100.0).round() as i64;
            Ok(format!(
                "已切换视口：{}模式（{}），逻辑视口 {}×{}，面板显示 {}×{}（缩放 {}%）。",
                layout.preset.label_zh(),
                layout.preset.as_str(),
                layout.logical_w,
                layout.logical_h,
                layout.display_w,
                layout.display_h,
                pct
            ))
        }
        BrowserCommand::Batch { actions, .. } => {
            exec_batch(&session, &tab, &actions, max_chars).await
        }
        BrowserCommand::UploadFile {
            reference, files, ..
        } => exec_upload_file(&tab, &reference, &files, max_chars).await,
        BrowserCommand::GetErrors { clear, .. } => {
            let list = tab.errors_snapshot().await;
            if clear == Some(true) {
                tab.clear_errors().await;
            }
            if list.is_empty() {
                return Ok("当前标签页未捕获到控制台报错、未捕获异常或失败网络请求。".into());
            }
            let mut out = format!(
                "页面错误共 {} 条{}：\n",
                list.len(),
                if clear == Some(true) {
                    "（已清空缓存）"
                } else {
                    ""
                }
            );
            for (i, e) in list.iter().enumerate() {
                out.push_str(&format!("  {}. [{}] {}\n", i + 1, e.kind, e.summary));
            }
            Ok(crate::context::compress(&out, max_chars))
        }
        BrowserCommand::GetState { .. } => {
            let st = page_state(&tab).await?;
            let dialog = tab.dialog.lock().await.clone();
            let mut out = st.render();
            if let Some(d) = dialog {
                out.push_str(&format!("\n弹窗: [{}] {}", d.kind, d.message));
            }
            Ok(out)
        }
        BrowserCommand::ElementInfo { x, y, .. } => {
            let expr = format!("{ELEMENT_INFO_JS}({}, {})", x, y);
            let val = tab
                .cdp
                .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let items = val.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                return Ok(format!("({x},{y}) 处没有可交互元素"));
            }
            let mut out = format!("({x},{y}) 命中元素（从顶到底）：\n");
            for it in &items {
                let rect = it.get("rect").and_then(Value::as_array);
                let rect_s = match rect {
                    Some(r) if r.len() == 4 => format!(
                        "[{},{},{},{}]",
                        r[0].as_i64().unwrap_or(0),
                        r[1].as_i64().unwrap_or(0),
                        r[2].as_i64().unwrap_or(0),
                        r[3].as_i64().unwrap_or(0)
                    ),
                    _ => "?".into(),
                };
                let ref_s = it
                    .get("ref")
                    .and_then(Value::as_str)
                    .map(|r| format!(" {r}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "  [{} {}{}] \"{}\" rect={}\n",
                    it.get("role").and_then(Value::as_str).unwrap_or("?"),
                    it.get("tag").and_then(Value::as_str).unwrap_or("?"),
                    ref_s,
                    it.get("name").and_then(Value::as_str).unwrap_or(""),
                    rect_s,
                ));
            }
            Ok(out)
        }
        BrowserCommand::Evaluate { expression, .. } => {
            let val = tab
                .cdp
                .evaluate_in_isolated_world(ISOLATED_WORLD, &expression)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let s = serde_json::to_string(&val).unwrap_or_else(|_| val.to_string());
            Ok(format!("求值结果: {}", truncate_str(&s, 2000)))
        }
        BrowserCommand::PageText { .. } => {
            // 整页正文：innerText（可见文本，不含 script/style）。与 evaluate 的区别只在
            // 上限——走 max_chars 而不是钉死 2000（抓整篇文章/长页面用）。
            let val = tab
                .cdp
                .evaluate_in_isolated_world(
                    ISOLATED_WORLD,
                    "document.body ? document.body.innerText : ''",
                )
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            let text = val.as_str().unwrap_or("");
            if text.trim().is_empty() {
                return Err(BrowserError::new(
                    ErrorCode::ExecutionError,
                    "页面正文为空（可能还在加载或要求登录）",
                ));
            }
            Ok(truncate_str(text, max_chars))
        }
        BrowserCommand::WaitFor { .. } => wait_for(&tab, &cmd).await,
        BrowserCommand::GetDialog { .. } => {
            let dialog = tab.dialog.lock().await.clone();
            match dialog {
                Some(d) => Ok(format!(
                    "当前弹窗: [{}] {}{}",
                    d.kind,
                    d.message,
                    if d.default_prompt.is_empty() {
                        String::new()
                    } else {
                        format!("（默认值: {}）", d.default_prompt)
                    }
                )),
                None => Ok("当前没有弹窗".into()),
            }
        }
        BrowserCommand::HandleDialog {
            accept,
            prompt_text,
            ..
        } => {
            if tab.dialog.lock().await.is_none() {
                return Err(BrowserError::new(
                    ErrorCode::CapabilityUnsupported,
                    "当前没有弹窗可处理",
                ));
            }
            let mut params = json!({ "accept": accept });
            if let Some(t) = prompt_text {
                params["promptText"] = json!(t);
            }
            tab.cdp
                .call("Page.handleJavaScriptDialog", params)
                .await
                .map_err(exec_err)?;
            *tab.dialog.lock().await = None;
            Ok(format!("已{}弹窗", if accept { "接受" } else { "取消" }))
        }
        // 会话级命令已在函数开头分发，不会到这里
        BrowserCommand::NewTab { .. }
        | BrowserCommand::Close { .. }
        | BrowserCommand::CloseBrowser
        | BrowserCommand::List
        | BrowserCommand::ActivateTab { .. }
        | BrowserCommand::Capabilities => Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            "该命令应在会话级处理",
        )),
    }
}

/// 拖拽点解析：ref → 坐标。
pub(crate) async fn resolve_point(
    tab: &WebTab,
    reference: Option<&str>,
    point: Option<Point>,
    what: &str,
) -> Result<(i64, i64, String), BrowserError> {
    if let Some(p) = point {
        return Ok((p.x as i64, p.y as i64, format!("{what} 坐标")));
    }
    if let Some(r) = reference {
        return locate(tab, r, "", "")
            .await
            .map(|t| (t.x, t.y, format!("{what} {}", t.desc)));
    }
    Err(BrowserError::new(
        ErrorCode::CapabilityUnsupported,
        format!("drag 的{what}需要 ref 或 x/y"),
    ))
}

fn occlusion_note(occluded_by: Option<&str>) -> String {
    match occluded_by {
        Some(occ) if !occ.is_empty() => format!(
            "\n⚠️ 遮挡提示：目标中心点当前被 {occ} 覆盖；若动作未生效，请先关闭或滚动避开该遮挡层"
        ),
        _ => String::new(),
    }
}

/// 智能滚动：
/// - `ref` + `delta_x/delta_y`：沿祖先链找最近的可滚动容器并执行 `scrollBy`；
/// - 仅 `ref`：滚到视口中央（跨 Shadow DOM / 同源 iframe）；
/// - 仅 `delta_x/delta_y`：按当前视口动态中心发滚轮事件（修复窄侧栏/手机模式 640,450 落在屏外的问题）。
async fn exec_scroll(
    tab: &WebTab,
    reference: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    delta_x: Option<f64>,
    delta_y: Option<f64>,
) -> Result<String, BrowserError> {
    let dx = delta_x.unwrap_or(0.0);
    let dy = delta_y.unwrap_or(0.0);
    if let Some(r) = reference
        && !r.is_empty()
    {
        let ref_lit = serde_json::to_string(r).unwrap_or_else(|_| "\"\"".into());
        if dx != 0.0 || dy != 0.0 {
            let expr = format!(
                "(() => {{ {FIND_REF_HELPER_JS} const el = __findRef({ref_lit}); if (!el) return {{ ok: false }}; let c = el; while (c && c !== document.documentElement) {{ const cs = getComputedStyle(c); const canY = c.scrollHeight > c.clientHeight + 4 && /(auto|scroll|overlay)/.test(cs.overflowY); const canX = c.scrollWidth > c.clientWidth + 4 && /(auto|scroll|overlay)/.test(cs.overflowX); if (canY || canX) break; c = c.parentElement || (c.getRootNode && c.getRootNode().host) || null; }} if (!c || c === document.documentElement) {{ window.scrollBy({dx}, {dy}); return {{ ok: true, kind: 'window', x: Math.round(scrollX), y: Math.round(scrollY), maxY: Math.max(0, document.documentElement.scrollHeight - innerHeight) }}; }} c.scrollBy({dx}, {dy}); return {{ ok: true, kind: c.tagName.toLowerCase(), x: Math.round(c.scrollLeft), y: Math.round(c.scrollTop), maxY: Math.max(0, c.scrollHeight - c.clientHeight) }}; }})()"
            );
            let val = tab
                .cdp
                .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                .await
                .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
            if val.get("ok").and_then(Value::as_bool) != Some(true) {
                return Err(BrowserError::new(
                    ErrorCode::RefNotFound,
                    format!("ref {r} 不存在，无法滚动该容器"),
                ));
            }
            let kind = val.get("kind").and_then(Value::as_str).unwrap_or("容器");
            let sx = val.get("x").and_then(Value::as_i64).unwrap_or(0);
            let sy = val.get("y").and_then(Value::as_i64).unwrap_or(0);
            let max_y = val.get("maxY").and_then(Value::as_i64).unwrap_or(0);
            return Ok(format!(
                "已滚动容器 {kind}（位置 {sx},{sy} / 最大纵向 {max_y}）"
            ));
        }
        let expr = format!(
            "(() => {{ {FIND_REF_HELPER_JS} const el = __findRef({ref_lit}); if (!el) return false; el.scrollIntoView({{block:'center', inline:'center'}}); return true; }})()"
        );
        let ok = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !ok {
            return Err(BrowserError::new(
                ErrorCode::RefNotFound,
                format!("ref {r} 不存在，无法滚动到它"),
            ));
        }
    } else {
        if dx == 0.0 && dy == 0.0 {
            return Err(BrowserError::new(
                ErrorCode::CapabilityUnsupported,
                "scroll 需要 ref（滚到元素/滚动内部容器）或 delta_x/delta_y（滚轮增量）",
            ));
        }
        let (ax, ay) = match (x, y) {
            (Some(x), Some(y)) => (x, y),
            _ => {
                let (vw, vh) = tab
                    .viewport
                    .lock()
                    .await
                    .unwrap_or((VIEWPORT_W, VIEWPORT_H));
                (
                    x.unwrap_or((vw as f64 / 2.0).max(10.0)),
                    y.unwrap_or((vh as f64 / 2.0).max(10.0)),
                )
            }
        };
        tab.cdp
            .call(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseWheel", "x": ax, "y": ay, "deltaX": dx, "deltaY": dy }),
            )
            .await
            .map_err(exec_err)?;
    }
    tokio::time::sleep(Duration::from_millis(140)).await;
    let pos = tab
        .cdp
        .evaluate_in_isolated_world(
            ISOLATED_WORLD,
            "[Math.round(scrollX), Math.round(scrollY), Math.max(0, (document.documentElement ? document.documentElement.scrollHeight : 0) - innerHeight)]",
        )
        .await
        .ok()
        .and_then(|v| v.as_array().cloned())
        .map(|a| {
            format!(
                "（滚动位置 {},{} / 最大纵向 {}）",
                a.first().and_then(Value::as_i64).unwrap_or(0),
                a.get(1).and_then(Value::as_i64).unwrap_or(0),
                a.get(2).and_then(Value::as_i64).unwrap_or(0),
            )
        })
        .unwrap_or_default();
    Ok(format!("已滚动{pos}"))
}

/// 校验待上传文件并解析为工作区内标准路径（防路径逃逸，剥离 Windows verbatim 前缀）。
pub(crate) fn resolve_upload_files(
    ws: &std::path::Path,
    files: &[String],
) -> Result<Vec<String>, String> {
    if files.is_empty() {
        return Err("files 不能为空：请提供至少一个文件路径".into());
    }
    let ws_canon = ws
        .canonicalize()
        .map_err(|_| "工作区目录不可访问".to_string())?;
    let mut out = Vec::with_capacity(files.len());
    for raw in files {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("files 包含空路径".into());
        }
        let candidate = {
            let p = std::path::Path::new(trimmed);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                ws.join(p)
            }
        };
        let canon = candidate
            .canonicalize()
            .map_err(|_| format!("文件不存在：{trimmed}"))?;
        if !canon.is_file() {
            return Err(format!("「{trimmed}」不是普通文件"));
        }
        if !canon.starts_with(&ws_canon) {
            return Err(format!(
                "拒绝上传工作区外的文件：{trimmed}（仅允许上传当前工作区内的文件）"
            ));
        }
        let plain = canon.to_string_lossy();
        let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain).to_string();
        out.push(plain);
    }
    Ok(out)
}

async fn exec_upload_file(
    tab: &WebTab,
    reference: &str,
    files: &[String],
    max_chars: usize,
) -> Result<String, BrowserError> {
    let ws = crate::tools::workspace_root().to_path_buf();
    let resolved = resolve_upload_files(&ws, files)
        .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
    let ref_lit = serde_json::to_string(reference.trim()).unwrap_or_else(|_| "\"\"".into());
    let expr = format!(
        "(() => {{ {FIND_REF_HELPER_JS} let el = __findRef({ref_lit}); if (!el) return null; if (el.tagName === 'LABEL' && el.control) el = el.control; if (!(el.tagName === 'INPUT' && el.type === 'file')) {{ const inner = el.querySelector && el.querySelector('input[type=\"file\"]'); if (inner) el = inner; }} if (!(el && el.tagName === 'INPUT' && el.type === 'file')) return null; return el; }})()"
    );
    let object_id = tab
        .cdp
        .evaluate_object_id_in_isolated_world(ISOLATED_WORLD, &expr)
        .await
        .map_err(|_| {
            BrowserError::new(
                ErrorCode::RefNotFound,
                format!("ref {reference} 不存在或不是 <input type=\"file\"> 文件上传控件"),
            )
        })?;
    let _ = tab.cdp.call("DOM.enable", json!({})).await;
    tab.cdp
        .call(
            "DOM.setFileInputFiles",
            json!({ "objectId": object_id, "files": resolved }),
        )
        .await
        .map_err(exec_err)?;
    settle_dom_quiet(tab).await;
    let snap = take_snapshot(tab, max_chars, None, false)
        .await
        .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
    Ok(format!(
        "已上传 {} 个文件到 {reference}：{}\n{snap}",
        files.len(),
        files.join("、")
    ))
}

const MAX_BATCH_ACTIONS: usize = 12;

/// 批量连续执行多个原子动作，中间省略全量快照，末尾统一拍一次快照。
async fn exec_batch(
    session: &Arc<BrowserSession>,
    tab: &Arc<WebTab>,
    actions: &[Value],
    max_chars: usize,
) -> Result<String, BrowserError> {
    if actions.is_empty() {
        return Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            "batch 的 actions 不能为空",
        ));
    }
    if actions.len() > MAX_BATCH_ACTIONS {
        return Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            format!(
                "batch 最多一次执行 {MAX_BATCH_ACTIONS} 个子动作（当前 {} 个）",
                actions.len()
            ),
        ));
    }
    let err_before = tab.errors_snapshot().await.len();
    let mut step_logs: Vec<String> = Vec::with_capacity(actions.len());
    let mut last_shot: Option<String> = None;
    for (idx, raw) in actions.iter().enumerate() {
        let step_no = idx + 1;
        let sub_str = raw.to_string();
        let sub_cmd = commands::parse(&sub_str).map_err(|e| {
            BrowserError::new(
                e.code,
                format!("batch 第 {step_no} 步解析失败: {}", e.message),
            )
        })?;
        let step_res: Result<String, BrowserError> = match sub_cmd {
            BrowserCommand::Click {
                reference,
                x,
                y,
                text,
                button,
                double_click,
                modifiers,
                ..
            } => {
                let target = match (reference.as_deref(), text.as_deref(), x, y) {
                    (None, None, Some(x), Some(y)) => LocatedTarget {
                        x: x as i64,
                        y: y as i64,
                        desc: format!("坐标 ({x},{y})"),
                        occluded_by: None,
                    },
                    (r, t, _, _) => locate(tab, r.unwrap_or(""), t.unwrap_or(""), "").await?,
                };
                let button = button.unwrap_or_default();
                let mask = modifier_mask(&modifiers);
                if double_click == Some(true) {
                    dispatch_click(tab, target.x, target.y, button, mask)
                        .await
                        .map_err(exec_err)?;
                    dispatch_click(tab, target.x, target.y, button, mask)
                        .await
                        .map_err(exec_err)?;
                } else {
                    click_and_settle(tab, target.x, target.y, button, mask)
                        .await
                        .map_err(exec_err)?;
                }
                let warn = occlusion_note(target.occluded_by.as_deref());
                Ok(format!("click {} ✓{warn}", target.desc))
            }
            BrowserCommand::Fill {
                reference, value, ..
            } => {
                let target = locate(tab, &reference, "", "").await?;
                input_into(tab, target.x, target.y, &value, false)
                    .await
                    .map_err(exec_err)?;
                Ok(format!(
                    "fill {} ({} 字) ✓",
                    target.desc,
                    value.chars().count()
                ))
            }
            BrowserCommand::Type {
                reference,
                text,
                label,
                submit,
                ..
            } => {
                let target = locate(
                    tab,
                    reference.as_deref().unwrap_or(""),
                    "",
                    label.as_deref().unwrap_or(""),
                )
                .await?;
                input_into(tab, target.x, target.y, &text, submit == Some(true))
                    .await
                    .map_err(exec_err)?;
                Ok(format!(
                    "type {} ({} 字) ✓",
                    target.desc,
                    text.chars().count()
                ))
            }
            BrowserCommand::Press {
                key,
                reference,
                modifiers,
                ..
            } => {
                if let Some(r) = reference.as_deref()
                    && !r.is_empty()
                    && let Ok(t) = locate(tab, r, "", "").await
                {
                    let _ = dispatch_click(tab, t.x, t.y, MouseButton::Left, 0).await;
                }
                press_key(tab, &key, modifier_mask(&modifiers))
                    .await
                    .map_err(exec_err)?;
                tokio::time::sleep(Duration::from_millis(120)).await;
                Ok(format!("press {key} ✓"))
            }
            BrowserCommand::Scroll {
                reference,
                x,
                y,
                delta_x,
                delta_y,
                ..
            } => exec_scroll(tab, reference.as_deref(), x, y, delta_x, delta_y).await,
            BrowserCommand::Hover {
                reference, x, y, ..
            } => {
                let target = match (reference.as_deref(), x, y) {
                    (Some(r), _, _) if !r.is_empty() => locate(tab, r, "", "").await?,
                    (None, Some(x), Some(y)) => LocatedTarget {
                        x: x as i64,
                        y: y as i64,
                        desc: format!("坐标 ({x},{y})"),
                        occluded_by: None,
                    },
                    _ => {
                        return Err(BrowserError::new(
                            ErrorCode::CapabilityUnsupported,
                            "hover 需要 ref 或 x/y",
                        ));
                    }
                };
                tab.cdp
                    .call(
                        "Input.dispatchMouseEvent",
                        json!({ "type": "mouseMoved", "x": target.x as f64, "y": target.y as f64 }),
                    )
                    .await
                    .map_err(exec_err)?;
                Ok(format!("hover {} ✓", target.desc))
            }
            BrowserCommand::Select {
                reference, values, ..
            } => {
                let expr = format!(
                    "{SELECT_JS}({}, {})",
                    serde_json::to_string(&reference).unwrap(),
                    serde_json::to_string(&values).unwrap()
                );
                let res = tab
                    .cdp
                    .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                    .await
                    .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
                if res.get("ok").and_then(Value::as_bool) != Some(true) {
                    return Err(BrowserError::new(
                        ErrorCode::RefNotFound,
                        format!(
                            "select 失败: {}",
                            res.get("why")
                                .and_then(Value::as_str)
                                .unwrap_or("无匹配选项")
                        ),
                    ));
                }
                Ok(format!("select {reference} ✓"))
            }
            BrowserCommand::Check {
                reference, checked, ..
            } => {
                let expr = format!(
                    "{CHECK_JS}({}, {})",
                    serde_json::to_string(&reference).unwrap(),
                    serde_json::to_string(&checked.unwrap_or(true)).unwrap()
                );
                let res = tab
                    .cdp
                    .evaluate_in_isolated_world(ISOLATED_WORLD, &expr)
                    .await
                    .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
                if res.get("ok").and_then(Value::as_bool) != Some(true) {
                    return Err(BrowserError::new(
                        ErrorCode::RefNotFound,
                        format!(
                            "check 失败: {}",
                            res.get("why")
                                .and_then(Value::as_str)
                                .unwrap_or("ref 不存在")
                        ),
                    ));
                }
                Ok(format!("check {reference} ✓"))
            }
            BrowserCommand::WaitFor { .. } => wait_for(tab, &sub_cmd).await,
            BrowserCommand::SetViewport {
                preset,
                width,
                height,
                ..
            } => {
                let p = match preset.as_deref() {
                    Some(s) => ViewportPreset::parse(s).ok_or_else(|| {
                        BrowserError::new(
                            ErrorCode::CapabilityUnsupported,
                            format!("未知视口预设「{s}」"),
                        )
                    })?,
                    None => session.viewport_preset(),
                };
                session.set_viewport_preset(p);
                let is_shell = session.mode == HostMode::Shell;
                if width.is_some() || height.is_some() {
                    let w = width.or_else(|| p.target_width()).unwrap_or(VIEWPORT_W);
                    let h = height.unwrap_or(VIEWPORT_H);
                    apply_custom_viewport(session, tab, w, h, p)
                        .await
                        .map_err(exec_err)?;
                } else {
                    let (rx, ry, pw, ph) = session
                        .last_rect
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .unwrap_or((0, 0, VIEWPORT_W, VIEWPORT_H));
                    let layout = compute_layout(rx, ry, pw, ph, p);
                    apply_tab_emulation(tab, layout, is_shell, true)
                        .await
                        .map_err(exec_err)?;
                    if is_shell {
                        sync_tab_shell_layout(session, tab, layout);
                    }
                }
                Ok(format!("set_viewport {} ✓", p.as_str()))
            }
            BrowserCommand::Screenshot {
                reference,
                full_page,
                clip,
                annotate,
                silent,
                ..
            } => {
                settle_dom_quiet(tab).await;
                let s = capture_tab_screenshot(
                    tab,
                    reference.as_deref(),
                    full_page,
                    clip,
                    annotate,
                    silent,
                )
                .await?;
                last_shot = Some(s);
                Ok("screenshot ✓".to_string())
            }
            _ => Err(BrowserError::new(
                ErrorCode::CapabilityUnsupported,
                "batch 仅支持页面交互动作（click/fill/type/press/scroll/hover/select/check/wait_for/set_viewport/screenshot）",
            )),
        };

        match step_res {
            Ok(msg) => step_logs.push(format!("  {step_no}. {msg}")),
            Err(err) => {
                let snap = take_snapshot(tab, max_chars / 2, None, false)
                    .await
                    .unwrap_or_default();
                let done = if step_logs.is_empty() {
                    String::new()
                } else {
                    format!("此前已完成：\n{}\n", step_logs.join("\n"))
                };
                return Err(BrowserError::new(
                    err.code,
                    format!(
                        "batch 在第 {step_no}/{} 步中断：{}。\n{done}{snap}",
                        actions.len(),
                        err.message
                    ),
                ));
            }
        }
    }
    settle_dom_quiet(tab).await;
    let snap = take_snapshot(tab, max_chars, None, false)
        .await
        .map_err(|e| BrowserError::new(ErrorCode::ExecutionError, e))?;
    let err_note = format_new_errors_since(tab, err_before).await;
    let shot_tail = last_shot.map(|s| format!("\n{s}")).unwrap_or_default();
    Ok(format!(
        "batch 已顺序完成 {} 步：\n{}\n{snap}{err_note}{shot_tail}",
        step_logs.len(),
        step_logs.join("\n")
    ))
}

/// 捕获当前页截图（支持 ref 裁剪、clip、full_page、Set-of-Marks 编号标注与 silent 内联），
/// 供独立 `screenshot`、一步带图（`navigate`/`preview_file`/`reload`/`new_tab`）与 `batch` 复用。
async fn capture_tab_screenshot(
    tab: &WebTab,
    reference: Option<&str>,
    full_page: Option<bool>,
    clip: Option<commands::Clip>,
    annotate: Option<bool>,
    silent: Option<bool>,
) -> Result<String, BrowserError> {
    let mut params = json!({ "format": "jpeg", "quality": 80 });
    if full_page == Some(true) {
        params["captureBeyondViewport"] = json!(true);
    }
    let mut element_clip = None;
    if clip.is_none()
        && let Some(r) = reference
        && !r.is_empty()
    {
        let ref_lit = serde_json::to_string(r).unwrap_or_else(|_| "\"\"".into());
        let rect = tab
            .cdp
            .evaluate_in_isolated_world(
                ISOLATED_WORLD,
                &format!(
                    "(() => {{ {FIND_REF_HELPER_JS} const el = __findRef({ref_lit}); if (!el) return null; const r = el.getBoundingClientRect(); const [ox, oy] = __frameOffset(el); return [Math.round(r.x + ox), Math.round(r.y + oy), Math.round(r.width), Math.round(r.height)]; }})()"
                ),
            )
            .await
            .ok();
        match rect.as_ref().and_then(Value::as_array) {
            Some(a) if a.len() == 4 => {
                element_clip = Some((
                    a[0].as_f64().unwrap_or(0.0),
                    a[1].as_f64().unwrap_or(0.0),
                    a[2].as_f64().unwrap_or(0.0),
                    a[3].as_f64().unwrap_or(0.0),
                ));
            }
            _ => {
                return Err(BrowserError::new(
                    ErrorCode::RefNotFound,
                    format!("ref {r} 不存在，无法裁元素截图"),
                ));
            }
        }
    }
    if let Some(c) = clip {
        params["clip"] =
            json!({ "x": c.x, "y": c.y, "width": c.width, "height": c.height, "scale": 1 });
    } else if let Some((x, y, w, h)) = element_clip {
        params["clip"] =
            json!({ "x": x, "y": y, "width": w.max(1.0), "height": h.max(1.0), "scale": 1 });
    }

    let annotate_on = annotate == Some(true);
    let mut som_legend = String::new();
    if annotate_on {
        let _ = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, &format!("{SNAPSHOT_JS}(400, false)"))
            .await;
        if let Ok(val) = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, SOM_SHOW_JS)
            .await
            && let Some(arr) = val.as_array()
            && !arr.is_empty()
        {
            let mut lines = Vec::with_capacity(arr.len() + 1);
            lines.push(format!(
                "\n--- 视觉标注图例（共 {} 个可见交互元素）---",
                arr.len()
            ));
            for item in arr.iter().take(80) {
                let r = item.get("ref").and_then(Value::as_str).unwrap_or("?");
                let role = item.get("role").and_then(Value::as_str).unwrap_or("?");
                let lbl = item.get("label").and_then(Value::as_str).unwrap_or("");
                if lbl.is_empty() {
                    lines.push(format!("[{r}] {role}"));
                } else {
                    lines.push(format!("[{r}] {role} \"{lbl}\""));
                }
            }
            som_legend = lines.join("\n");
        }
    }

    let cap_res = tab.cdp.call("Page.captureScreenshot", params).await;
    if annotate_on {
        let _ = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, SOM_HIDE_JS)
            .await;
    }
    let res = cap_res.map_err(exec_err)?;
    let data = res
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowserError::new(ErrorCode::ExecutionError, "截图结果缺 data"))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| {
            BrowserError::new(
                ErrorCode::ExecutionError,
                format!("截图 base64 解码失败: {e}"),
            )
        })?;
    *tab.frame.lock().await = Some(Frame {
        data: bytes.clone(),
    });
    let st = page_state(tab).await?;
    let silent = silent == Some(true);
    let shot_line = format_shot_line(save_shot_pair(&bytes), silent);
    let inline = if bytes.len() <= 2_000_000 {
        format!(
            "{}{}{}",
            crate::computer::IMG_OPEN,
            data,
            crate::computer::IMG_CLOSE
        )
    } else {
        String::new()
    };
    let panel_note = if silent {
        if inline.is_empty() {
            "内部截图没有内联（超过 2MB，模型看不到）；请改用局部截图"
        } else {
            "内部截图"
        }
    } else if tab.shell_label.is_some() {
        "截图已拍下（网页面板显示实时页面，截图在对话里）"
    } else {
        "截图已刷新到网页面板"
    };
    Ok(format!(
        "{}{}{}{}。{}{}{}",
        shot_line,
        panel_note,
        if full_page == Some(true) {
            "（整页）"
        } else if element_clip.is_some() {
            "（元素裁剪）"
        } else {
            ""
        },
        if annotate_on {
            "（含编号标注）"
        } else {
            ""
        },
        st.render(),
        som_legend,
        inline
    ))
}

/// 若本步操作期间新捕获到 JS 异常 / console.error / HTTP>=400 / 网络失败，
/// 返回紧凑的 1~3 行摘要（零新增报错时返回空串，省掉模型单独调 get_errors/evaluate 排错）。
async fn format_new_errors_since(tab: &WebTab, before_len: usize) -> String {
    let list = tab.errors_snapshot().await;
    if list.len() <= before_len {
        return String::new();
    }
    let added = &list[before_len..];
    let mut out = format!("\n⚠ 本步新捕获 {} 条页面错误：", added.len());
    for e in added.iter().take(3) {
        out.push_str(&format!(
            "\n  - [{}] {}",
            e.kind,
            truncate_str(&e.summary, 180)
        ));
    }
    if added.len() > 3 {
        out.push_str(&format!(
            "\n  … 其余 {} 条可用 get_errors 查看",
            added.len() - 3
        ));
    }
    out
}

pub(crate) fn exec_err(e: String) -> BrowserError {
    if e.contains("连接已断开") {
        BrowserError::new(
            ErrorCode::BackendUnavailable,
            format!("浏览器连接已断开（标签页崩溃或浏览器退出）: {e}"),
        )
    } else {
        BrowserError::new(ErrorCode::ExecutionError, e)
    }
}

/// 格式化截图落盘头：
/// - `silent=true`：只输出 `截图已保存：<rel>`（供前端工具行渲染可点击文件胶囊，不带 markdown 图片链接，
///   避免在助手气泡底部 `.msg-shots` 自动摊开大图）；
/// - `silent=false`：同时输出 markdown 图片链接与保存路径（气泡底部收尾摊开 + 工具行胶囊）。
fn format_shot_line(saved: Option<(String, String)>, silent: bool) -> String {
    match saved {
        Some((rel, _url)) if silent => format!("截图已保存：{rel}\n"),
        Some((_rel, url)) => format!("![页面截图]({url})\n截图已保存：{url}\n"),
        None => String::new(),
    }
}

/// 截图落盘到工作区（2026-10-31：聊天界面显示图片）。
/// 存到 `<workspace>/.agent/screenshots/` 下，返回 `(工作区相对路径, /api/workspace/raw?path=... URL)`。
/// 若当前在 git worktree 里跑任务，直接落盘到主仓库的 `.agent/screenshots/`：
/// 避免 `/api/workspace/raw`（按主工作区解析）404，也避免 worktree 合并/删除后历史截图裂图。
/// 只用时间戳命名：同一毫秒重复截图会覆盖上一张，不堆垃圾文件。
fn save_shot_pair(png: &[u8]) -> Option<(String, String)> {
    let ws = crate::tools::workspace_root();
    let root = crate::worktree::main_repo_root(&ws).unwrap_or(ws);
    let dir = root.join(".agent").join("screenshots");
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let rel = format!(".agent/screenshots/shot-{ts}.png");
    let full = root.join(&rel);
    if std::fs::write(&full, png).is_err() {
        return None;
    }
    let url = format!(
        "/api/workspace/raw?path={}",
        rel.replace('%', "%25").replace('/', "%2F")
    );
    Some((rel, url))
}

#[cfg(test)]
fn save_shot_to_workspace(png: &[u8]) -> Option<String> {
    save_shot_pair(png).map(|(_, url)| url)
}

/// 后端类错误的人话化（navigate 超时时满屏
/// 「[backend_unavailable] 浏览器会话异常已重置：CDP 调用超时: Page.navigate」，
/// 要的是 AI 能自然地说「访问超时」）。人话在前（模型转述给用户），
/// 原始细节留在尾部（诊断用），错误码仍由 BrowserError Display 前置。
pub(crate) fn friendly_backend_error(e: &str) -> String {
    // chrome_error_note 生成的已是完整人话（含代理诊断），原样透传
    if e.starts_with("访问失败：") {
        return e.to_string();
    }
    if e.contains("CDP 调用超时") {
        timeout_error_text(e, &probe_system_proxy())
    } else if e.contains("连接已断开") || e.contains("actor 已退出") {
        format!(
            "浏览器连接已断开：浏览器进程可能已被系统回收。重试 navigate 会自动重新拉起。（{e}）"
        )
    } else {
        format!("浏览器暂时不可用：重试 navigate 即可，仍不行就 close_browser 后重新打开。（{e}）")
    }
}

/// CDP 超时的人话（纯函数可单测）。确诊「代理客户端活着、系统代理开关关闭」=
/// 环境误配，重试/重开都救不了——文案必须终局（2026-09-27 真机实测：旧文案
/// 「可以重试一次；仍不行就 close_browser 后重新打开」在前、代理诊断缀在尾，
/// 模型照前半句连试 close_browser + 导航又烧一分多钟）。
pub(crate) fn timeout_error_text(e: &str, diag: &ProxyDiagnosis) -> String {
    let retry_ok = !matches!(diag, ProxyDiagnosis::ClientAliveSwitchOff(_));
    format!(
        "访问超时：浏览器没有在预期时间内响应（页面打开太慢或网络不通都会这样）。{}（{e}）{}",
        if retry_ok {
            "可以重试一次；仍不行就 close_browser 后重新打开。"
        } else {
            "原因已定位：本机代理客户端在运行但系统代理开关是关闭的（浏览器跟随系统代理=直连），重试和 close_browser 重开都救不了——不要再重试，直接结束本轮向用户说明：打开代理客户端的「系统代理」或 TUN 模式即可，改好后会让你重试。注意这只影响外网：本地地址（127.0.0.1/localhost/工作区文件）不走代理，照常可开，别因此放弃内置浏览器。"
        },
        diagnosis_hint(diag),
    )
}

/// 落点检查：导航结束后页面停在 chrome-error = 访问失败。
/// 先分「HTTP 错误页（站点可达，4xx/5xx）」与「网络不通（超时/被拒/被墙）」两种再给人话
/// （别再重试 + 对应诊断）；不在错误页返回 None。
pub(crate) async fn chrome_error_note(tab: &WebTab) -> Option<String> {
    let url = current_page_url(tab).await?;
    if !url.starts_with("chrome-error://") {
        return None;
    }
    Some(chrome_error_detail(tab).await)
}

/// chrome-error 落地后的完整人话：HTTP 错误页走「站点可达」口径，其余才是网络不通。
/// 求值读不到状态码（弹窗/页面楔死）时按网络不通处理，与旧行为一致。
async fn chrome_error_detail(tab: &WebTab) -> String {
    if let Some(code) = http_error_code(tab).await {
        return http_error_text(code);
    }
    let target = error_target_url(tab).await;
    chrome_error_text(
        target.as_deref().unwrap_or("chrome-error://chromewebdata/"),
        &probe_system_proxy(),
    )
}

/// 从导航历史里捞出错页**之前**的目标地址（失败诊断分流用：本地地址与外网的
/// 人话完全不同）。历史里只有 chrome-error 一条时返回 None，走通用文案。
async fn error_target_url(tab: &WebTab) -> Option<String> {
    let hist = tab
        .cdp
        .call("Page.getNavigationHistory", json!({}))
        .await
        .ok()?;
    let entries = hist.get("entries")?.as_array()?;
    entries
        .iter()
        .rev()
        .filter_map(|e| e.get("url")?.as_str())
        .find(|u| !u.starts_with("chrome-error://"))
        .map(String::from)
}

/// 本地地址判定（错误文案分流用）：127.0.0.1/localhost/[::1]/file://。
/// 这些地址不走代理，失败也不该跑代理诊断——2026-10-31 真机实测：agent 起的
/// 本地端口没服务在听，报「系统代理开关关闭」把它带去查代理，白烧十几轮。
pub(crate) fn is_local_url(url: &str) -> bool {
    let u = url.trim();
    if u.starts_with("file://") {
        return true;
    }
    let rest = match u.split_once("://") {
        Some((scheme, r))
            if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
        {
            r
        }
        _ => return false,
    };
    let host = rest.split('/').next().unwrap_or("");
    // [::1]:8080 → 剥方括号取 ::1；普通 host:port → 剥端口（两个分支顺序不能反）
    let bare = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next().unwrap_or(h)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    matches!(
        bare.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// 读错误页正文里的 HTTP 状态码（Chromium 的 4xx/5xx 错误页正文含 "HTTP ERROR 404"，
/// 中文本地化也只翻前半句）。读不到/不是 HTTP 错误返回 None——按网络不通处理。
async fn http_error_code(tab: &WebTab) -> Option<u16> {
    let v = tab
        .cdp
        .evaluate_in_isolated_world(
            ISOLATED_WORLD,
            "document.body ? (document.body.innerText || '') : ''",
        )
        .await
        .ok()?;
    parse_http_error_code(v.as_str()?)
}

/// 纯函数：从错误页正文提取三位状态码（可单测）。
pub(crate) fn parse_http_error_code(text: &str) -> Option<u16> {
    const MARK: &str = "HTTP ERROR ";
    let idx = text.find(MARK)?;
    let digits: String = text[idx + MARK.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse()
        .ok()
        .filter(|code| (100..=599).contains(code))
}

/// HTTP 错误页的人话：站点可达，别再往「网络不通/代理」上诊断，也别重试——
/// 把真实状态码告诉用户，让用户决定换地址还是换方式。
pub(crate) fn http_error_text(code: u16) -> String {
    format!(
        "访问失败：站点可达，但该地址返回了 HTTP {code} 错误页——页面不存在或不允许直接打开。\
         常见情形：API 端点只认 POST，用浏览器直接 GET 就会 404，这不是故障。\
         不要再重试导航；把真实状态码 {code} 告诉用户，按用户意图换地址或换方式（如 web_fetch）。"
    )
}

/// 失败路径专用：CDP 超时那一刻 Chromium 往往还在连接（错误页要再等约 10s 才落地），
/// 轮询等错误页出现再给诊断——多花几秒换「别再瞎重试 + 怎么修」的 actionable 结论。
pub(crate) async fn chrome_error_note_wait(tab: &WebTab, max_ms: u64) -> Option<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(max_ms);
    loop {
        if let Some(url) = current_page_url(tab).await
            && url.starts_with("chrome-error://")
        {
            return Some(chrome_error_detail(tab).await);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

/// chrome-error 页的人话（纯函数可单测）。确诊代理误配时点名「重开也没用」，
/// 别让模型照旧文案去 close_browser 折腾一轮。
pub(crate) fn chrome_error_text(url: &str, diag: &ProxyDiagnosis) -> String {
    // 本地地址连不上 = 端口没服务在听，跟代理无关——别把模型带去查代理
    //（2026-10-31 真机实测：本地端口拒连被报成「系统代理开关关闭」，agent 白烧十几轮）
    if is_local_url(url) {
        return format!(
            "访问失败：本地地址（{url}）连不上——这个端口本机没有服务在监听（连接被拒），就到这一步为止。\
             不要再重试同一地址：先确认服务是否真的启动、端口是否写对；预览工作区文件优先用工作区接口的本地地址，别自己另起服务。"
        );
    }
    let diagnosed = matches!(diag, ProxyDiagnosis::ClientAliveSwitchOff(_));
    let fix = if diagnosed {
        "原因已定位：本机代理客户端在运行但系统代理开关是关闭的——重试和 close_browser 重开都救不了，直接结束本轮告诉用户：打开代理客户端的「系统代理」或 TUN 模式即可。注意这只影响外网：本地地址（127.0.0.1/localhost/工作区文件）不走代理，照常可开，别因此放弃内置浏览器。"
    } else {
        "直接把「访问失败」告诉用户；若用户说网络已恢复，先 close_browser 重开浏览器实例再试一次。"
    };
    format!(
        "访问失败：页面落在浏览器错误页（{url}）——站点连不上（连接超时/被拒）。不要再重试导航。{fix}{}",
        diagnosis_hint(diag)
    )
}

/// 当前页 URL（优先 location.href——chrome 错误页的导航历史仍记原目标 URL，
/// 只有页面自己报的 href 才是 chrome-error://，2026-09-27 实测漏检；
/// 求值不可用时退回导航历史）。失败返回 None，不阻塞主流程。
pub(crate) async fn current_page_url(tab: &WebTab) -> Option<String> {
    let no_dialog = tab.dialog.lock().await.is_none();
    if no_dialog
        && let Ok(v) = tab
            .cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, "location.href")
            .await
        && let Some(s) = v.as_str()
        && !s.is_empty()
    {
        return Some(s.to_string());
    }
    let hist = tab
        .cdp
        .call("Page.getNavigationHistory", json!({}))
        .await
        .ok()?;
    let entries = hist.get("entries")?.as_array()?;
    let idx = hist.get("currentIndex")?.as_u64()? as usize;
    entries.get(idx)?.get("url")?.as_str().map(String::from)
}

/// 系统代理探测结果（chrome-error / CDP 超时的落点诊断用）。真机实测（2026-09-27）：
/// 代理客户端在跑但「系统代理」开关关闭时，浏览器跟随系统=直连，被墙站点必超时
/// （curl 显式走代理却秒通）——这个组合值得点名，用户一拨开关就好。
pub(crate) enum ProxyDiagnosis {
    /// 探测不到可信结论（注册表读不到/开关关且无本地代理端口）：不带诊断
    Silent,
    /// 开关开着但仍不通：查分流规则
    EnabledButBlocked,
    /// 实测误配：客户端活着、开关关闭——重试无解，必须用户拨开关
    ClientAliveSwitchOff(String),
}

/// 读 HKCU 注册表 + 探本地代理端口，归入 [ProxyDiagnosis]。
pub(crate) fn probe_system_proxy() -> ProxyDiagnosis {
    let Ok(out) = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ])
        .creation_flags(0x0800_0000)
        .output()
    else {
        return ProxyDiagnosis::Silent;
    };
    let (enabled, server) = parse_proxy_state(&String::from_utf8_lossy(&out.stdout));
    match (enabled, server) {
        (true, _) => ProxyDiagnosis::EnabledButBlocked,
        (false, Some(server)) if local_proxy_alive(&server) => {
            ProxyDiagnosis::ClientAliveSwitchOff(server)
        }
        _ => ProxyDiagnosis::Silent,
    }
}

/// 诊断 → 附给模型的人话（不确诊时返回空串）。
pub(crate) fn diagnosis_hint(diag: &ProxyDiagnosis) -> String {
    match diag {
        ProxyDiagnosis::EnabledButBlocked => {
            "另外：系统代理当前已开启但仍不通——检查代理客户端的分流规则（该站点是否被分到了直连）。"
                .to_string()
        }
        ProxyDiagnosis::ClientAliveSwitchOff(server) => format!(
            "另外：检测到本机有代理客户端在运行（注册表里留着 {server} 这个地址），但系统代理开关是关闭的——\
             现在没有任何流量在走 {server}，浏览器是直连，直连不通的站点才会超时；\
             打开代理客户端的「系统代理」或 TUN 模式即可，打开后外网流量才借道它出去。"
        ),
        ProxyDiagnosis::Silent => String::new(),
    }
}

/// 解析 `reg query` 输出里的 ProxyEnable/ProxyServer。纯函数（可单测）。
/// ProxyServer 可能是 `host:port` 或 `http=…;https=…` 分号形式。
pub(crate) fn parse_proxy_state(text: &str) -> (bool, Option<String>) {
    let mut enabled = false;
    let mut server: Option<String> = None;
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        match parts[0] {
            "ProxyEnable" => enabled = parts[2] == "0x1",
            "ProxyServer" => server = Some(parts[2..].join(" ")),
            _ => {}
        }
    }
    (enabled, server)
}

/// 代理地址（可能分号分隔多个 host:port）是否有任一端口活着。
pub(crate) fn local_proxy_alive(server: &str) -> bool {
    server.split(';').any(|s| {
        let s = s.trim();
        // http=host:port 形态取值部分；纯 host:port 直接用
        let hp = s.split_once('=').map(|(_, v)| v).unwrap_or(s);
        let Some((host, port)) = hp.rsplit_once(':') else {
            return false;
        };
        let Ok(addr) = format!("{host}:{port}").parse::<std::net::SocketAddr>() else {
            return false;
        };
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200)).is_ok()
    })
}

/// 输入：聚焦（真实点击）→ 全选清空 → 插文本 → 可选回车。
pub(crate) async fn input_into(
    tab: &WebTab,
    x: i64,
    y: i64,
    text: &str,
    submit: bool,
) -> Result<(), String> {
    dispatch_click(tab, x, y, MouseButton::Left, 0).await?;
    // Ctrl+A 全选后输入即替换（真实用户习惯，比直接置 value 更贴站点行为）
    for t in ["rawKeyDown", "keyUp"] {
        let _ = tab
            .cdp
            .call(
                "Input.dispatchKeyEvent",
                json!({ "type": t, "key": "a", "code": "KeyA", "windowsVirtualKeyCode": 65, "modifiers": 2 }),
            )
            .await;
    }
    if !text.is_empty() {
        tab.cdp
            .call("Input.insertText", json!({ "text": text }))
            .await?;
    }
    if submit {
        press_key(tab, "Enter", 0).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        tab.cdp.invalidate_worlds();
    }
    Ok(())
}

/// 按键（rawKeyDown + keyUp，带修饰键位掩码）。
pub(crate) async fn press_key(tab: &WebTab, key: &str, modifiers: i64) -> Result<(), String> {
    let vk = virtual_key_code(key);
    for t in ["rawKeyDown", "keyUp"] {
        tab.cdp
            .call(
                "Input.dispatchKeyEvent",
                json!({ "type": t, "key": key, "windowsVirtualKeyCode": vk, "modifiers": modifiers }),
            )
            .await?;
    }
    Ok(())
}

/// 常用键的 Windows 虚拟键码（缺省 0 让 Chromium 按 key 名自己推）。
pub(crate) fn virtual_key_code(key: &str) -> i64 {
    match key {
        "Enter" => 13,
        "Tab" => 9,
        "Escape" => 27,
        "Backspace" => 8,
        "Delete" => 46,
        "ArrowUp" => 38,
        "ArrowDown" => 40,
        "ArrowLeft" => 37,
        "ArrowRight" => 39,
        "Home" => 36,
        "End" => 35,
        "PageUp" => 33,
        "PageDown" => 34,
        " " => 32,
        _ => 0,
    }
}

// —— 网页面板（自桌面壳落地起，帧流/驻留/dialog）——

#[cfg(test)]
mod shot_tests {
    use super::*;

    /// 截图落盘（2026-10-31「聊天界面显示图片」）：写进工作区并把相对路径转成
    /// 前端 md() 认的 /api/workspace/raw 图片地址。切到临时工作区，不碰用户目录。
    #[test]
    fn shot_saved_to_workspace_with_md_ready_url() {
        let tmp = std::env::temp_dir().join(format!("pawch-shot-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let old = crate::tools::set_workspace_root(&tmp);
        let url = save_shot_to_workspace(b"\x89PNG\r\n\x1a\nfake").expect("应落盘成功");
        crate::tools::set_workspace_root(&old);

        assert!(
            url.starts_with("/api/workspace/raw?path="),
            "URL 形态: {url}"
        );
        assert!(url.contains(".agent"), "应落在 .agent 下: {url}");
        let dir = tmp.join(".agent").join("screenshots");
        let n = std::fs::read_dir(&dir)
            .map(|d| d.filter_map(|e| e.ok()).count())
            .unwrap_or(0);
        assert_eq!(n, 1, "应写出 1 个文件");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn silent_shot_line_emits_saved_path_without_md_image() {
        let pair = Some((
            ".agent/screenshots/shot-123.png".to_string(),
            "/api/workspace/raw?path=.agent%2Fscreenshots%2Fshot-123.png".to_string(),
        ));
        let silent = format_shot_line(pair.clone(), true);
        assert_eq!(silent, "截图已保存：.agent/screenshots/shot-123.png\n");
        assert!(!silent.contains("!["), "silent 不应输出 markdown 图片链接");

        let normal = format_shot_line(pair, false);
        assert!(normal.contains("![页面截图](/api/workspace/raw?path="));
        assert!(normal.contains("截图已保存："));
    }
}
