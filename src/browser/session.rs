use super::*;

/// 杀掉浏览器进程并回收（Arc 里的 Child 需经 Mutex 拿可变引用；shell 模式无进程）。
/// job 字段的存在意义就是把保险丝持有到会话结束（Drop = TerminateJobObject 团灭整树），
/// 这里读它一面上日志、一面让"字段没被读到"的告警闭嘴。
pub(crate) fn kill_child(s: &BrowserSession) {
    if let Some(c) = s.child.as_ref()
        && let Ok(mut c) = c.lock()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
    if s.job.is_some() {
        log("browser.job.reap", json!({}));
    }
}

/// 清理别的进程留下的旧浏览器 profile（名字前缀相同、不属于本进程）。
/// 被占用的目录（残留浏览器还活着）删不动就跳过，错误一律忽略。
pub(crate) fn clean_stale_profiles(keep: &PathBuf) {
    let dir = keep.parent().unwrap_or_else(|| std::path::Path::new("."));
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("browser-profile") {
                let p = e.path();
                if p != *keep {
                    let _ = std::fs::remove_dir_all(&p);
                }
            }
        }
    }
}

// —— 浏览器发现与拉起 ——

/// 收集 WebView2 运行时目录下的 msedge.exe（真机踩过：用户机器**没装完整版
/// Edge/Chrome**，界面本身跑在 WebView2 里——运行时在
/// `Program Files (x86)\Microsoft\EdgeCore\<版本>\msedge.exe`，同样能
/// `--headless=new --remote-debugging-port` 起无头 CDP（实测 HeadlessChrome/153 OK）。
/// EdgeWebKit\Application\<版本> 是老布局，一并扫。只收数字开头的版本目录
/// （EdgeCore\Optimized 是占位副本，不是完整浏览器）。
pub(crate) fn webview2_runtime_exes(pf: &str, pf86: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in [pf86, pf] {
        for prefix in ["Microsoft\\EdgeCore", "Microsoft\\EdgeWebKit\\Application"] {
            let dir = PathBuf::from(base).join(prefix);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .filter(|e| {
                    e.path().is_dir()
                        && e.file_name()
                            .to_string_lossy()
                            .starts_with(|c: char| c.is_ascii_digit())
                })
                .map(|e| e.path().join("msedge.exe"))
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            out.extend(found);
        }
    }
    out
}

pub(crate) fn find_browser_exe() -> Result<PathBuf, String> {
    if let Some(p) = crate::config::env_pawch("BROWSER_PATH")
        && !p.to_string_lossy().trim().is_empty()
    {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Ok(p);
        }
    }
    // 环境变量可能整体缺失（如从某些最小环境里拉起服务）——回落硬编码常见路径
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    let pf86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
    let lf = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let mut candidates: Vec<PathBuf> = vec![
        format!("{pf86}\\Microsoft\\Edge\\Application\\msedge.exe").into(),
        format!("{pf}\\Microsoft\\Edge\\Application\\msedge.exe").into(),
        format!("{pf}\\Google\\Chrome\\Application\\chrome.exe").into(),
        format!("{pf86}\\Google\\Chrome\\Application\\chrome.exe").into(),
        format!("{lf}\\Google\\Chrome\\Application\\chrome.exe").into(),
    ];
    // WebView2 运行时殿后（没装完整版浏览器时的唯一 Chromium 来源）
    candidates.extend(webview2_runtime_exes(&pf, &pf86));
    candidates.into_iter().find(|p| p.is_file()).ok_or_else(|| {
        "找不到 Edge/Chrome/WebView2 运行时（设 PAWCH_AGENT_BROWSER_PATH 指到浏览器 exe 可用）"
            .to_string()
    })
}

/// CDP HTTP 端点客户端（环回、no_proxy——坑 17：本机代理环境变量会拦环回请求）。
pub(crate) fn dev_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| format!("构建 HTTP 客户端失败: {e}"))
}

/// 探测 CDP HTTP 端点，拿到页面 target 的 (id, ws 地址)。
pub(crate) async fn wait_page_target(
    port: u16,
    budget: Duration,
) -> Result<(String, String), String> {
    let client = dev_client()?;
    let deadline = tokio::time::Instant::now() + budget;
    let url = format!("http://127.0.0.1:{port}/json/list");
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = client.get(&url).send().await
            && let Ok(text) = resp.text().await
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && let Some(targets) = v.as_array()
            && let Some(page) = targets
                .iter()
                .find(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            && let Some(id) = page.get("id").and_then(Value::as_str)
            && let Some(ws) = page.get("webSocketDebuggerUrl").and_then(Value::as_str)
        {
            return Ok((id.to_string(), ws.to_string()));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err("等待浏览器 CDP 端点超时（10s 内 /json/list 无 page target）".into())
}

/// 浏览器进程是否还活着（/json/version 可达）。
pub(crate) async fn browser_alive(port: u16) -> bool {
    if let Ok(c) = dev_client() {
        return c
            .get(format!("http://127.0.0.1:{port}/json/version"))
            .send()
            .await
            .is_ok();
    }
    false
}

/// 会话级探活（防误杀正在播视频/高负载页面的标签页）：
/// 1. Shell 模式下若壳控制通道仍在线且任意标签页的 CDP WebSocket 连接仍存活，直接判活——
///    不再因单次 `/json/version` HTTP 抖动/3s 超时就把整套 `SESSION` 判 `browser.stale`
///    并触发下次 `new_tab` 的 `shell::reset()` 团灭用户所有已开标签页（2026-12-25 实测）；
/// 2. 其余场景（0 标签页或无头模式）对 `/json/version` 做 2 次探活（间隔 300ms），
///    连续两次失败才判死。
pub(crate) async fn session_alive(s: &BrowserSession) -> bool {
    if s.mode == HostMode::Shell && shell::available() {
        let has_live_tab = s
            .tabs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|t| t.cdp.is_alive());
        if has_live_tab {
            return true;
        }
    }
    if browser_alive(s.port).await {
        return true;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    browser_alive(s.port).await
}

/// 经 CDP HTTP 端点开一个新标签页（PUT /json/new；老版本只认 GET，失败回退）。
/// 固定 about:blank 起步，导航统一走 CDP（能等加载完成）。
pub(crate) async fn dev_new_target(port: u16) -> Result<(String, String), String> {
    let client = dev_client()?;
    for method in ["PUT", "GET"] {
        let u = format!("http://127.0.0.1:{port}/json/new?about:blank");
        let req = if method == "PUT" {
            client.put(&u)
        } else {
            client.get(&u)
        };
        if let Ok(resp) = req.send().await
            && let Ok(text) = resp.text().await
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && let Some(id) = v.get("id").and_then(Value::as_str)
            && let Some(ws) = v.get("webSocketDebuggerUrl").and_then(Value::as_str)
        {
            return Ok((id.to_string(), ws.to_string()));
        }
    }
    Err("无法创建标签页（/json/new 不可用）".into())
}

/// 关闭标签页（GET /json/close）。
pub(crate) async fn dev_close_target(port: u16, id: &str) {
    if let Ok(c) = dev_client() {
        let _ = c
            .get(format!("http://127.0.0.1:{port}/json/close/{id}"))
            .send()
            .await;
    }
}

/// 建一条标签页连接（Page.enable + 可选导航等待加载完成）并挂进会话。
pub(crate) async fn create_tab(
    session: &BrowserSession,
    url: &str,
    agent: bool,
) -> Result<Arc<WebTab>, String> {
    // 串行化整段「发现 target + 入表」：并发建页时两边都会把对方刚建出来的 target
    // 当成自己的（2026-11-20 真机：两条 browser.tab.new 同毫秒、同 id → tabs 重复
    // id → 前端 keyed each 抛错中断整轮渲染）。导航在锁内做，代价是并发建页排队，
    // 换的是 id 唯一。
    let _gate = session.tab_create_lock.lock().await;
    create_tab_locked(session, url, agent).await
}

async fn create_tab_locked(
    session: &BrowserSession,
    url: &str,
    agent: bool,
) -> Result<Arc<WebTab>, String> {
    let (id, ws, shell_label) = match session.mode {
        // shell 模式一律 about:blank 起步：WebView2 的 child webview 带初始 URL 创建时，
        // 导航一提交 CDP target 就被换掉（实测 Edg/153：about:blank target 上线 180ms 后
        // 随导航消失），先建空白页再走 CDP Page.navigate 才能稳住 target
        HostMode::Shell => shell_create_target(session).await?,
        HostMode::Headless => {
            let (id, ws) = dev_new_target(session.port).await?;
            (id, ws, None)
        }
    };
    // 最后一道闸：同一个 target 只入表一次。理论上建页锁已经排除了这条路径，但
    // target 发现依赖异步的壳/CDP 侧状态，宁可复用既有 tab 也不能让重复 id 落到
    // 前端。多建出来的 shell webview 立刻回收。
    if let Some(existing) = session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|t| t.id == id)
        .cloned()
    {
        if let Some(label) = shell_label.as_deref() {
            shell::close(label);
        }
        if agent {
            existing.agent.store(true, Ordering::Relaxed);
        }
        return Ok(existing);
    }
    let cdp = cdp::Cdp::connect(&ws).await?;
    cdp.call("Page.enable", json!({})).await?;
    let _ = cdp.call("Runtime.enable", json!({})).await;
    let _ = cdp.call("Network.enable", json!({})).await;
    let tab = WebTab::new(id, agent, cdp, shell_label);
    spawn_tab_events(tab.clone());
    // 继承会话当前视口模式（如用户在侧栏选了「桌面」或「手机」，新建标签页立即生效）
    let preset = session.viewport_preset();
    if preset != ViewportPreset::Auto {
        let (rx, ry, rw, rh) = session
            .last_rect
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or((0, 0, VIEWPORT_W, VIEWPORT_H));
        let layout = compute_layout(rx, ry, rw, rh, preset);
        let _ = apply_tab_emulation(&tab, layout, session.mode == HostMode::Shell, true).await;
    }
    session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(tab.clone());
    if url != "about:blank" && !url.is_empty() {
        if let Err(nav_err) = navigate_tab(&tab, url).await {
            let msg = if nav_err.contains("连接已断开") {
                friendly_backend_error(&nav_err)
            } else {
                // 导航失败（CDP 超时/事件超时）：等错误页落地，落点诊断比原始错误有用
                chrome_error_note_wait(&tab, 12_000)
                    .await
                    .unwrap_or_else(|| friendly_backend_error(&nav_err))
            };
            close_tab(session, &tab.id).await;
            return Err(msg);
        }
        // 成功路径也查：错误页同样会触发 load 事件
        if let Some(msg) = chrome_error_note(&tab).await {
            close_tab(session, &tab.id).await;
            return Err(msg);
        }
    }
    log(
        "browser.tab.new",
        json!({ "id": tab.id, "agent": agent, "url": url, "shell": session.mode == HostMode::Shell }),
    );
    Ok(tab)
}

/// shell 模式建标签页：指挥壳建 about:blank child webview → 在壳的 CDP 端点上发现新
/// target → 连上它的页面级 WS。返回 (target id, ws url, shell label)。
pub(crate) async fn shell_create_target(
    session: &BrowserSession,
) -> Result<(String, String, Option<String>), String> {
    if !shell::available() {
        return Err("桌面壳控制通道未连接（壳没跑或已断开）".into());
    }
    // label 单调递增不复用（2026-10-08 修）：wv-{len+1} 在关一个再建时复用同名，
    // 壳侧异步销毁窗口里两个 webview 同名，close/visible/rect 作用对象歧义。
    let label = format!(
        "wv-{}",
        session
            .shell_label_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    // 初始矩形：保持隐藏建页时一律放到屏幕外（-4000,-4000），宽高沿用最近面板尺寸（无则 1024×768）。
    // 真实归位由 sync_shell_visibility 在显示前下发 rect + visible=true 完成，绝不把未显示的
    // child webview 建在主界面可视区域之上。
    let (w, h) = session
        .last_rect
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map(|(_, _, w, h)| (w as f64, h as f64))
        .unwrap_or((1024.0, 768.0));
    let (x, y) = (-4000.0, -4000.0);
    // 发现基线：**发指令前**快照全部 page target id——壳里上一个会话残留的 webview
    // （服务重启后壳不重启时就有）target 还在列表里，只排除自己的 tab 会认领到将死的
    // 旧 target，连上就断
    let known = all_page_target_ids(session.port).await;
    // 画布底色跟应用主题：系统深色时 WebView2 默认画布是黑的，浅色主题下
    // 空白页（about:blank）会衬出一块黑
    shell::create(
        &label,
        "about:blank",
        (x, y, w, h),
        false,
        shell::themed_webview_bg(),
    );
    match wait_new_page_target(session.port, &known, Duration::from_secs(8)).await {
        Ok((id, ws)) => Ok((id, ws, Some(label))),
        Err(e) => {
            shell::close(&label); // 建出来没人认领的 webview 回收掉
            Err(format!(
                "等待桌面壳 webview 上线超时（CDP 端口 {port} 不可用？被别的程序占了？）: {e}",
                port = session.port
            ))
        }
    }
}

/// 拉一次壳 CDP 端点的 page target 列表（端点不可用/解析失败返回空）。
pub(crate) async fn fetch_page_targets(port: u16) -> Vec<Value> {
    let Ok(client) = dev_client() else {
        return Vec::new();
    };
    let Ok(resp) = client
        .get(format!("http://127.0.0.1:{port}/json/list"))
        .send()
        .await
    else {
        return Vec::new();
    };
    let Ok(text) = resp.text().await else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// 轮询 page target 列表直到 `until` 满足或超时，返回最后一次看到的列表。
pub(crate) async fn poll_page_targets(
    port: u16,
    budget: Duration,
    until: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        let list = fetch_page_targets(port).await;
        if until(&list) {
            return list;
        }
        if tokio::time::Instant::now() >= deadline {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// 当前 CDP 端口上全部 page target id（发现基线用；端点不可用时返回空）。
pub(crate) async fn all_page_target_ids(port: u16) -> Vec<String> {
    fetch_page_targets(port)
        .await
        .iter()
        .filter_map(|t| t.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// 等「非壳内部」的 page target 全部消失（reset 后旧 webview 异步销毁，见 shell_launch）。
/// 只剩壳自己的 UI/DevTools 窗口即算稳了；超时也放行（不阻塞启动）。
pub(crate) async fn wait_targets_settled(port: u16, budget: Duration) {
    poll_page_targets(port, budget, |list| {
        list.iter().filter(|t| !is_shell_internal_target(t)).count() == 0
    })
    .await;
}

/// 轮询 /json/list 找新 page target（壳的 UI 自己的 webview 与 DevTools 窗口要排除）。
pub(crate) async fn wait_new_page_target(
    port: u16,
    known: &[String],
    budget: Duration,
) -> Result<(String, String), String> {
    let list = poll_page_targets(port, budget, |list| {
        list.iter().any(|t| {
            !known
                .iter()
                .any(|k| Some(k.as_str()) == t.get("id").and_then(Value::as_str))
                && !is_shell_internal_target(t)
        })
    })
    .await;
    list.iter()
        .find(|t| {
            !known
                .iter()
                .any(|k| Some(k.as_str()) == t.get("id").and_then(Value::as_str))
                && !is_shell_internal_target(t)
        })
        .and_then(|t| {
            let id = t.get("id").and_then(Value::as_str)?;
            let ws = t.get("webSocketDebuggerUrl").and_then(Value::as_str)?;
            Some((id.to_string(), ws.to_string()))
        })
        .ok_or_else(|| format!("{budget:?} 内没出现新的 page target"))
}

/// 壳自己的 UI webview（加载本机 HTTP 服务的那个）与 DevTools 窗口——都不是浏览器标签页。
pub(crate) fn is_shell_internal_target(t: &Value) -> bool {
    let url = t.get("url").and_then(Value::as_str).unwrap_or("");
    let port = crate::server::port::active_http_port();
    url.starts_with("devtools://")
        || url.starts_with("chrome-devtools://")
        || url.contains(&format!("127.0.0.1:{port}"))
        || url.contains(&format!("localhost:{port}"))
        || url.contains("127.0.0.1:5173")
}

/// 关闭并移除一个标签页（连接即弃，进程侧异步关）。
pub(crate) async fn close_tab(session: &BrowserSession, id: &str) -> bool {
    let removed = {
        let mut tabs = session.tabs.lock().unwrap_or_else(|e| e.into_inner());
        let pos = tabs.iter().position(|t| t.id == id);
        if let Some(pos) = pos {
            let tab = tabs.remove(pos);
            tab.retired.store(true, Ordering::Relaxed);
            // shell 模式：壳里的 child webview 也要关
            if let Some(label) = tab.shell_label.as_deref() {
                shell::close(label);
            }
        }
        pos.is_some()
    };
    if removed {
        if session.visible().as_deref() == Some(id) {
            session.clear_visible();
        }
        if session.mode == HostMode::Headless {
            dev_close_target(session.port, id).await;
        }
        log("browser.tab.close", json!({ "id": id }));
    }
    removed
}

/// agent 工具的当前工作页：① 会话记录的 agent 页（跨站点导航迁到新页后指向新页）；
/// ② 兜底找任何带 agent 标记的页（旧会话迁移）；③ 都没有就建一个。
pub(crate) async fn agent_tab(session: &BrowserSession) -> Result<Arc<WebTab>, String> {
    // 检查+建页同一把锁：两个工具调用同时进来都看到「没有 agent 页」时，后进锁的
    // 那个复查能看到前者刚建好的页，不会再多建一页（与 create_tab 的 target 认领
    // 竞态是同一次真机事故的两半）。
    let _gate = session.tab_create_lock.lock().await;
    {
        let tabs = session
            .tabs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(sid) = crate::tools::task_session_id() {
            if let Some(id) = session.agent_tab_for_session(&sid)
                && let Some(t) = tabs.iter().find(|t| t.id == id)
            {
                return Ok(t.clone());
            }
            // 有明确会话上下文但该会话尚未绑定标签页（或原页已关）：
            // 为本会话新建独立标签页，绝不抢占其他会话的 agent 标签页。
        } else {
            if let Some(id) = session.agent_tab_now()
                && let Some(t) = tabs.iter().find(|t| t.id == id)
            {
                return Ok(t.clone());
            }
            if let Some(t) = tabs.iter().find(|t| t.agent.load(Ordering::Relaxed)) {
                session.set_agent_tab(&t.id);
                return Ok(t.clone());
            }
        }
    }
    let tab = create_tab_locked(session, "about:blank", true).await?;
    session.set_agent_tab(&tab.id);
    Ok(tab)
}

/// URL 的 host（小写、剥开头显 www；解析不了返回空串）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn host_of(url: &str) -> String {
    let after = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    let host = after
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// 两个 URL 是否同站点（host 等价，www 显式前缀不算差异；file:// 同路径不同 query/hash 算同站点）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn same_site(a: &str, b: &str) -> bool {
    if a.get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
        && b.get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        let pa = a.split(['?', '#']).next().unwrap_or("");
        let pb = b.split(['?', '#']).next().unwrap_or("");
        return !pa.is_empty() && pa.eq_ignore_ascii_case(pb);
    }
    let (ha, hb) = (host_of(a), host_of(b));
    !ha.is_empty() && ha == hb
}

/// agent 要浏览的下一个页面：默认固定复用当前 `agent` 工作页迭代，不再跨站点自动开新标签页
/// （只有显式调用 `new_tab` 时才另开新页）。返回 (目标页, 是否新开)。
pub(crate) async fn agent_tab_for_navigate(
    session: &Arc<BrowserSession>,
    _url: &str,
) -> Result<(Arc<WebTab>, bool), String> {
    let cur = agent_tab(session).await?;
    Ok((cur, false))
}

/// 按 id 取标签页。
pub(crate) fn get_tab(session: &BrowserSession, id: &str) -> Result<Arc<WebTab>, String> {
    session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|t| t.id == id)
        .cloned()
        .ok_or_else(|| format!("标签页不存在: {id}"))
}

/// 按 id 取标签页并刷新该标签页自身的活跃时间（不刷新其他会话标签页）。
pub(crate) fn touch_tab(session: &BrowserSession, id: &str) -> Result<Arc<WebTab>, String> {
    let tab = get_tab(session, id)?;
    tab.touch();
    Ok(tab)
}

/// 桌面壳没跑时给人的话（不静默、不偷偷拉 Edge）。
pub(crate) const NO_SHELL_HINT: &str = "桌面壳没运行，内置浏览器不可用。网页在桌面壳的 child webview 里跑（不再另起 Edge 进程）：请启动 Pawch Agent 桌面壳（start.bat 现在会一起起壳），或在本面板「⋯ → 在默认浏览器中打开」看网页。确需无头模式（自动化/CI）设环境变量 PAWCH_AGENT_BROWSER_HEADLESS=1。";

/// 是否允许无头模式（默认关——没有壳就不起 Edge）。
pub(crate) fn headless_allowed() -> bool {
    crate::config::env_pawch("BROWSER_HEADLESS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

pub(crate) async fn launch() -> Result<Arc<BrowserSession>, String> {
    // shell 优先：桌面壳在跑就把浏览器搬进壳的 child webview（不再另起无头进程）
    if shell::available() {
        match shell_launch().await {
            Ok(s) => return Ok(s),
            Err(e) => {
                // 壳接着但 CDP 不可用（端口被抢/旧版壳）：禁用 shell 模式
                shell::disable();
                log("browser.shell.fallback", json!({ "err": e }));
            }
        }
    }
    // 没有壳：**默认不再自动拉无头 Edge**——用户多次明令不要起 Edge 进程，而
    // 浏览器的家就是壳。确需无头（自动化 / CI / 特意不用壳）时设 AGENT_BROWSER_HEADLESS=1。
    if !headless_allowed() {
        return Err(NO_SHELL_HINT.to_string());
    }
    let exe = find_browser_exe()?;
    // 预占一个环回空闲端口（进程退出即释放；极小概率被抢，重试一次）
    let mut last_err = String::new();
    for _ in 0..2 {
        let port = {
            let l = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
            l.local_addr().map_err(|e| e.to_string())?.port()
        };
        // profile 按进程 PID 隔离：宿主被强杀时无头浏览器会残留并握住 profile 单例锁
        // （真机踩过：残留 Edge 让下一次 launch「拉起后立即退出」）。顺手清掉别的旧 profile。
        // 缓存归数据目录（2026-11-02）：<data>/cache/browser-profile-<pid>，不再落 %TEMP%。
        let cache = crate::config::cache_root();
        let _ = std::fs::create_dir_all(&cache);
        let profile = cache.join(format!("browser-profile-{}", std::process::id()));
        clean_stale_profiles(&profile);
        let _ = std::fs::create_dir_all(&profile);
        let child = Command::new(&exe)
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-background-networking",
                "--mute-audio",
                "--hide-scrollbars",
                "--window-size=1280,900",
                &format!("--remote-debugging-port={port}"),
                // iframe 内嵌 DevTools 时前端会带 Origin 头连 ws，Chromium 默认拒。
                // 只放行应用自己的 origin——`*` 等于任何网页都能扫本机端口连 CDP
                // 控制浏览器（2026-11-30 审计 H36）。
                &format!(
                    "--remote-allow-origins=http://127.0.0.1:{0},http://localhost:{0}",
                    crate::server::port::active_http_port()
                ),
                &format!("--user-data-dir={}", profile.display()),
                "about:blank",
            ])
            .stdout(Stdio::null())
            // stderr 留管道：秒退时的退出码与报错原文是定位「为什么拉不起」的唯一线索
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return Err(format!("拉起浏览器失败（{}）: {e}", exe.display())),
        };
        // 生命周期保险丝：服务被硬杀（stop.bat 走 taskkill /F）时无头浏览器跟着死，
        // 不留孤儿 Edge 占内存（真机踩过：用户机器上留了个杀不掉的提权孤儿）
        let job = crate::jobguard::ChildJob::new();
        #[cfg(windows)]
        if let Some(j) = job.as_ref() {
            use std::os::windows::io::AsRawHandle;
            j.assign(child.as_raw_handle() as isize);
        }
        // 拉起后立刻探活：老版本 Edge 不认 --headless=new 会秒退
        tokio::time::sleep(Duration::from_millis(300)).await;
        if let Ok(Some(code)) = child.try_wait() {
            // 收 stderr（管道里已有内容；进程退出后读到 EOF 为止，限时收）
            let mut tail = String::new();
            if let Some(mut err) = child.stderr.take() {
                use std::io::Read;
                let deadline = Instant::now() + Duration::from_millis(500);
                let mut buf = [0u8; 1024];
                loop {
                    if Instant::now() > deadline {
                        break;
                    }
                    match err.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            tail.push_str(&String::from_utf8_lossy(&buf[..n]));
                            if tail.len() > 2000 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            let tail = tail.lines().rev().take(3).collect::<Vec<_>>().join(" | ");
            last_err = format!(
                "浏览器拉起后立即退出（exit={code:?}，{}）：{tail}",
                exe.display()
            );
            continue;
        }
        match wait_page_target(port, Duration::from_secs(10)).await {
            Ok((target_id, ws)) => {
                let cdp = cdp::Cdp::connect(&ws).await?;
                // loadEventFired 需要 Page 域使能；Runtime/Network 域用于页面报错与请求失败捕获
                cdp.call("Page.enable", json!({})).await?;
                let _ = cdp.call("Runtime.enable", json!({})).await;
                let _ = cdp.call("Network.enable", json!({})).await;
                log(
                    "browser.launch",
                    json!({ "exe": exe.display().to_string(), "port": port }),
                );
                // 启动自带的 about:blank 页即 agent 工具的专用标签页
                let first = WebTab::new(target_id, true, cdp, None);
                spawn_tab_events(first.clone());
                let session = Arc::new(BrowserSession {
                    mode: HostMode::Headless,
                    child: Some(std::sync::Mutex::new(child)),
                    job,
                    port,
                    tabs: std::sync::Mutex::new(vec![first]),
                    last_used_ms: AtomicU64::new(now_ms()),
                    visible_tab: std::sync::Mutex::new(None),
                    shell_tab: std::sync::Mutex::new(None),
                    panel_showing: std::sync::Mutex::new(false),
                    shell_suppress: std::sync::Mutex::new(panel::desired_shell_suppress()),
                    shell_suppress_applied: std::sync::Mutex::new(false),
                    shell_shown: std::sync::Mutex::new(None),
                    last_rect: std::sync::Mutex::new(None),
                    viewport_preset: std::sync::Mutex::new(ViewportPreset::Auto),
                    last_frame_poll_ms: AtomicU64::new(0),
                    agent_touched_ms: AtomicU64::new(0),
                    agent_tab_id: std::sync::Mutex::new(None),
                    session_agent_tabs: std::sync::Mutex::new(std::collections::HashMap::new()),
                    shell_label_seq: std::sync::atomic::AtomicU64::new(1),
                    tab_create_lock: Mutex::new(()),
                });
                ensure_reaper();
                return Ok(session);
            }
            Err(e) => {
                let _ = child.kill();
                last_err = e;
            }
        }
    }
    Err(last_err)
}

/// 壳 CDP 端口轻量探活（GET /json/version）——shell_launch 用它验证壳的 CDP 真的
/// 可用（不可用就整体回退无头模式）。**不再靠预建一个空白 agent 页来验证**：那个页
/// 会以「空白页 agent」的身份排在用户标签前面，多余（ agent 页按需创建）。
pub(crate) async fn probe_shell_cdp(port: u16) -> bool {
    let Ok(client) = dev_client() else {
        return false;
    };
    matches!(
        client.get(format!("http://127.0.0.1:{port}/json/version")).send().await,
        Ok(r) if r.status().is_success()
    )
}

/// shell 模式起会话：不预建任何页（用户打开面板看到的就是空态；agent 页在模型第一次
/// 用浏览器工具时按需创建）。这一步同时验证壳的 CDP 端口真的可用——不可用就整体
/// 回退无头模式。
pub(crate) async fn shell_launch() -> Result<Arc<BrowserSession>, String> {
    let cdp_port = shell::cdp_port();
    let session = Arc::new(BrowserSession {
        mode: HostMode::Shell,
        child: None,
        job: None,
        port: cdp_port,
        tabs: std::sync::Mutex::new(Vec::new()),
        last_used_ms: AtomicU64::new(now_ms()),
        visible_tab: std::sync::Mutex::new(None),
        shell_tab: std::sync::Mutex::new(None),
        panel_showing: std::sync::Mutex::new(false),
        shell_suppress: std::sync::Mutex::new(panel::desired_shell_suppress()),
        shell_suppress_applied: std::sync::Mutex::new(false),
        shell_shown: std::sync::Mutex::new(None),
        last_rect: std::sync::Mutex::new(None),
        viewport_preset: std::sync::Mutex::new(ViewportPreset::Auto),
        last_frame_poll_ms: AtomicU64::new(0),
        agent_touched_ms: AtomicU64::new(0),
        agent_tab_id: std::sync::Mutex::new(None),
        session_agent_tabs: std::sync::Mutex::new(std::collections::HashMap::new()),
        shell_label_seq: std::sync::atomic::AtomicU64::new(1),
        tab_create_lock: Mutex::new(()),
    });
    // 壳不重启而服务重启过时，上一个会话的 webview 还活着——先清干净再建，
    // 免得残留 target 干扰发现、白白常驻
    shell::reset();
    // 关掉旧 webview 后**等它们的 target 从 /json/list 消失**：实测旧 webview 的销毁
    // 是异步的（~180ms），这期间建出来的新 webview，其 target 会跟着旧的一起从列表
    // 里消失（CDP 连上就断）
    wait_targets_settled(session.port, Duration::from_secs(3)).await;
    if !probe_shell_cdp(session.port).await {
        return Err(format!("壳 CDP 端口 {} 探活失败", session.port));
    }
    ensure_reaper();
    log(
        "browser.launch",
        json!({ "mode": "shell", "port": cdp_port }),
    );
    Ok(session)
}

/// 串行化浏览器的清理与重启，避免并发 `ensure_session` 重复拉起进程，
/// 同时不把慢 I/O 锁死在全局 `SESSION` 上。
static LAUNCH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 确保有一个活的浏览器会话（死会话清理后重新拉起）。
pub(crate) async fn ensure_session() -> Result<Arc<BrowserSession>, String> {
    if let Some(existing) = { SESSION.lock().await.clone() } {
        existing.touch();
        if session_alive(&existing).await {
            let mut tmp = Some(existing.clone());
            if !reap_dead_tabs(&mut tmp).await? {
                return Ok(existing);
            }
            if let Some(refreshed) = tmp {
                let mut g = SESSION.lock().await;
                if g.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &existing)) {
                    *g = Some(refreshed.clone());
                    return Ok(refreshed);
                } else {
                    kill_child(&refreshed);
                    if let Some(cur) = g.as_ref() {
                        return Ok(cur.clone());
                    }
                }
            }
        }
    }

    let _launch_guard = LAUNCH_LOCK.lock().await;
    let existing = { SESSION.lock().await.clone() };
    if let Some(s) = existing {
        s.touch();
        if session_alive(&s).await {
            let mut tmp = Some(s.clone());
            if reap_dead_tabs(&mut tmp).await?
                && let Some(refreshed) = tmp
            {
                *SESSION.lock().await = Some(refreshed.clone());
                return Ok(refreshed);
            }
            return Ok(s);
        }
        log("browser.stale", json!({}));
        let old = {
            let mut g = SESSION.lock().await;
            if g.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &s)) {
                g.take()
            } else {
                None
            }
        };
        if let Some(dead) = old {
            kill_child(&dead);
        }
    }
    let s = launch().await?;
    *SESSION.lock().await = Some(s.clone());
    Ok(s)
}

/// 摘掉 CDP 已断的 tab（壳重启/浏览器进程死了就会这样），全死就连会话一起重建。
/// **读路径（panel_state / current_session）也必须调**：只挂在 ensure_session 上的话，
/// 面板一打开拿到的就是僵尸 tab 列表（title/url 全空），地址栏回车打到死连接上直接
/// 「CDP actor 已退出」——真机复现过。返回 true = 调用方手里的 guard 已 refreshes。
pub(crate) async fn reap_dead_tabs(
    guard: &mut Option<Arc<BrowserSession>>,
) -> Result<bool, String> {
    let Some(s) = guard.as_ref() else {
        return Ok(false);
    };
    let dead: Vec<String> = s
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|t| !t.cdp.is_alive())
        .map(|t| t.id.clone())
        .collect();
    if dead.is_empty() {
        return Ok(false);
    }
    for id in &dead {
        close_tab(s, id).await;
    }
    let empty = s.tabs.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
    if empty {
        log("browser.stale", json!({ "reason": "tabs-dead" }));
        if let Some(dead_session) = guard.take() {
            kill_child(&dead_session);
        }
        let s = launch().await?;
        *guard = Some(s);
        return Ok(true);
    }
    Ok(false)
}

/// 找出空闲超过 `timeout_secs` 的标签页 id，并返回（过期 id 列表, 剩余未过期标签数）。
pub(crate) fn expired_idle_tabs(tabs: &[Arc<WebTab>], timeout_secs: u64) -> (Vec<String>, usize) {
    let mut expired = Vec::new();
    let mut remaining = 0usize;
    for t in tabs {
        if t.idle_secs() > timeout_secs {
            expired.push(t.id.clone());
        } else {
            remaining += 1;
        }
    }
    (expired, remaining)
}

/// 空转收割 + 驻留巡检 + screencast 同步（5s 一拍）。
pub(crate) fn ensure_reaper() {
    REAPER.get_or_init(|| {
        // 任务 1：纯空闲回收计时器（5s 一拍），完全不走 sweep_session / 截图 / rAF CDP，
        // 确保任何卡加载页面都不可能拖延到点回收。
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP_INTERVAL).await;
                let session = {
                    let guard = SESSION.lock().await;
                    match guard.as_ref() {
                        Some(s) => s.clone(),
                        None => continue,
                    }
                };
                // 空闲回收由「通用 → 浏览器空闲回收」控制（缺省关）。开着时按真实交互
                // 计时：面板开着但一直没点/没输入，同样算空闲并回收（用户显式打开这个
                // 开关就是要这个行为）；渲染轮询不刷新活跃时间，见 panel_frame。
                let (reclaim, minutes) = crate::config::settings::shared_settings()
                    .and_then(|h| {
                        h.read().ok().map(|s| {
                            (
                                s.browser_idle_reclaim.unwrap_or(false),
                                s.browser_idle_reclaim_minutes.unwrap_or(10).clamp(1, 1440),
                            )
                        })
                    })
                    .unwrap_or((false, 10));
                // 按标签页独立计时回收：对话 B 刷新自己标签页时绝不延长对话 A 的回收时间，
                // 到点的标签页各自单独回收；只有所有标签页都已清空且超时才回收整个浏览器宿主。
                if reclaim {
                    let timeout_secs = minutes.saturating_mul(60);
                    let (expired, remaining) = {
                        let tabs = session.tabs.lock().unwrap_or_else(|e| e.into_inner());
                        expired_idle_tabs(&tabs, timeout_secs)
                    };
                    for id in &expired {
                        close_tab(&session, id).await;
                    }
                    if remaining == 0 && (!expired.is_empty() || session.idle_secs() > timeout_secs)
                    {
                        close_internal("idle").await;
                    }
                }
            }
        });
        // 任务 2：驻留巡检 + screencast / 显隐同步（加 12s 超时防卡死）。
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP_INTERVAL).await;
                let session = {
                    let guard = SESSION.lock().await;
                    match guard.as_ref() {
                        // 这里不能 touch：先刷新活跃时间再判 idle，idle 会永远≈0，
                        // 空闲回收永不触发（2026-12-01 审计）。真实交互在 command.rs 各自 touch。
                        Some(s) => s.clone(),
                        None => continue,
                    }
                };
                let _ =
                    tokio::time::timeout(Duration::from_secs(12), sweep_session(&session)).await;
            }
        });
    });
}

/// 驻留巡检：screencast 只服务「有客户端在轮询帧」的可见页；后台超时空闲且活跃页
/// 超限 → 挂起最久空闲者；shell 模式顺带同步壳里 webview 的显隐与矩形。
pub(crate) async fn sweep_session(session: &Arc<BrowserSession>) {
    let tabs = session
        .tabs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let visible = session.visible();
    let shell_tab = session.shell_tab();
    // screencast 同步：可见页 + 仍有客户端在轮询帧才开（壳里看的是真页面，不白编码；
    // 用户从普通浏览器开面板时轮询恢复，帧流自动跟上）
    let want_frames =
        now_ms().saturating_sub(session.last_frame_poll_ms.load(Ordering::Relaxed)) < 15_000;
    for t in &tabs {
        let on = visible.as_deref() == Some(t.id.as_str())
            && !t.suspended.load(Ordering::Relaxed)
            && want_frames;
        ensure_screencast(t, on).await;
    }
    // shell 显隐同步：只看变化的（壳没连时指令静默丢弃）。显隐只认壳客户端选的页
    // （shell_tab），screencast 才认任意客户端的可见页（visible）
    sync_shell_visibility(session, &tabs, &shell_tab).await;
    // 驻留淘汰：非 agent、非可见、空闲超限、未挂起；活跃数超 LIVE_TAB_LIMIT 才动手
    let live: Vec<&Arc<WebTab>> = tabs
        .iter()
        .filter(|t| !t.suspended.load(Ordering::Relaxed))
        .collect();
    if live.len() <= LIVE_TAB_LIMIT {
        return;
    }
    let mut victims: Vec<&Arc<WebTab>> = live
        .into_iter()
        .filter(|t| {
            !t.agent.load(Ordering::Relaxed)
                && visible.as_deref() != Some(t.id.as_str())
                && t.idle_secs() >= SUSPEND_IDLE.as_secs()
        })
        .collect();
    // 最久空闲者先淘汰
    victims.sort_by_key(|t| t.last_active_ms.load(Ordering::Relaxed));
    for t in victims {
        let still_live = session
            .tabs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|x| !x.suspended.load(Ordering::Relaxed))
            .count();
        if still_live <= LIVE_TAB_LIMIT {
            break;
        }
        suspend_tab(t).await;
    }
}

/// shell 模式同步壳里 webview 的显隐与矩形。**两道门控缺一不可**：
/// ① `panel_showing` + `shell_tab`——只有壳里那个客户端自己在看时才显示，且只显示它
///    选中的那一页。agent 工具的 new_tab/activate_tab 也会写 visible_tab（无头时代
///    那是驱动 screencast 用的，浏览器直开 5173 的第二个客户端也写它），但那不是"壳里
///    人在看"——不分开的话，那个客户端一开工就把壳的 webview 弹到聊天区上空/换页
///    （真机踩过）；
/// ② 矩形已知——面板还没同步过视口（首次打开/切页签的防抖窗口）时先藏着，
///    免得 webview 在错误位置闪一下。
/// 「⋯」菜单不走这里的显隐——它是壳里一个**透明置顶的独立 webview**（见 `shell::menu`），
/// 浮在下层内容 webview 之上，网页全程不动、不被遮也不被藏。
pub(crate) async fn sync_shell_visibility(
    session: &Arc<BrowserSession>,
    tabs: &[Arc<WebTab>],
    shell_tab: &Option<String>,
) {
    if session.mode != HostMode::Shell {
        return;
    }
    // 矩形合理性门槛：面板内容区永远在页签栏+工具栏下方（实测 y≈125——rp-tabs 44 +
    // web-tabbar 44 + toolbar 39），y<100 只可能是量早了/量错了元素——这种矩形下显示
    // webview 会把它盖到面板 chrome 上（用户看到的就是"右侧边栏没了、页面从窗口顶开始"，
    // 且被盖住的 chrome 点不到）。宁可先藏着等下一次同步，也不能错位显示。
    let rect_sane = session
        .last_rect
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map(|(_, y, w, h)| y >= 0 && w >= 200 && h >= 200)
        .unwrap_or(false);
    // 抑制中（前端有全屏弹层）：壳里 webview 是原生窗口浮在 DOM 之上，弹窗盖不住它
    //（2026-10-31 真机实测；ZCode 的网页画在 DOM 里所以弹窗能盖）。处理不是藏——
    // WebView2 隐藏即暂停渲染、帧流就断了——而是**移出屏幕外继续渲染**：弹窗底下
    // 前端走帧流（同无头模式），画面实时垫在弹窗下（对照 ZCode 观感）。
    // suppress 翻转时 set_shell_suppress 会清 shell_shown 强制走一遍重放置。
    // 可见性不再看焦点：窗口部分可见（侧并排）时页面照常渲染，跟 ZCode 一致；
    // 「看不见」（被前台窗口完全盖住/最小化）时不藏 webview 而是**冻结页面动画**——
    // 藏（IsVisible=false）会让切回前台时页面重新铺开，观感突兀（2026-11-09 用户反馈），
    // 冻结只是停住 rAF，窗口内容保持最后一帧，切回来无缝。见下 want_pause。
    let agent_shown = session.agent_tab_now().as_deref() == shell_tab.as_deref();
    let keep_for_agent = agent_shown && session.agent_active_recently(600_000);
    let want_label: Option<String> = if session.showing() && rect_sane {
        match shell_tab.as_deref() {
            Some(vid) => tabs
                .iter()
                .find(|t| t.id == vid)
                .and_then(|t| t.shell_label.clone()),
            None => None,
        }
    } else {
        None
    };
    // 冻结判定：窗口看不见（见 shell::window_visible）才冻；agent 正在操作的那一页
    // 不冻——自动化点完按钮要看到页面真的在响应（截图也依赖页面能出帧）。
    // 冻结状态挂在 tab 上（raf_paused_applied），只在翻转时发一次 CDP。
    let want_pause = !shell::window_visible() && want_label.is_some() && !keep_for_agent;
    if let Some(tab) = tabs
        .iter()
        .find(|t| t.shell_label.as_deref() == want_label.as_deref())
        && tab.raf_paused_applied.load(Ordering::Relaxed) != want_pause
    {
        set_raf_paused(tab, want_pause).await;
        tab.raf_paused_applied.store(want_pause, Ordering::Relaxed);
    }
    let cur = session
        .shell_shown
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let suppressed = session.shell_suppressed();
    let applied = *session
        .shell_suppress_applied
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // 显示中的页没变、抑制状态也没变：什么都不用发。帧轮询是 33ms 一次，
    // 每次调用都走一遍下面的隐藏/显示会把网页闪成频闪灯（2026-11-06 实测
    // 弹窗期间 3 秒 285 条壳指令）。
    if cur == want_label && suppressed == applied {
        return;
    }
    if cur == want_label {
        // 同一页只是换位置（弹窗让位/回位）：只改矩形与缩放，**不隐藏再显示**——
        // 隐藏/显示各闪一次，加上回位后的矩形变化就是「闪三下」的来源。
        if let (Some(label), Some(tab)) = (
            want_label.as_deref(),
            tabs.iter()
                .find(|t| t.shell_label.as_deref() == want_label.as_deref()),
        ) {
            let (x, y, w, h, zoom) = shell_rect_and_zoom_for(session, tab).await;
            if suppressed {
                // 屏幕外保活：visible 保持 true（IsVisible=false 会暂停渲染），
                // 只把 bounds 移出可视区；帧还出不出由前端实测兜底。
                shell::rect_with_zoom(label, -3100.0, y.max(130.0), w, h, zoom);
            } else {
                shell::rect_with_zoom(label, x, y, w, h, zoom);
            }
        }
        *session
            .shell_suppress_applied
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = suppressed;
        return;
    }
    if let Some(old) = cur.as_deref() {
        shell::visible(old, false);
    }
    if let (Some(label), Some(tab)) = (
        want_label.as_deref(),
        tabs.iter()
            .find(|t| t.shell_label.as_deref() == want_label.as_deref()),
    ) {
        // 先摆正矩形与缩放再显示，避免在错误位置/缩放闪一下
        let (x, y, w, h, zoom) = shell_rect_and_zoom_for(session, tab).await;
        if suppressed {
            // 屏幕外保活：visible 保持 true（IsVisible=false 会暂停渲染），只是 bounds
            // 移出父窗口可视区。帧还能不能出由前端实测兜底（不产帧就降级请求真藏）。
            shell::rect_with_zoom(label, -3100.0, y.max(130.0), w, h, zoom);
        } else {
            shell::rect_with_zoom(label, x, y, w, h, zoom);
        }
        shell::visible(label, true);
    }
    *session
        .shell_shown
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = want_label;
    *session
        .shell_suppress_applied
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = suppressed;
}

/// shell 模式下一个标签页该占的显示矩形与缩放系数：以面板最近一次上报的原始矩形 +
/// 当前视口模式（auto/desktop/tablet/mobile）实时算得。
pub(crate) async fn shell_rect_and_zoom_for(
    session: &Arc<BrowserSession>,
    tab: &WebTab,
) -> (f64, f64, f64, f64, f64) {
    let preset = session.viewport_preset();
    let last = *session.last_rect.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((x, y, w, h)) = last {
        let layout = compute_layout(x, y, w, h, preset);
        return (
            layout.display_x as f64,
            layout.display_y as f64,
            layout.display_w as f64,
            layout.display_h as f64,
            layout.zoom,
        );
    }
    let (w, h) = match *tab.viewport.lock().await {
        Some((w, h)) => (w as f64, h as f64),
        None => (1024.0, 768.0),
    };
    (0.0, 0.0, w, h, tab.viewport_zoom_now())
}

/// 挂起一个后台标签页：停 screencast → frozen（停 JS 定时器与渲染产出）。
pub(crate) async fn suspend_tab(tab: &Arc<WebTab>) {
    ensure_screencast(tab, false).await;
    if let Err(e) = tab
        .cdp
        .call("Page.setWebLifecycleState", json!({ "state": "frozen" }))
        .await
    {
        log("browser.suspend.fail", json!({ "id": tab.id, "err": e }));
        return;
    }
    tab.suspended.store(true, Ordering::Relaxed);
    log("browser.tab.suspend", json!({ "id": tab.id }));
}

/// 冻结/恢复页面动画（窗口被完全遮挡或最小化时省渲染）：调页面注入的
/// `__pawchSetRafPaused` 钩子停/续 rAF。不藏 webview——藏了切回前台时页面要
/// 重新铺开（2026-11-09 用户反馈观感突兀），冻结只是停住动画，最后一帧还在，
/// 切回来无缝；截图也照常（页面可见，captureScreenshot 不挂）。
/// 页面没注入钩子（无头模式/旧页）时调用无害（表达式短路）。
pub(crate) async fn set_raf_paused(tab: &Arc<WebTab>, paused: bool) {
    let expr = format!(
        "window.__pawchSetRafPaused && window.__pawchSetRafPaused({})",
        paused
    );
    if let Err(e) = tab
        .cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": expr, "returnByValue": true }),
        )
        .await
    {
        log(
            "browser.raf_pause.fail",
            json!({ "id": tab.id, "paused": paused, "err": e }),
        );
    }
}

/// 恢复一个被挂起的标签页：解冻 + 重放视口覆盖 + 补一刀 Page.enable。
pub(crate) async fn ensure_live(tab: &Arc<WebTab>) -> Result<(), String> {
    if !tab.suspended.swap(false, Ordering::Relaxed) {
        return Ok(());
    }
    tab.cdp
        .call("Page.setWebLifecycleState", json!({ "state": "active" }))
        .await?;
    let _ = tab.cdp.call("Page.enable", json!({})).await;
    let _ = tab.cdp.call("Runtime.enable", json!({})).await;
    let _ = tab.cdp.call("Network.enable", json!({})).await;
    let is_shell = tab.shell_label.is_some();
    let preset = tab.viewport_preset_now();
    if let Some((w, h)) = *tab.viewport.lock().await {
        let layout = ViewportLayout {
            preset,
            display_x: 0,
            display_y: 0,
            display_w: w,
            display_h: h,
            logical_w: w,
            logical_h: h,
            zoom: tab.viewport_zoom_now(),
        };
        let _ = apply_tab_emulation(tab, layout, is_shell, true).await;
    } else if preset != ViewportPreset::Auto {
        let layout = compute_layout(0, 0, VIEWPORT_W, VIEWPORT_H, preset);
        let _ = apply_tab_emulation(tab, layout, is_shell, true).await;
    }
    tab.touch();
    log("browser.tab.restore", json!({ "id": tab.id }));
    Ok(())
}

pub(crate) async fn close_internal(reason: &str) {
    let dead = SESSION.lock().await.take();
    if let Some(s) = dead {
        // shell 模式：壳里的 child webview 逐个关掉（没有进程可杀）
        if s.mode == HostMode::Shell {
            let tabs = s.tabs.lock().unwrap_or_else(|e| e.into_inner()).clone();
            for t in &tabs {
                if let Some(label) = t.shell_label.as_deref() {
                    shell::close(label);
                }
            }
            *s.shell_shown.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        kill_child(&s);
        log("browser.close", json!({ "reason": reason }));
    }
}

// —— 标签页事件任务（screencast 帧 / JS 弹窗）——

/// 每标签页一个事件任务：消费 CDP 事件广播。retired 后退出；actor 退出（WS 断）即退。
pub(crate) fn spawn_tab_events(tab: Arc<WebTab>) {
    tokio::spawn(async move {
        let mut rx = tab.cdp.subscribe_events();
        loop {
            if tab.retired.load(Ordering::Relaxed) {
                break;
            }
            // 2026-10-08 修：retired 原先只在循环顶检查，而 recv() 会永久 park——
            // 关标签页后事件任务 + 整个 WebTab（含最新帧、ref_selectors）一起泄漏，
            // 只有恰好再来一个 CDP 事件才退出（广播发送端被本任务自己持有的
            // Arc<WebTab> 保活，通道永不关闭）。改为带超时的 recv（broadcast 的
            // recv 是 cancel-safe）：超时即回循环顶复查 retired，最坏 500ms 后退出。
            match tokio::time::timeout(std::time::Duration::from_millis(500), rx.recv()).await {
                Ok(Ok((method, params))) => match method.as_str() {
                    "Page.screencastFrame" => {
                        if tab.screencast_on.load(Ordering::Relaxed)
                            && let Some(data) = params.get("data").and_then(Value::as_str)
                            && let Ok(bytes) =
                                base64::engine::general_purpose::STANDARD.decode(data)
                        {
                            *tab.frame.lock().await = Some(Frame { data: bytes });
                        }
                        // ack 必须回：不回 Chromium 会停止产帧
                        let _ = tab
                            .cdp
                            .call(
                                "Page.screencastFrameAck",
                                json!({ "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null) }),
                            )
                            .await;
                    }
                    "Page.javascriptDialogOpening" => {
                        let info = DialogInfo {
                            kind: params
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or("alert")
                                .to_string(),
                            message: params
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            default_prompt: params
                                .get("defaultPrompt")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        };
                        *tab.dialog.lock().await = Some(info);
                        log(
                            "browser.dialog",
                            json!({ "id": tab.id, "type": params.get("type") }),
                        );
                    }
                    "Page.javascriptDialogClosed" => {
                        *tab.dialog.lock().await = None;
                    }
                    // 页面导航（用户点链接、JS 跳转等不走 navigate_tab 的路径）会销毁
                    // 隔离世界 context——这里主动清缓存，下次求值自动重建
                    "Page.loadEventFired"
                    | "Page.frameNavigated"
                    | "Page.navigatedWithinDocument" => {
                        tab.cdp.invalidate_worlds();
                        // 壳里用户直接在原生网页上点链接/跳转不经服务端接口，session.touch 看不到；
                        // 仅主 frame 导航记到标签页活跃时间（忽略第三方/广告子 iframe 导航）。
                        let is_main_frame = params
                            .get("frame")
                            .and_then(|f| f.get("parentId"))
                            .is_none();
                        if method == "Page.frameNavigated" && is_main_frame {
                            tab.clear_errors().await;
                        }
                        if method == "Page.navigatedWithinDocument"
                            || (method == "Page.frameNavigated" && is_main_frame)
                        {
                            tab.touch();
                        }
                    }
                    "Runtime.exceptionThrown" => {
                        let details = params.get("exceptionDetails").unwrap_or(&Value::Null);
                        let desc = details
                            .get("exception")
                            .and_then(|e| e.get("description"))
                            .and_then(Value::as_str)
                            .or_else(|| details.get("text").and_then(Value::as_str))
                            .unwrap_or("Uncaught exception");
                        let url = details
                            .get("url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let line = details.get("lineNumber").and_then(Value::as_i64);
                        let summary = match line {
                            Some(l) if !url.is_empty() => {
                                format!("{} ({}:{})", truncate_str(desc, 220), url, l + 1)
                            }
                            _ => truncate_str(desc, 240),
                        };
                        tab.push_error(PageErrorEntry {
                            kind: "exception".into(),
                            summary,
                        })
                        .await;
                    }
                    "Runtime.consoleAPICalled"
                        if params.get("type").and_then(Value::as_str) == Some("error") =>
                    {
                        let msg = params
                            .get("args")
                            .and_then(Value::as_array)
                            .map(|args| {
                                args.iter()
                                    .filter_map(|a| {
                                        a.get("value")
                                            .and_then(|v| {
                                                v.as_str()
                                                    .map(str::to_string)
                                                    .or_else(|| Some(v.to_string()))
                                            })
                                            .or_else(|| {
                                                a.get("description")
                                                    .and_then(Value::as_str)
                                                    .map(str::to_string)
                                            })
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                            .unwrap_or_default();
                        if !msg.trim().is_empty() {
                            tab.push_error(PageErrorEntry {
                                kind: "console".into(),
                                summary: truncate_str(msg.trim(), 240),
                            })
                            .await;
                        }
                    }
                    "Network.responseReceived" => {
                        if let Some(resp) = params.get("response")
                            && let Some(status) = resp.get("status").and_then(Value::as_i64)
                            && status >= 400
                        {
                            let url = resp.get("url").and_then(Value::as_str).unwrap_or("");
                            let status_text =
                                resp.get("statusText").and_then(Value::as_str).unwrap_or("");
                            let summary = if status_text.is_empty() {
                                format!("HTTP {status} {}", truncate_str(url, 180))
                            } else {
                                format!("HTTP {status} {status_text} {}", truncate_str(url, 160))
                            };
                            tab.push_error(PageErrorEntry {
                                kind: "http".into(),
                                summary,
                            })
                            .await;
                        }
                    }
                    "Network.loadingFailed"
                        if params.get("canceled").and_then(Value::as_bool) != Some(true) =>
                    {
                        let err_text = params
                            .get("errorText")
                            .and_then(Value::as_str)
                            .unwrap_or("net::ERR_FAILED");
                        let kind_tag = params
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("Resource");
                        tab.push_error(PageErrorEntry {
                            kind: "network".into(),
                            summary: format!(
                                "{kind_tag} 加载失败: {}",
                                truncate_str(err_text, 180)
                            ),
                        })
                        .await;
                    }
                    _ => {}
                },
                // 帧消费慢导致丢中间帧：最新帧胜出，可接受；dialog 低频不受影响
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(_)) => break,
                // 超时（无事件到达）：回循环顶复查 retired，关掉的标签页有界退出
                Err(_) => continue,
            }
        }
    });
}

/// screencast 开关（幂等）：开=Page.startScreencast(jpeg q92)，关=Page.stopScreencast。
pub(crate) async fn ensure_screencast(tab: &Arc<WebTab>, on: bool) {
    if on {
        if tab.screencast_on.swap(true, Ordering::Relaxed) {
            return;
        }
        let r = tab
            .cdp
            .call(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 92, "everyNthFrame": 1 }),
            )
            .await;
        if r.is_err() {
            tab.screencast_on.store(false, Ordering::Relaxed);
        }
    } else if tab.screencast_on.swap(false, Ordering::Relaxed) {
        let _ = tab.cdp.call("Page.stopScreencast", json!({})).await;
    }
}

/// 页面标题与地址（两次轻量求值；隔离世界，页面篡改不了）。
pub(crate) async fn tab_title_url(tab: &WebTab) -> (String, String) {
    // 有 JS 弹窗时页面脚本全阻塞（隔离世界求值也跑不了）——别白等 10s 超时，
    // 标题/URL 留空，面板走弹窗条
    if tab.dialog.lock().await.is_some() {
        return (String::new(), String::new());
    }
    // 状态轮询每 2s 调一次：页面渲染线程卡住时不能白等 CDP 20s 超时（会叠满浏览器的 6 条并发连接，
    // 导致发消息等全部接口报 Failed to fetch）。这里加 1.2s 短超时，标题超时就直接跳过 URL。
    let probe_timeout = std::time::Duration::from_millis(1200);
    let title = match tokio::time::timeout(
        probe_timeout,
        tab.cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, "document.title"),
    )
    .await
    {
        Ok(Ok(v)) => v.as_str().map(str::to_string).unwrap_or_default(),
        Err(_) => return (String::new(), String::new()),
        Ok(Err(_)) => String::new(),
    };
    let url = match tokio::time::timeout(
        probe_timeout,
        tab.cdp
            .evaluate_in_isolated_world(ISOLATED_WORLD, "location.href"),
    )
    .await
    {
        Ok(Ok(v)) => v.as_str().map(str::to_string).unwrap_or_default(),
        _ => String::new(),
    };
    (title, url)
}

// —— DOM 快照（JS 注入，隔离世界）——
