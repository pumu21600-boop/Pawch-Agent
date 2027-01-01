//! Pawch Agent 桌面壳—— 窗口 + 托盘 + 服务保活 + **child webview 宿主**
//!
//! 设计（窄而刚 v1）：
//! - WebView 直接加载 http://127.0.0.1:5173（前端零改动，pawch-agent.exe 是唯一真源）；
//! - 启动时探测 5173，未起则 spawn `<repo>/target/release/pawch-agent.exe`（start.bat 内置化）；
//! - 托盘：左键显示/聚焦窗口，右键菜单（打开主窗口 / 退出壳）；
//! - 壳退出**不杀**服务（服务独立生命周期）；
//! - pawch-agent.exe 路径先找壳同级目录（安装版），再按开发机布局
//!   `<repo>/desktop/target/release/壳` → `<repo>/target/release/服务`。
//!
//! 内置浏览器改造：浏览器不再由服务另起一个无头 Edge 进程，而是**把网页变成
//! 壳窗口里的 child webview**（真页面、真交互、复用 App 自己的 WebView2 运行时）。
//! - 主窗口由 `WebviewWindowBuilder` 动态创建并带 `--remote-debugging-port`
//!   （见 `browser_args()`），child webview 带同一份 args 以复用同一环境——
//!   服务端据此用页面级 CDP 驱动这些 webview（快照/点击/输入/截图协议不变）。
//! - 壳**不决策**标签页生命周期：服务是唯一 owner，通过控制通道（读
//!   `<data_dir>/shell.ctl.port`，回退 9225，换行分隔 JSON）下发指令
//!   （`open`/`open_url`/`create`/`reset`/`close`/`rect`/`visible`/`devtools`/`menu`/`menu_close`/`hello`）；
//!   壳只负责执行（create 从控制线程发起——add_child 内部 run_on_main_thread +
//!   recv，主线程调用会死锁）。
//! - 单实例守卫：命名互斥体 `Local\Pawch-Agent-Shell`；两个壳会抢 CDP 端口与
//!   同一份 WebView2 数据目录，第二个壳会唤醒已有窗口后退出。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU16, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{
    LogicalPosition, LogicalSize, Manager, WebviewBuilder, WebviewUrl, WebviewWindowBuilder,
};
use tauri_runtime::ResizeDirection;

const DEFAULT_SERVICE_PORT: u16 = 5173;
/// 壳 WebView2 环境的默认 CDP 端口（被占时动态协商并写盘 shell.cdp.port + hello 上报）
const DEFAULT_CDP_PORT: u16 = 9223;
/// 服务端 webview 控制通道默认端口（优先读 <data_dir>/shell.ctl.port）
const DEFAULT_CTL_PORT: u16 = 9225;

const SERVER_PORT_FILE: &str = "server.port";
const SHELL_CTL_PORT_FILE: &str = "shell.ctl.port";
const SHELL_CDP_PORT_FILE: &str = "shell.cdp.port";

/// 当前生效的数据目录（启动最早期写入，供各后台线程读端口文件）
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
/// 当前探测/连接到的 Pawch HTTP 服务端口
static ACTIVE_SERVICE_PORT: AtomicU16 = AtomicU16::new(DEFAULT_SERVICE_PORT);
/// 当前壳 WebView2 实际使用的 CDP 端口
static ACTIVE_CDP_PORT: AtomicU16 = AtomicU16::new(DEFAULT_CDP_PORT);
/// 主窗口是否处于后台隐藏降内存态（避免关闭标签页后的脉冲把隐藏态改回 NORMAL）
static MAIN_IN_LOW_MEM: AtomicBool = AtomicBool::new(false);
/// 内存回收防抖代数：连续关标签页或新建标签页时取消旧的延迟回收任务
static RECLAIM_GEN: AtomicU64 = AtomicU64::new(0);
/// 前端主动触发内存回收的最小冷却时间戳（毫秒，防止频繁切会话抖动）
static LAST_FRONTEND_RECLAIM_MS: AtomicU64 = AtomicU64::new(0);

fn read_port_file(data_dir: &Path, filename: &str) -> Option<u16> {
    let text = std::fs::read_to_string(data_dir.join(filename)).ok()?;
    let p: u16 = text.trim().parse().ok()?;
    (p != 0).then_some(p)
}

fn write_port_file(data_dir: &Path, filename: &str, port: u16) {
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join(filename);
    let tmp = data_dir.join(format!("{filename}.tmp.{}", std::process::id()));
    if std::fs::write(&tmp, format!("{port}\n")).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(&path, format!("{port}\n"));
    }
}

/// 优先选用 `preferred` 端口；若已被占用则让 OS 分配空闲端口。
fn pick_preferred_or_free_port(preferred: u16) -> u16 {
    if preferred != 0 && TcpListener::bind(("127.0.0.1", preferred)).is_ok() {
        return preferred;
    }
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr().map(|a| a.port()))
        .unwrap_or(preferred)
}

fn active_service_port() -> u16 {
    let p = ACTIVE_SERVICE_PORT.load(Ordering::Relaxed);
    if p != 0 {
        p
    } else {
        DEFAULT_SERVICE_PORT
    }
}

fn active_cdp_port() -> u16 {
    let p = ACTIVE_CDP_PORT.load(Ordering::Relaxed);
    if p != 0 {
        p
    } else {
        DEFAULT_CDP_PORT
    }
}

fn active_ctl_port() -> u16 {
    DATA_DIR
        .get()
        .and_then(|d| read_port_file(d, SHELL_CTL_PORT_FILE))
        .unwrap_or(DEFAULT_CTL_PORT)
}

/// 主窗口与 child webview 共用的 browser args（环境已存在时 options 以首次创建为准，
/// child 带同一份是为防 WebView2 按 options 差异另起环境）。
fn browser_args() -> String {
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter,AutofillServerCommunication \
         --js-flags=--max-old-space-size=384 \
         --remote-debugging-port={} --remote-debugging-address=127.0.0.1",
        active_cdp_port()
    )
}
/// child webview 弹窗防护：阻止独立弹窗，但允许 http(s) 外链在当前标签页内跳转
const POPUP_GUARD_JS: &str = r#"(function () {
  window.open = function (u) {
    try {
      if (u && typeof u === 'string' && u !== 'about:blank') {
        var resolved = new URL(u, location.href);
        if (resolved.protocol === 'http:' || resolved.protocol === 'https:') {
          location.href = resolved.href;
        }
      }
    } catch (_) {}
    return null;
  };
})();"#;
/// 网页面板帧率封顶 60fps（2026-11-09）：child webview 默认跟着显示器刷新率跑，
/// 120Hz 屏上一个 three.js 动画实测 125fps，渲染开销翻倍。把 rAF 封在 60fps——
/// 普通网页无感，动画/游戏类降到 60 帧，CPU 省近一半。只注入网页面板的 webview，
/// 主界面与菜单不受影响。
///
/// 同一帧窗口内**批量派发**所有等待中的回调（不是每个回调各自节流）：
/// 页面里多个动画循环共用同一个 60fps 节奏，谁也饿不死谁；回调抛错照常上报
/// （setTimeout 重抛成未捕获异常），不影响同批其它回调。
/// cancelAnimationFrame 对未派发的 id 生效，已派发的按规范是 no-op。
/// 另暴露 `__pawchSetRafPaused(v)`：窗口被完全遮挡/最小化时服务端经 CDP 调它
/// 冻结页面动画（最后一帧留在屏上，切回来无缝），见 session.rs 的 set_raf_paused。
const RAF_LIMIT_JS: &str = r#"(function () {
  if (!window.requestAnimationFrame) return;
  var raf = window.requestAnimationFrame.bind(window);
  var FRAME = 1000 / 60;
  var last = 0;
  var nextId = 1;
  var pending = {};
  var cancelled = {};
  var running = false;
  // 窗口被完全遮挡/最小化时的冻结开关：服务端经 CDP 调用。停掉原生 rAF 循环
  // （pending 保留），恢复时接着跑——页面最后一帧留在屏上，切回来无缝。
  var paused = false;
  window.__pawchSetRafPaused = function (v) {
    paused = !!v;
    if (!paused && !running && Object.keys(pending).length) {
      running = true;
      raf(tick);
    }
  };

  function tick(t) {
    if (paused) { running = false; return; }
    if (t - last < FRAME - 1) { raf(tick); return; }
    last = t;
    var batch = pending;
    pending = {};
    for (var id in batch) {
      var slot = batch[id];
      if (cancelled[id]) { delete cancelled[id]; continue; }
      try { slot.cb(t); } catch (e) { setTimeout(function () { throw e; }, 0); }
    }
    // 本批结束：批内取消的 id 已处理完，清掉避免 map 无限增长（批外取消走 pending/无效）
    cancelled = {};
    if (Object.keys(pending).length) { raf(tick); }
    else { running = false; }
  }

  window.requestAnimationFrame = function (cb) {
    var id = nextId++;
    pending[id] = { cb: cb };
    if (!running) { running = true; raf(tick); }
    return id;
  };
  window.cancelAnimationFrame = function (id) {
    if (pending[id]) { delete pending[id]; return; }
    cancelled[id] = true;
  };
})();"#;
/// 网页面板滚动条跟随应用主题（浅色模式下深色页面/未声明
/// color-scheme 的页面把滚动条画成深色，跟浅色面板不搭）。首选色系（prefers-color-
/// scheme）跟着窗口主题走、窗口主题跟应用主题走，所以这里监听它切换即可：
/// 浅色 = 注入一套浅色滚动条样式（!important 压过页面自带的深色滚动条），
/// 深色 = 摘掉样式还页面本来面目。只在网页面板的 webview 注入，menu 弹层不注。
const SCROLLBAR_THEME_JS: &str = r#"(function () {
  var CSS = '::-webkit-scrollbar{width:14px !important;height:14px !important}'
    + '::-webkit-scrollbar-track{background:#efedea !important}'
    + '::-webkit-scrollbar-thumb{background:#c9c4bd !important;border-radius:7px !important;border:3px solid #efedea !important}'
    + '::-webkit-scrollbar-thumb:hover{background:#b3ada4 !important}'
    + '::-webkit-scrollbar-corner{background:#efedea !important}';
  var style = null;
  function apply() {
    var light = false;
    try { light = window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches; } catch (e) {}
    if (!light) {
      if (style) { style.parentNode && style.parentNode.removeChild(style); style = null; }
      return;
    }
    if (style) return;
    // 绝不能在 document 上 append：document_start 时 head/documentElement 还没建出来，
    // 挂到 document 上的 <style> 会成为文档根元素，解析器随后建不出 html/body——
    // 整页白屏（2026-11-08 真机实锤：file:// 页面全白，http 页碰巧没中）。
    // 没有可挂的父节点就等后续机会（readystatechange / DOMContentLoaded 一定会来）。
    var parent = document.head || document.documentElement;
    if (!parent) return;
    style = document.createElement('style');
    style.id = 'pawch-light-scrollbar';
    style.textContent = CSS;
    parent.appendChild(style);
  }
  apply();
  document.addEventListener('DOMContentLoaded', apply);
  document.addEventListener('readystatechange', apply);
  try {
    window.matchMedia('(prefers-color-scheme: light)').addEventListener('change', apply);
  } catch (e) {
    try { window.matchMedia('(prefers-color-scheme: light)').addListener(apply); } catch (e2) {}
  }
})();"#;
/// 主 webview 的身份标记：给本壳窗口里所有 `/api/browser/*` 请求打上
/// `X-Agent-Client: shell`。服务端据此分辨「壳里那个客户端」和「用户在普通浏览器里
/// 开的第二个客户端」——浏览器客户端量的 x/y 是它自己窗口的坐标，不认出来的话会被
/// 当成壳窗口坐标去挪壳里的 child webview，页面整体漂到错误位置（真机实测「界面卡位」）。
/// **为什么走壳注入而不是前端字段**：前端可以只升级壳这一个页面，用户在浏览器里开着的
/// 那个页面还是旧版、不带标记，靠它自觉申报是拦不住的；壳注入对任何版本的前端都生效。
/// 幂等（页面刷新后重新 eval 一次即可，故按周期补打）。
const SHELL_CLIENT_JS: &str = r#"(function () {
  if (window.__agentShellClient) return;
  window.__agentShellClient = true;
  var hit = function (u) { try { return String(u).indexOf('/api/browser/') >= 0; } catch (e) { return false; } };
  var of = window.fetch;
  if (of) {
    window.fetch = function (u, o) {
      try {
        if (hit(u)) {
          o = o || {};
          var h = o.headers;
          if (h && typeof h.set === 'function') h.set('X-Agent-Client', 'shell');
          else o.headers = Object.assign({}, h, { 'X-Agent-Client': 'shell' });
        }
      } catch (e) {}
      return of.apply(this, arguments);
    };
  }
  var oo = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (m, u) {
    this.__agentApi = hit(u);
    return oo.apply(this, arguments);
  };
  var os = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function () {
    try { if (this.__agentApi) this.setRequestHeader('X-Agent-Client', 'shell'); } catch (e) {}
    return os.apply(this, arguments);
  };
})();"#;
/// 「⋯」菜单浮层的 webview label（与 src/browser/shell.rs 的 MENU_LABEL 一致）
const MENU_LABEL: &str = "wv-menu";

/// 窗口控制 API 注入（无边框窗：原生黑条撤掉，─/▢/✕ 做进内容行）。
/// 与 SHELL_CLIENT_JS 同一周期补打机制——前端不依赖 npm 包，壳注入即用；
/// 浏览器里打开的第二个客户端没有这个 API，前端据此隐藏窗口按钮（不显示按了没反应的按钮）。
const WIN_CTRL_JS: &str = r#"(function () {
  if (window.agentWinApi) return;
  var inv = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;
  if (!inv) return;
  try {
    window.agentWinApi = {
      minimize: function () { return inv('win_minimize', {}); },
      toggleMax: function () { return inv('win_toggle_maximize', {}); },
      hide: function () { return inv('win_hide', {}); },
      startResize: function (dir) { return inv('win_start_resize', { dir: dir }); },
      isMaximized: function () { return inv('win_is_maximized', {}); },
      openExternal: function (url) { return inv('open_external', { url: url }); },
      reclaimMemory: function () { return inv('reclaim_webview_memory', {}); },
      setWebRect: function (label, x, y, w, h, zoom) {
        var args = { label: label, x: x, y: y, w: w, h: h };
        if (typeof zoom === 'number' && isFinite(zoom)) args.zoom = zoom;
        return inv('set_web_rect', args);
      }
    };
    window.dispatchEvent(new Event('agentwinready'));
  } catch (e) {}
})();"#;

#[tauri::command]
fn win_minimize(win: tauri::Window) {
    // 见 win_toggle_maximize 注释：防止唤醒后 tao 内部 VISIBLE=false 导致最小化误触发 SW_HIDE
    let _ = win.show();
    let r = win.minimize();
    slog(&format!("win_minimize: result={:?}", r));
}

#[tauri::command]
fn win_toggle_maximize(win: tauri::Window) {
    // 2026-12-26 根因修复（一点最大化窗口就消失）：
    // 点 X 藏到托盘会清掉 tao 内部的 WindowFlags::VISIBLE；随后第二实例/open-app.ps1
    // 经原始 Win32 ShowWindow 唤醒窗口时不会同步 tao 内部标志，导致下一次调用
    // win.maximize() 时 tao::WindowState::apply_diff 读到陈旧的 !VISIBLE 直接执行 SW_HIDE。
    // 注意：不能用 !win.is_visible() 当守卫——tao::Window::is_visible() 查的是 Win32
    // IsWindowVisible（唤醒后已为 true），必须无条件调 win.show() 同步 tao 内部标志；
    // 当标志本来就是 VISIBLE 时，tao::apply_diff diff 为空直接返回，无任何副作用。
    let _ = win.show();
    let was_max = win.is_maximized().unwrap_or(false);
    let r = if was_max {
        win.unmaximize()
    } else {
        win.maximize()
    };
    slog(&format!(
        "win_toggle_maximize: label={} was_max={} size={:?} result={:?}",
        win.label(),
        was_max,
        win.outer_size().map(|s| (s.width, s.height)).ok(),
        r
    ));
}

/// 关闭 = 藏到托盘（与 CloseRequested 的处理同一语义：壳是 webview 宿主，一销毁
/// 浏览器宿主连同 CDP 端口一起没；服务独立生命周期，退出壳不动服务）。
#[tauri::command]
fn win_hide(win: tauri::Window) {
    let r = win.hide();
    slog(&format!("win_hide: result={:?}", r));
}

/// 当前是否最大化（前端据此把按钮切成还原图标）
#[tauri::command]
fn win_is_maximized(win: tauri::Window) -> bool {
    let m = win.is_maximized().unwrap_or(false);
    slog(&format!("win_is_maximized: {m}"));
    m
}

/// 用系统默认浏览器打开 http(s) 链接。webview 自己的新窗口被 `on_new_window` 拒绝，
/// 页面里的外链统一走这里（explorer 转发，URL 里的 & 不会被 cmd 吃掉）。
#[tauri::command]
fn open_external(url: String) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        slog(&format!("open_external: rejected scheme: {url}"));
        return;
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let r = std::process::Command::new("explorer")
        .arg(&url)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    slog(&format!("open_external: {url} -> {:?}", r.map(|_| ())));
}

/// 设置内置浏览器 child webview 的逻辑坐标、尺寸与可选缩放系数。
#[tauri::command]
fn set_web_rect(
    host: tauri::State<'_, WebviewHost>,
    label: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    zoom: Option<f64>,
) {
    let offscreen = x == -4000.0 && y == -4000.0;
    if label.is_empty() || !(w >= 200.0 && h >= 200.0 && (offscreen || (x >= 0.0 && y >= 0.0))) {
        return;
    }
    if let Some(wv) = host.get(&label) {
        let rect = tauri::Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(w, h).into(),
        };
        let _ = wv.set_bounds(rect);
        if let Some(z) = zoom {
            if z.is_finite() {
                let _ = wv.set_zoom(z.clamp(0.25, 3.0));
            }
        }
    }
}

/// 无边框窗边缘拉伸（Windows 没有原生 resize 边框，边缘热区按下时从这里起拖）。
#[tauri::command]
fn win_start_resize(win: tauri::Window, dir: String) {
    use ResizeDirection::*;
    let d = match dir.as_str() {
        "East" => East,
        "West" => West,
        "North" => North,
        "South" => South,
        "NorthEast" => NorthEast,
        "NorthWest" => NorthWest,
        "SouthEast" => SouthEast,
        "SouthWest" => SouthWest,
        _ => return,
    };
    let _ = win.start_resize_dragging(d);
}

/// 前端在长任务结束空闲、切换会话或卸载重型 HTML 实时预览后调用：
/// 复用 WebView2 `MemoryUsageTargetLevel = LOW -> NORMAL` 脉冲 + 工作集裁剪，
/// 促使渲染进程与 GPU 进程把闲置缓存页及时归还给系统（带 4 秒冷却防抖）。
#[tauri::command]
fn reclaim_webview_memory(app: tauri::AppHandle) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST_FRONTEND_RECLAIM_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(prev) < 4_000 {
        return;
    }
    if LAST_FRONTEND_RECLAIM_MS
        .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    slog("reclaim_webview_memory: requested by frontend");
    schedule_webview_memory_reclaim(&app);
}

/// 服务 exe 路径：先看壳**同级目录**（安装器把两个 exe 放在一起，安装版走这条），
/// 再按开发机布局 `<repo>/desktop/target/release/壳` → `<repo>/target/release/服务`。
///
/// 2026-11-02 安装实测修：原实现只认仓库布局（ancestors 第 4 个 + target/release），
/// 装到 `%LOCALAPPDATA%\Programs\Pawch Agent` 或 D 盘任意目录时 ancestors 根本没有
/// 第 4 个，回落到相对路径 `target/release/pawch-agent.exe` → 找不到服务、壳拉不起
/// 后端，窗口只能报 127.0.0.1 拒绝连接。
fn service_exe_for(exe: &Path) -> PathBuf {
    if let Some(dir) = exe.parent() {
        let p = dir.join("pawch-agent.exe");
        if p.is_file() {
            return p;
        }
    }
    // 开发布局：<repo>/desktop/target/release/<壳>
    let mut it = exe.ancestors();
    it.next(); // 壳 exe 本身
    let release = it.next().and_then(|p| p.file_name());
    let target = it.next().and_then(|p| p.file_name());
    let desktop = it.next().and_then(|p| p.file_name());
    let is_dev = release == Some(std::ffi::OsStr::new("release"))
        && target == Some(std::ffi::OsStr::new("target"))
        && desktop == Some(std::ffi::OsStr::new("desktop"));
    if is_dev {
        if let Some(repo) = exe.ancestors().nth(4) {
            return repo.join("target").join("release").join("pawch-agent.exe");
        }
    }
    // 兜底：同级（安装版语义；服务缺失时报这个路径更贴近实际安装位置）
    exe.parent()
        .map(|d| d.join("pawch-agent.exe"))
        .unwrap_or_else(|| PathBuf::from("pawch-agent.exe"))
}

fn service_exe() -> PathBuf {
    std::env::current_exe()
        .map(|e| service_exe_for(&e))
        .unwrap_or_else(|_| PathBuf::from("pawch-agent.exe"))
}

/// 发极轻量 GET /api/health 确认目标端口上是 Pawch Agent（而非 Vite 等其它本地服务）。
fn probe_pawch_health(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let req =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut raw_buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while raw_buf.len() < 4096 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let take = n.min(4096 - raw_buf.len());
                raw_buf.extend_from_slice(&chunk[..take]);
                if raw_buf.windows(4).any(|w| w == b"\r\n\r\n") && raw_buf.len() >= 16 {
                    // May already have body; read once more or check if complete
                }
            }
            Err(_) => break,
        }
    }
    if raw_buf.is_empty() {
        return false;
    }
    let raw = String::from_utf8_lossy(&raw_buf);
    let Some(status) = raw.lines().next() else {
        return false;
    };
    if !status.contains(" 200 ") && !status.ends_with(" 200") {
        return false;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("\nx-pawch-agent: 1") || lower.contains("\r\nx-pawch-agent: 1") {
        return true;
    }
    if let Some((_, body)) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
    {
        return body.trim() == "ok";
    }
    false
}

/// 探测运行中的 Pawch 服务端口：优先 <data_dir>/server.port，再查当前记录端口与默认 5173。
fn discover_running_service_port() -> Option<u16> {
    let mut candidates = Vec::with_capacity(3);
    if let Some(p) = DATA_DIR
        .get()
        .and_then(|d| read_port_file(d, SERVER_PORT_FILE))
    {
        candidates.push(p);
    }
    let cur = active_service_port();
    if !candidates.contains(&cur) {
        candidates.push(cur);
    }
    if !candidates.contains(&DEFAULT_SERVICE_PORT) {
        candidates.push(DEFAULT_SERVICE_PORT);
    }
    for p in candidates {
        if probe_pawch_health(p) {
            ACTIVE_SERVICE_PORT.store(p, Ordering::Relaxed);
            return Some(p);
        }
    }
    None
}

fn service_alive() -> bool {
    discover_running_service_port().is_some()
}

/// 探测服务，未起则后台拉起（CREATE_NO_WINDOW，不随壳退出）。
fn ensure_service() -> Option<u32> {
    if service_alive() {
        println!("[desktop] 服务已在运行");
        return None;
    }
    let exe = service_exe();
    if !exe.exists() {
        eprintln!(
            "[desktop] 服务未运行且未找到 {}（先在项目根 cargo build --release）",
            exe.display()
        );
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = match Command::new(&exe)
            // 2026-10-24 修：必须带 --minimized（后台子进程入口，隐藏控制台直接跑服务）。
            // 不带参数会落进「双击」语义——再 spawn 一个分离的 --minimized 子进程后还
            // 打开一次系统默认浏览器（冷启动壳会平白弹个浏览器窗口到用户脸上）。
            .arg("--minimized")
            // 2026-10-08 修：cwd 固定到 exe 所在目录（target/release），与服务自身
            // spawn_detached 的 current_dir(exe.parent()) 一致——原来多跳一级到
            // target/，两个拉起面的工作目录语义分叉（app_root 按 exe 路径兜住了主要
            // 资源，但任何显式读 cwd 的路径会拿错地方）。
            .current_dir(exe.parent().unwrap_or(Path::new(".")))
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
        {
            Ok(child) => {
                println!("[desktop] 已拉起服务 pid={}", child.id());
                Some(child.id())
            }
            Err(e) => {
                eprintln!("[desktop] 拉起服务失败: {e}");
                None
            }
        };
        // 2026-10-27 修：spawn 成功 ≠ 5173 已监听。原来立刻建窗口，webview 在服务
        // 起来之前加载 → 白屏/空会话，看起来像历史与执行轨迹全丢。这里最多等 20s，
        // 端口可连再开窗；超时也开（前端还有 waitForService/重试兜底）。
        if pid.is_some() {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while std::time::Instant::now() < deadline {
                if service_alive() {
                    println!("[desktop] 服务已就绪");
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if !service_alive() {
                eprintln!("[desktop] 服务 20 秒内未就绪，仍打开窗口（前端会提示重试）");
            }
        }
        pid
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 壳日志（release 下无控制台，写文件兜底；只记 webview 宿主的诊断信息）。
fn slog(msg: &str) {
    let path = std::env::temp_dir().join("pawch-agent-shell.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{now}] {msg}");
    }
}

/// tauri/wry 内部错误（如 CreateWebview 失败）默认走 log::error! 且无 logger=直接蒸发；
/// 接进 slog（2026-10-24 排查 child webview 静默失败时实测：add_child 的 Ok 只代表
/// 「已投递」，真失败在事件循环里只 log 一声，不装 logger 永远看不见）。
struct SlogLogger;
impl log::Log for SlogLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            slog(&format!("[tauri:{}] {}", record.level(), record.args()));
        }
    }
    fn flush(&self) {}
}

fn install_logger() {
    let _ = log::set_boxed_logger(Box::new(SlogLogger));
    log::set_max_level(log::LevelFilter::Warn);
}

/// 主窗口句柄（setup 时登记）：托盘与「第二个壳」路径靠它把已有窗口顶到前面。
static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();
/// 主界面 WebView 的容器 HWND（setup 时登记，永不清理）。
static MAIN_WEBVIEW_HWND: AtomicIsize = AtomicIsize::new(0);

/// 枚举主窗口下所有直接的 `WRY_WEBVIEW` 子窗口句柄。
fn list_wry_webview_children(main_hwnd: isize) -> Vec<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, GetParent};
    struct Ctx {
        parent: isize,
        out: Vec<isize>,
    }
    unsafe extern "system" fn cb(hwnd: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        if GetParent(hwnd) != ctx.parent {
            return 1;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
        if n > 0 && String::from_utf16_lossy(&cls[..n as usize]) == "WRY_WEBVIEW" {
            ctx.out.push(hwnd);
        }
        1
    }
    let mut ctx = Ctx {
        parent: main_hwnd,
        out: Vec::new(),
    };
    unsafe {
        EnumChildWindows(main_hwnd, Some(cb), &mut ctx as *mut Ctx as isize);
    }
    ctx.out
}

/// 清理残留的空 `WRY_WEBVIEW` 容器 HWND（必须在主线程调用）。
///
/// 根因（2026-12-10 真机尸检）：wry `new_in_hwnd` 先建 `WS_VISIBLE | HWND_TOP` 的
/// `WRY_WEBVIEW` 容器子窗（`hbrBackground = NULL`，肉眼完全不可见），再建 WebView2
/// controller；若后续任一步失败（例如主窗最小化时 `MoveFocus` 报 `0x80070057`），
/// wry 直接 `?` 返回而未 `DestroyWindow(hwnd)`，留下透明置顶的死容器窗拦截主界面
/// 点击，导致「界面大部分按钮点不了」。正常存活的 WebView2 容器必有子窗
/// (`Chrome_WidgetWin_0`)；无子窗且非主界面容器的即死残留，直接销毁。
fn cleanup_orphan_webview_hwnds_on_main(main_hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetWindow, GW_CHILD};
    let main_wv = MAIN_WEBVIEW_HWND.load(Ordering::Relaxed);
    for child in list_wry_webview_children(main_hwnd) {
        if child == main_wv {
            continue;
        }
        let has_inner = unsafe { GetWindow(child, GW_CHILD) } != 0;
        if !has_inner {
            let ok = unsafe { DestroyWindow(child) } != 0;
            slog(&format!(
                "cleanup_orphan_webview: hwnd={child} destroyed={ok}"
            ));
        }
    }
}

/// 投递到主线程执行空容器清理（FIFO 排在已投递的 `CreateWebview` 之后）。
fn schedule_orphan_cleanup(app: &tauri::AppHandle) {
    let Some(win) = app.get_window("main") else {
        return;
    };
    let Ok(hwnd) = win.hwnd() else { return };
    let main_hwnd = hwnd.0 as isize;
    let _ = app.run_on_main_thread(move || {
        cleanup_orphan_webview_hwnds_on_main(main_hwnd);
    });
}

/// 后台/隐藏时切换主 WebView2 内存目标级别：LOW 触发 V8 堆与图片/合成缓存回收，
/// 恢复可见时切回 NORMAL，不销毁页面状态也不影响内置浏览器标签页。
fn set_main_webview_low_memory(app: &tauri::AppHandle, low: bool) {
    let app_h = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(w) = app_h.get_webview_window("main") else {
            return;
        };
        let _ = w.with_webview(move |wv| {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            };
            use windows::core::Interface;
            unsafe {
                let ctrl = wv.controller();
                let Ok(core) = ctrl.CoreWebView2() else {
                    return;
                };
                let Ok(core19) = core.cast::<ICoreWebView2_19>() else {
                    return;
                };
                let level = if low {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                };
                let _ = core19.SetMemoryUsageTargetLevel(level);
            }
        });
    });
}

/// 裁剪当前壳进程后代中所有 `msedgewebview2.exe` 进程的工作集，
/// 促使 Windows 立即回收已关闭网页残留的 GPU/渲染物理内存页。
fn trim_child_webview2_working_sets() -> usize {
    use std::collections::HashSet;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA};

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return 0;
    }

    let mut entries: Vec<(u32, u32, String)> = Vec::new();
    let mut pe: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            let len = pe
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(pe.szExeFile.len());
            let name = String::from_utf16_lossy(&pe.szExeFile[..len]).to_ascii_lowercase();
            entries.push((pe.th32ProcessID, pe.th32ParentProcessID, name));
            if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };

    let mut tree: HashSet<u32> = HashSet::new();
    tree.insert(std::process::id());
    loop {
        let mut added = false;
        for &(pid, ppid, _) in &entries {
            if tree.contains(&ppid) && tree.insert(pid) {
                added = true;
            }
        }
        if !added {
            break;
        }
    }

    let mut trimmed = 0usize;
    for (pid, _, name) in entries {
        if pid != std::process::id() && tree.contains(&pid) && name == "msedgewebview2.exe" {
            let h = unsafe { OpenProcess(PROCESS_SET_QUOTA, 0, pid) };
            if h != 0 {
                // dwMinimumWorkingSetSize = -1, dwMaximumWorkingSetSize = -1 即 EmptyWorkingSet 语义
                if unsafe { SetProcessWorkingSetSizeEx(h, usize::MAX, usize::MAX, 0) } != 0 {
                    trimmed += 1;
                }
                unsafe { CloseHandle(h) };
            }
        }
    }
    trimmed
}

/// 关闭内置网页标签页后立即触发一次 WebView2 内存回收：
/// 1) 若主窗口当前在前台，短暂脉冲 `MemoryUsageTargetLevel = LOW` 后恢复 `NORMAL`，
///    促使 WebView2 内部主动释放 GPU 纹理/Skia/V8 闲置缓存；
/// 2) 两次裁剪子进程 `msedgewebview2.exe` 工作集，避免 GPU 进程长期占着数百 MB 物理内存。
fn schedule_webview_memory_reclaim(app: &tauri::AppHandle) {
    let gen = RECLAIM_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let app_h = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        if RECLAIM_GEN.load(Ordering::Relaxed) != gen {
            return;
        }
        if !MAIN_IN_LOW_MEM.load(Ordering::Relaxed) {
            set_main_webview_low_memory(&app_h, true);
            thread::sleep(Duration::from_millis(300));
            if RECLAIM_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            if !MAIN_IN_LOW_MEM.load(Ordering::Relaxed) {
                set_main_webview_low_memory(&app_h, false);
            }
        }
        if RECLAIM_GEN.load(Ordering::Relaxed) != gen {
            return;
        }
        let n1 = trim_child_webview2_working_sets();
        slog(&format!(
            "memory reclaim(pass1): trimmed {n1} webview2 processes"
        ));
        thread::sleep(Duration::from_millis(800));
        if RECLAIM_GEN.load(Ordering::Relaxed) != gen {
            return;
        }
        let n2 = trim_child_webview2_working_sets();
        slog(&format!(
            "memory reclaim(pass2): trimmed {n2} webview2 processes"
        ));
    });
}

/// 显示并聚焦主窗口（托盘左键/菜单「打开主窗口」共用）。
fn show_main_window() {
    let Some(app) = APP_HANDLE.get() else { return };
    RECLAIM_GEN.fetch_add(1, Ordering::Relaxed);
    MAIN_IN_LOW_MEM.store(false, Ordering::Relaxed);
    set_main_webview_low_memory(app, false);
    match app.get_webview_window("main") {
        Some(w) => {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        // 窗口对象不在（被销毁/尚未建好）：静默返回 = 用户点托盘毫无反应
        // （2026-11-08 偶发实锤，疑似强杀壳的幽灵托盘图标+窗口销毁的组合）。
        // 留一行日志，下次复发有迹可查。
        None => slog("托盘打开：主窗口对象不在（已销毁或尚未建好）"),
    }
}

/// 壳自持文件清理：退出时删 %TEMP% 的旧单实例 lock（兼容清理）、诊断 log 与 `shell.cdp.port`。
/// 只在「自己持有守卫」的退出路径调（托盘退出/服务守护退出/main 末尾）。
fn cleanup_shell_files() {
    let _ = std::fs::remove_file(std::env::temp_dir().join("pawch-agent-shell.lock"));
    let _ = std::fs::remove_file(std::env::temp_dir().join("pawch-agent-shell.log"));
    if let Some(d) = DATA_DIR.get() {
        let _ = std::fs::remove_file(d.join(SHELL_CDP_PORT_FILE));
    }
}

/// 单实例守卫：命名互斥体 `Local\Pawch-Agent-Shell`，进程退出由内核自动释放。
/// 返回的句柄必须保活到进程结束（handle 关掉互斥体就没了）。
fn instance_guard() -> Option<isize> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Local\\Pawch-Agent-Shell\0".encode_utf16().collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle == 0 {
        slog("单实例互斥体创建失败，本次无守卫启动");
        return None;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // 已有壳在跑：把它的主窗口顶到前台。它可能刚启动、窗口还没建好，最多等 3 秒。
        for _ in 0..15 {
            if let Some(win) = find_main_window() {
                force_foreground(win);
                slog("另一个 Pawch Agent 壳已在运行，已把它的主窗口顶到前台，本实例退出");
                println!("[desktop] 另一个 Pawch Agent 壳已在运行（已把窗口顶到前台）");
                std::process::exit(0);
            }
            thread::sleep(Duration::from_millis(200));
        }
        // 锁被占但找不到窗口：宁可退出也不并列第二个实例——两个壳抢 9223/WebView2
        // 数据目录会把两边的 webview 都搞坏。
        slog("另一个壳占用着单实例锁但找不到它的窗口，本实例退出");
        std::process::exit(0);
    }
    Some(handle)
}

/// 查找本机已在运行的壳主窗口（Tauri 默认类名 + tauri.conf.json 里的窗口标题）。
fn find_main_window() -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class: Vec<u16> = "Tauri Window\0".encode_utf16().collect();
    let title: Vec<u16> = "Pawch Agent\0".encode_utf16().collect();
    let h = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
    if h == 0 {
        None
    } else {
        Some(h)
    }
}

/// 把窗口强制顶到前台。从 explorer/终端拉起的进程没有前台权限，单纯
/// `ShowWindow + SetForegroundWindow` 会被 Windows 拒绝——窗口留在全屏编辑器
/// 后面，用户看到的就是「说打开了但一直没有窗口」（2026-12-08 真机实锤：截图
/// 证明窗口 visible=true 且尺寸正常，只是被最大化的 ZCode 完全挡住）。
/// AttachThreadInput 临时借用当前前台线程的输入状态再置前。
fn force_foreground(hwnd: isize) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsZoomed,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOWMAXIMIZED,
    };
    unsafe {
        let fg = GetForegroundWindow();
        let fg_thread = if fg != 0 {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let me = GetCurrentThreadId();
        let attached =
            fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
        // 原本处于最大化态时用 SW_SHOWMAXIMIZED，避免唤醒顺手把最大化窗口还原成小窗
        let cmd = if IsZoomed(hwnd) != 0 {
            SW_SHOWMAXIMIZED
        } else {
            SW_RESTORE
        };
        ShowWindow(hwnd, cmd);
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        if attached {
            AttachThreadInput(me, fg_thread, 0);
        }
    }
}

/// child webview 注册表（label → webview 句柄）。
#[derive(Default)]
struct WebviewHost {
    tabs: Mutex<HashMap<String, tauri::Webview<tauri::Wry>>>,
}

impl WebviewHost {
    fn get(&self, label: &str) -> Option<tauri::Webview<tauri::Wry>> {
        self.tabs.lock().ok()?.get(label).cloned()
    }
    fn insert(&self, label: String, wv: tauri::Webview<tauri::Wry>) {
        if let Ok(mut t) = self.tabs.lock() {
            t.insert(label, wv);
        }
    }
    fn remove(&self, label: &str) -> Option<tauri::Webview<tauri::Wry>> {
        self.tabs.lock().ok()?.remove(label)
    }
}

/// 控制通道的上行写端（壳 → 服务）；未连接时 None，指令静默丢弃。
/// 目前只上行 focus（窗口前后台切换），见 `notify_focus`。
static CTL_WRITER: Mutex<Option<TcpStream>> = Mutex::new(None);
/// 焦点事件序号：失焦延迟发送期间又来了新事件（快速 Alt-Tab/文件对话框）就不发旧的。
static FOCUS_TICK: AtomicU64 = AtomicU64::new(0);

fn ctl_send(line: &str) {
    match CTL_WRITER.lock() {
        Ok(mut g) => match g.as_mut() {
            Some(w) => {
                if let Err(e) = w.write_all(line.as_bytes()).and_then(|_| w.flush()) {
                    slog(&format!("ctl_send 失败: {e}"));
                }
            }
            None => slog("ctl_send：控制通道未连接"),
        },
        Err(e) => slog(&format!("ctl_send 锁中毒: {e}")),
    }
}

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;

/// 主窗口在屏幕上是否真的「看得见」：未最小化、窗口没被藏、且**没有被更高层的
/// 可见窗口完全盖住**。部分可见（侧并排）就算看得见——页面照常渲染，跟 ZCode 一致；
/// 完全盖住才算看不见（冻结页面动画）。
///
/// 近似 Chromium 的遮挡检测。第一版只看前台窗口的矩形：任务管理器这类小窗在
/// 前台时，Pawch 明明被别的窗口盖死却被判成「看得见」，页面在屏幕外照常渲染
/// （真机 2026-11-09：放背面 CPU 19.6%）。改为按 Z 序枚举：只统计排在我们前面的
/// 可见顶层窗口（跳过最小化/工具窗/穿透窗/cloaked 的 UWP），矩形并集完全覆盖
/// 主窗口才算「看不见」。
fn main_window_on_screen(main: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindowVisible};
    if unsafe { IsIconic(main as _) } != 0 {
        return false;
    }
    if unsafe { IsWindowVisible(main as _) } == 0 {
        return false;
    }
    let mut ctx = OcclusionCtx {
        main,
        rects: Vec::new(),
        reached_self: false,
    };
    unsafe {
        EnumWindows(
            Some(collect_windows_above),
            &mut ctx as *mut OcclusionCtx as isize,
        )
    };
    // 没枚举到自己的窗口（桌面异常）：按可见处理，宁可白渲染也不误冻
    if !ctx.reached_self {
        return true;
    }
    let mut mr = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(main as _, &mut mr) } == 0 {
        return true;
    }
    !rects_fully_cover(&mr, &ctx.rects)
}

struct OcclusionCtx {
    main: isize,
    /// 排在主窗口前面的可见窗口矩形（Z 序从上往下，到主窗口为止）
    rects: Vec<RECT>,
    reached_self: bool,
}

/// EnumWindows 回调：按 Z 序收集排在我们前面的可见窗口；遇到主窗口即停。
unsafe extern "system" fn collect_windows_above(hwnd: isize, lparam: isize) -> i32 {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
    };
    let ctx = &mut *(lparam as *mut OcclusionCtx);
    if hwnd == ctx.main {
        ctx.reached_self = true;
        return 0; // 0 = 停止枚举
    }
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        return 1;
    }
    // 工具窗/穿透窗不挡视线；cloaked 的 UWP 窗口在屏幕上没有实际内容
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW) != 0 {
        return 1;
    }
    let mut cloaked: u32 = 0;
    let code = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        &mut cloaked as *mut u32 as *mut core::ffi::c_void,
        std::mem::size_of::<u32>() as u32,
    );
    if code == 0 && cloaked != 0 {
        return 1;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetWindowRect(hwnd, &mut r) != 0 && r.right > r.left && r.bottom > r.top {
        ctx.rects.push(r);
    }
    1
}

/// 遮挡矩形并集是否完全盖住 target：y 轴切成带，每带内 x 区间并集必须无缝铺满。
fn rects_fully_cover(target: &RECT, occluders: &[RECT]) -> bool {
    let rs: Vec<RECT> = occluders
        .iter()
        .filter(|r| {
            r.left < target.right
                && r.right > target.left
                && r.top < target.bottom
                && r.bottom > target.top
        })
        .copied()
        .collect();
    if rs.is_empty() {
        return false;
    }
    let mut ys: Vec<i32> = vec![target.top, target.bottom];
    for r in &rs {
        ys.push(r.top.max(target.top));
        ys.push(r.bottom.min(target.bottom));
    }
    ys.sort_unstable();
    ys.dedup();
    for band in ys.windows(2) {
        let (ya, yb) = (band[0], band[1]);
        if yb <= ya {
            continue;
        }
        // 垂直方向完全跨过这一带的遮挡矩形，取它们与 target 相交的 x 区间
        let mut xs: Vec<(i32, i32)> = rs
            .iter()
            .filter(|r| r.top <= ya && r.bottom >= yb)
            .map(|r| (r.left.max(target.left), r.right.min(target.right)))
            .collect();
        xs.sort_unstable();
        let mut cursor = target.left;
        let mut covered = false;
        for (l, r) in xs {
            if l > cursor {
                covered = false;
                break;
            }
            if r > cursor {
                cursor = r;
            }
            if cursor >= target.right {
                covered = true;
                break;
            }
        }
        if !covered && cursor < target.right {
            return false;
        }
    }
    true
}

/// 窗口可见性变化 → 通知服务端：看不见时冻结可见网页的动画（rAF 停住，最后一帧
/// 留在屏上，切回来无缝），露出来立即恢复。只看「是否被完全遮挡」，部分可见照常渲染。
/// 失焦/遮挡延迟 1.2s 再发：文件对话框/右键菜单这类瞬时切换不触发冻结。
fn notify_focus(visible: bool) {
    slog(&format!("窗口可见事件 visible={visible}"));
    let tick = FOCUS_TICK.fetch_add(1, Ordering::Relaxed) + 1;
    if visible {
        ctl_send("{\"op\":\"focus\",\"focused\":true}\n");
        return;
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1200));
        if FOCUS_TICK.load(Ordering::Relaxed) == tick {
            ctl_send("{\"op\":\"focus\",\"focused\":false}\n");
        }
    });
}

/// 控制通道客户端：动态读取 <data_dir>/shell.ctl.port（回退 9225），按行收 JSON 指令并执行；断线 1s 重连。
fn spawn_ctl_client(app: tauri::AppHandle) {
    thread::spawn(move || {
        let host = "127.0.0.1";
        loop {
            let port = active_ctl_port();
            if let Ok(sock) = TcpStream::connect((host, port)) {
                slog(&format!("控制通道已连接 {host}:{port}"));
                let mut w = sock.try_clone().ok();
                if let Some(w) = w.as_mut() {
                    let hello = json!({ "op": "hello", "pid": std::process::id(), "cdp": active_cdp_port() });
                    let _ = w.write_all(format!("{hello}\n").as_bytes());
                }
                // 上行写端（focus）：同一个套接字的独立克隆
                if let Ok(mut g) = CTL_WRITER.lock() {
                    let cloned = sock.try_clone().ok();
                    if let Some(ref w) = cloned {
                        let _ = w.set_write_timeout(Some(Duration::from_millis(500)));
                    }
                    *g = cloned;
                }
                let mut r = BufReader::new(sock);
                let mut line = String::new();
                loop {
                    line.clear();
                    match std::io::Read::by_ref(&mut r)
                        .take(64 * 1024)
                        .read_line(&mut line)
                    {
                        Ok(0) => break, // 服务端关了通道
                        Ok(_) => {
                            if !line.ends_with('\n') && line.len() >= 64 * 1024 {
                                slog("控制通道指令超长（>64KiB），断开重连");
                                break;
                            }
                            let t = line.trim();
                            if t.is_empty() {
                                continue;
                            }
                            match serde_json::from_str::<Value>(t) {
                                Ok(op) => dispatch(&app, &op),
                                Err(e) => slog(&format!("指令解析失败: {e} <- {t}")),
                            }
                        }
                        Err(_) => break,
                    }
                }
                slog("控制通道断开，1s 后重连");
                if let Ok(mut g) = CTL_WRITER.lock() {
                    *g = None;
                }
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// 控制指令的取值助手（省掉每个分支里重复的 op.get().and_then().unwrap_or()）。
fn op_str<'a>(op: &'a Value, key: &str, default: &'a str) -> &'a str {
    op.get(key).and_then(Value::as_str).unwrap_or(default)
}
fn op_f64(op: &Value, key: &str, default: f64) -> f64 {
    op.get(key).and_then(Value::as_f64).unwrap_or(default)
}
fn op_bool(op: &Value, key: &str, default: bool) -> bool {
    op.get(key).and_then(Value::as_bool).unwrap_or(default)
}
/// 背景色字段（[r,g,b]；缺省 = 不设置，WebView2 自己的画布色跟系统深浅色走——
/// 系统深色时 about:blank 等空白页就是黑的，应用浅色主题下必须显式给亮色）。
fn op_bg(op: &Value) -> Option<tauri::utils::config::Color> {
    op.get("bg")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .map(|a| {
            let v = |i: usize| a.get(i).and_then(Value::as_u64).unwrap_or(0) as u8;
            tauri::utils::config::Color(v(0), v(1), v(2), 255)
        })
}
/// 尺寸字段（宽高有下限，防 0 尺寸的 webview）。
fn op_size(op: &Value) -> (f64, f64) {
    (
        op_f64(op, "w", 900.0).max(64.0),
        op_f64(op, "h", 600.0).max(64.0),
    )
}

/// 现存的资源管理器窗口（CabinetWClass，且可见）。
fn cabinet_windows() -> Vec<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    struct Ctx {
        out: Vec<isize>,
    }
    unsafe extern "system" fn cb(hwnd: isize, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut Ctx);
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
            if n > 0 && String::from_utf16_lossy(&cls[..n as usize]) == "CabinetWClass" {
                ctx.out.push(hwnd);
            }
        }
        1
    }
    let mut ctx = Ctx { out: Vec::new() };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut _ as isize);
    }
    ctx.out
}

fn window_title(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// 找一个这次新出现的资源管理器窗口：先按标题（文件夹名）精确匹配，找不到就取任意新窗口。
fn find_new_cabinet(before: &[isize], title: &str) -> Option<isize> {
    let now = cabinet_windows();
    for h in &now {
        if !before.contains(h) && window_title(*h) == title {
            return Some(*h);
        }
    }
    now.into_iter().find(|h| !before.contains(h))
}

/// 由壳（前台进程）打开一个目录，并把新窗口顶到前台。
/// 后台进程（服务）自己拉起的资源管理器窗口会落在应用后面——真机实测。
fn open_path_foreground(path: &str) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BringWindowToTop, SetForegroundWindow};
    let before = cabinet_windows();
    if Command::new("explorer.exe")
        .arg(path)
        .creation_flags(0)
        .spawn()
        .is_err()
    {
        slog(&format!("open {path} 失败：explorer 起不来"));
        return;
    }
    let title = Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(hwnd) = find_new_cabinet(&before, &title) {
            unsafe {
                SetForegroundWindow(hwnd);
                BringWindowToTop(hwnd);
            }
            return;
        }
    }
}

fn is_valid_open_target(target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') {
        return false;
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return !target.chars().any(|c| c.is_whitespace() || c.is_control());
    }
    Path::new(target).is_file()
}

/// 由前台壳进程拉起系统默认浏览器/关联程序打开目标 URL 或本地文件：
/// 先校验目标合法性，再调用 `AllowSetForegroundWindow(ASFW_ANY)` 授予目标浏览器抢占前台窗口权限。
fn open_url_foreground(target: &str) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    if !is_valid_open_target(target) {
        slog(&format!("open_url 拒绝非法目标: {target}"));
        return;
    }
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
    if Command::new("explorer.exe")
        .arg(target)
        .creation_flags(0x0800_0000)
        .spawn()
        .is_err()
    {
        slog(&format!("open_url {target} 失败：explorer 起不来"));
    }
}

/// 执行一条控制指令。create 由本（非主）线程发起：add_child 内部
/// run_on_main_thread + recv，在主线程调用会死锁。
fn dispatch(app: &tauri::AppHandle, op: &Value) {
    let kind = op_str(op, "op", "");
    let label = op_str(op, "label", "").to_string();
    if !matches!(kind, "hello" | "reset") && label.is_empty() {
        return;
    }
    let host = app.state::<WebviewHost>();
    match kind {
        "open" => {
            // 服务进程是后台进程，它拉起的资源管理器窗口会落在应用后面；改由壳
            // （前台进程，有 SetForegroundWindow 权限）来开，并主动顶到前台。
            let path = op_str(op, "path", "").to_string();
            if path.is_empty() || path.starts_with('/') || !Path::new(&path).is_dir() {
                return;
            }
            std::thread::spawn(move || open_path_foreground(&path));
        }
        "open_url" => {
            let target = op_str(op, "target", "").to_string();
            if target.is_empty() {
                return;
            }
            std::thread::spawn(move || open_url_foreground(&target));
        }
        "create" => {
            RECLAIM_GEN.fetch_add(1, Ordering::Relaxed);
            let url = op_str(op, "url", "about:blank");
            let (x, y) = (op_f64(op, "x", 0.0), op_f64(op, "y", 0.0));
            let (w, h) = op_size(op);
            let visible = op_bool(op, "visible", false);
            let Some(win) = app.get_window("main") else {
                slog("create 失败：没有 main 窗口");
                return;
            };
            // 同名 label 先关旧的（服务侧重试时会出现）
            if let Some(old) = host.remove(&label) {
                let _ = old.close();
            }
            let Ok(parsed) = url.parse::<tauri::Url>() else {
                slog(&format!("create 失败：URL 解析不了 {url}"));
                return;
            };
            let app_nw = app.clone();
            let mut builder = WebviewBuilder::new(&label, WebviewUrl::External(parsed))
                .additional_browser_args(&browser_args())
                // 禁止建页时自动 MoveFocus：主窗最小化/隐藏/失焦时 WebView2 的
                // MoveFocus(PROGRAMMATIC) 会报 0x80070057 (E_INVALIDARG) 导致建页失败
                // 并泄漏透明置顶的 WRY_WEBVIEW 容器 HWND 吞掉主界面点击（2026-12-10 根因）。
                .focused(false)
                .initialization_script(RAF_LIMIT_JS)
                .initialization_script(SCROLLBAR_THEME_JS)
                .on_new_window(move |url, _features| {
                    if matches!(url.scheme(), "http" | "https") {
                        if let Some(main_wv) = app_nw.get_webview("main") {
                            if let Ok(json_url) = serde_json::to_string(url.as_str()) {
                                let js = format!(
                                    "window.__pawchOpenWebTab && window.__pawchOpenWebTab({json_url})"
                                );
                                let _ = main_wv.eval(&js);
                            }
                        }
                    }
                    tauri::webview::NewWindowResponse::Deny
                });
            // 空白页（about:blank/未落地的页面）画布色跟主题走，别让系统深色把
            // 浅色主题的网页面板衬出一块黑
            let bg = op_bg(op);
            if let Some(c) = bg {
                builder = builder.background_color(c);
                // 窗口主题跟**应用**主题（不是系统）：child webview 的
                // PreferredColorScheme 继承窗口主题——系统深色时 about:blank 这类
                // 没有自身背景色的页面会被 UA 直接画成 #121212 深色画布，
                // background_color 只在页面不画的地方生效，根本轮不到（真机 2026-11-07
                // CDP 截图实锤）。set_theme 同时经 ThemeChanged 事件同步全部存量 webview。
                let theme = if c.0 > 128 {
                    tauri::Theme::Light
                } else {
                    tauri::Theme::Dark
                };
                let _ = win.set_theme(Some(theme));
            }
            // 初始不可见时强制建到屏幕外：wry 建容器默认带 WS_VISIBLE，随后 hide() 才隐藏；
            // 屏幕外创建既不闪白块，也确保即便创建异常也不会压到主界面上。
            let (init_x, init_y) = if visible { (x, y) } else { (-4000.0, -4000.0) };
            match win.add_child(
                builder,
                LogicalPosition::new(init_x, init_y),
                LogicalSize::new(w, h),
            ) {
                Ok(wv) => {
                    if !visible {
                        let _ = wv.hide();
                    }
                    host.insert(label.clone(), wv);
                    slog(&format!(
                        "create {label} {url} {w}x{h} visible={visible} bg={:?}",
                        bg.map(|c| [c.0, c.1, c.2])
                    ));
                }
                Err(e) => slog(&format!("create {label} 失败: {e}")),
            }
            // FIFO 排在 CreateWebview 之后：若 WebView2 建页内部报错，立刻回收 wry 泄漏的空容器 HWND
            schedule_orphan_cleanup(app);
        }
        "reset" => {
            // 服务端会话重建：清掉全部残留 child webview（上一个会话的，不清会常驻泄漏）
            let labels: Vec<String> = {
                let g = host.tabs.lock().unwrap_or_else(|e| e.into_inner());
                g.keys().cloned().collect()
            };
            let n = labels.len();
            for l in labels {
                if let Some(wv) = host.remove(&l) {
                    let _ = wv.close();
                }
            }
            slog(&format!("reset：关了 {n} 个残留 webview"));
            schedule_orphan_cleanup(app);
            if n > 0 {
                schedule_webview_memory_reclaim(app);
            }
        }
        "close" => {
            if let Some(wv) = host.remove(&label) {
                let _ = wv.close();
                slog(&format!("close {label}"));
                schedule_webview_memory_reclaim(app);
            }
            schedule_orphan_cleanup(app);
        }
        "rect" => {
            let (x, y) = (op_f64(op, "x", 0.0), op_f64(op, "y", 0.0));
            let (w, h) = op_size(op);
            let zoom = op
                .get("zoom")
                .and_then(serde_json::Value::as_f64)
                .filter(|z| z.is_finite());
            if let Some(wv) = host.get(&label) {
                let rect = tauri::Rect {
                    position: LogicalPosition::new(x, y).into(),
                    size: LogicalSize::new(w, h).into(),
                };
                let _ = wv.set_bounds(rect);
                if let Some(z) = zoom {
                    let _ = wv.set_zoom(z.clamp(0.25, 3.0));
                }
                slog(&format!("rect {label} {x},{y} {w}x{h} zoom={zoom:?}"));
            }
        }
        "zoom" => {
            let z = op_f64(op, "zoom", 1.0);
            if z.is_finite() {
                if let Some(wv) = host.get(&label) {
                    let clamped = z.clamp(0.25, 3.0);
                    let _ = wv.set_zoom(clamped);
                    slog(&format!("zoom {label} {clamped:.3}"));
                }
            }
        }
        "visible" => {
            let visible = op_bool(op, "visible", false);
            if let Some(wv) = host.get(&label) {
                if let Err(e) = if visible { wv.show() } else { wv.hide() } {
                    slog(&format!("visible {label}={visible} 失败: {e}"));
                } else {
                    slog(&format!("visible {label}={visible} ok"));
                }
            }
        }
        "devtools" => {
            let open = op_bool(op, "open", true);
            if let Some(wv) = host.get(&label) {
                if open {
                    wv.open_devtools();
                } else {
                    wv.close_devtools();
                }
                slog(&format!("devtools {label} open={open}"));
            }
        }
        "menu" => {
            // 「⋯」菜单浮层（补丁四）：透明置顶的 child webview 铺在面板矩形上，
            // 菜单页由服务同源提供（URL query 带锚点与 tab）。它压在下层内容 webview
            // 之上——菜单因此浮在网页上面，网页纹丝不动（HTML 菜单做不到：HWND 永远
            // 盖在主界面之上）。按需创建 = 最新的子窗口 = 天然置顶；同名先关旧的。
            let Some(win) = app.get_window("main") else {
                slog("menu 失败：没有 main 窗口");
                return;
            };
            if let Some(old) = host.remove(MENU_LABEL) {
                let _ = old.close();
            }
            let (x, y) = (op_f64(op, "x", 0.0), op_f64(op, "y", 0.0));
            let (w, h) = op_size(op);
            // 锚点换算成相对面板左上角（webview 内坐标）
            let (ax, ay) = (op_f64(op, "ax", 0.0) - x, op_f64(op, "ay", 0.0) - y);
            let (aw, ah) = (op_f64(op, "aw", 26.0), op_f64(op, "ah", 26.0));
            let tab = op_str(op, "tab", "");
            let kind = op_str(op, "kind", "more");
            let device = op_str(op, "device", "auto");
            // 窗口主题对齐**当前**应用主题：主题是窗口级设置，浅色时代建过网页会把
            // 窗口主题卡在 Light，之后切深色 → 菜单/DevTools 全跟浅色（真机 2026-11-08）。
            // 顺手随 URL 传给菜单页——比菜单页自己读 localStorage 更权威（无时序差）。
            let theme = op_str(op, "theme", "dark");
            let _ = win.set_theme(Some(if theme == "light" {
                tauri::Theme::Light
            } else {
                tauri::Theme::Dark
            }));
            let svc_port = active_service_port();
            let url = format!(
                "http://127.0.0.1:{svc_port}/menu.html?ax={ax}&ay={ay}&aw={aw}&ah={ah}&tab={tab}&theme={theme}&kind={kind}&device={device}"
            );
            let Ok(parsed) = url.parse::<tauri::Url>() else {
                slog("menu 失败：URL 解析不了");
                return;
            };
            let builder = WebviewBuilder::new(MENU_LABEL, WebviewUrl::External(parsed))
                .additional_browser_args(&browser_args())
                .transparent(true)
                .focused(false)
                .initialization_script(POPUP_GUARD_JS)
                .on_new_window(|_url, _features| tauri::webview::NewWindowResponse::Deny);
            match win.add_child(builder, LogicalPosition::new(x, y), LogicalSize::new(w, h)) {
                Ok(wv) => {
                    let _ = wv.set_focus();
                    host.insert(MENU_LABEL.to_string(), wv);
                    slog(&format!(
                        "menu {MENU_LABEL} {x},{y} {w}x{h} anchor={ax},{ay}"
                    ));
                }
                Err(e) => slog(&format!("menu {MENU_LABEL} 失败: {e}")),
            }
            schedule_orphan_cleanup(app);
        }
        "menu_close" => {
            if let Some(wv) = host.remove(MENU_LABEL) {
                let _ = wv.close();
                slog(&format!("menu_close {MENU_LABEL}"));
            }
            schedule_orphan_cleanup(app);
        }
        "hello" => {}
        other => slog(&format!("未知指令: {other}")),
    }
}

/// 默认数据目录（与服务的 config::default_data_root 同口径）：
/// `%USERPROFILE%\.pawch-agent`（`.pawch-agent` 就是数据目录）；没有用户目录时
/// 回落 exe 同级 `.pawch-agent`。
fn default_data_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        if !home.is_empty() {
            return PathBuf::from(home).join(".pawch-agent");
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".pawch-agent")
}

/// config.toml 位置：exe 同级（打包形态）→ 回退 `exe.ancestors().nth(3)`。
/// 注：从 `desktop/target/release/Pawch Agent.exe` 算 `nth(3)` 实际落在 `desktop/`（历史遗留，仓库根应为 `nth(4)`）。
fn config_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let direct = dir.join("config.toml");
    if direct.is_file() {
        return Some(direct);
    }
    let repo = exe.ancestors().nth(3)?;
    let p = repo.join("config.toml");
    p.is_file().then_some(p)
}

fn read_data_dir(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let v = doc
        .get("paths")?
        .get("data_dir")?
        .as_str()?
        .trim()
        .to_string();
    (!v.is_empty()).then_some(v)
}

/// 旧版（1.9.x 及更早）的首次选择指针：`%LOCALAPPDATA%\Pawch Agent\.data-dir`。
/// 新版本不再写它；读到旧指针时一次性搬进 config.toml 并删掉。
fn data_dir_pointer() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir);
    base.join("Pawch Agent").join(".data-dir")
}

fn read_data_dir_pointer() -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_dir_pointer()).ok()?;
    let p = text.trim();
    (!p.is_empty()).then(|| PathBuf::from(p))
}

/// 把数据目录写进 config.toml `[paths].data_dir`（主记录，不再依赖指针文件）。
fn write_data_dir_config(dir: &Path) -> Result<(), String> {
    let path = config_path().ok_or_else(|| "找不到安装目录的 config.toml".to_string())?;
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("config.toml 不是合法 TOML: {e}"))?;
    if !doc.contains_key("paths") {
        doc["paths"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    doc["paths"]["data_dir"] = toml_edit::value(dir.display().to_string());
    std::fs::write(&path, doc.to_string()).map_err(|e| e.to_string())
}

/// 数据目录解析：环境变量 > config.toml [paths].data_dir（主记录）> 旧版指针
/// > 首次启动让用户选（默认建议 `%USERPROFILE%\.pawch-agent`）。
fn resolve_data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("PAWCH_AGENT_DATA_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let cfg = config_path();
    if let Some(path) = &cfg {
        if let Some(d) = read_data_dir(path) {
            return PathBuf::from(d);
        }
    }
    if let Some(p) = read_data_dir_pointer() {
        // 旧版指针一次性迁移到 config.toml，然后删掉指针（之后只认 config）
        if write_data_dir_config(&p).is_ok() {
            let _ = std::fs::remove_file(data_dir_pointer());
        }
        return p;
    }
    let default = default_data_dir();
    // 首次启动：让用户选（等价于安装时的目录选择页）。取消 = 用默认建议。
    let picked = rfd::FileDialog::new()
        .set_title("Pawch Agent —— 选择数据目录（设置、对话、日志、插件、缓存都会存在这里）")
        .set_directory(default.parent().unwrap_or(&default))
        .pick_folder()
        .unwrap_or_else(|| default.clone());
    if let Err(e) = write_data_dir_config(&picked) {
        slog(&format!(
            "写数据目录到 config.toml 失败（{e}），本次目录下次启动会再问一次"
        ));
    }
    picked
}

fn main() {
    // 应用数据目录：先于一切（WebView2 缓存与服务都跟它走）。
    // WEBVIEW2_USER_DATA_FOLDER 是 WebView2 官方环境变量，把缓存收进 <数据目录>\cache\WebView2。
    let data_dir = resolve_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = DATA_DIR.set(data_dir.clone());
    let webview_cache = data_dir.join("cache").join("WebView2");
    let _ = std::fs::create_dir_all(&webview_cache);
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_cache);
    // 服务从 config.toml 读同一路径；环境变量兜底（config.toml 写不进去时也不分叉）
    std::env::set_var("PAWCH_AGENT_DATA_DIR", &data_dir);

    // tauri/wry 内部错误接进 slog（事件循环里 CreateWebview 失败只 log::error!，无 logger 会蒸发
    // ——2026-10-24 内置浏览器 P0 排查确认了这个盲区，错误码从此有尸检材料）
    install_logger();
    // 单实例：两个壳会抢 WebView2 环境，第二个直接唤醒已有窗口后退出（互斥体句柄需保活）
    let _guard = instance_guard();

    // 动态协商壳 CDP 端口：优先 9223，被占时自动挑选空闲端口并落盘 shell.cdp.port
    let cdp_port = pick_preferred_or_free_port(DEFAULT_CDP_PORT);
    ACTIVE_CDP_PORT.store(cdp_port, Ordering::Relaxed);
    write_port_file(&data_dir, SHELL_CDP_PORT_FILE, cdp_port);
    if cdp_port != DEFAULT_CDP_PORT {
        slog(&format!(
            "默认 CDP 端口 {DEFAULT_CDP_PORT} 被占，已自动切换至 {cdp_port}"
        ));
    }

    // 服务保活先于窗口（窗口加载本机 HTTP 服务，服务没起会白屏）
    ensure_service();
    let svc_port = active_service_port();
    slog(&format!(
        "主窗口目标服务端口: 127.0.0.1:{svc_port}，CDP: {cdp_port}"
    ));

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            win_minimize,
            win_toggle_maximize,
            win_hide,
            win_start_resize,
            win_is_maximized,
            open_external,
            reclaim_webview_memory,
            set_web_rect
        ])
        .setup(|app| {
            // 先登记句柄：托盘与窗口唤醒路径需要用到它
            let _ = APP_HANDLE.set(app.handle().clone());
            app.manage(WebviewHost::default());
            // 动态创建主窗口：使用协商后的 HTTP 服务端口与 CDP 端口
            let main_url_str = format!("http://127.0.0.1:{}", active_service_port());
            let main_url: tauri::Url = main_url_str.parse().expect("合法的本机服务 URL");
            let main_win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(main_url))
                .title("Pawch Agent")
                .inner_size(1280.0, 860.0)
                .min_inner_size(900.0, 600.0)
                .center()
                .decorations(false)
                .disable_drag_drop_handler()
                .additional_browser_args(&browser_args())
                .build()
                .ok();
            // 关窗 = 藏到托盘（不退出）：壳进程是 child webview 的宿主，窗口一销毁
            // 浏览器宿主连同 CDP 端口一起没——用户习惯点 X，不能一关就没了
            if let Some(win) = main_win.or_else(|| app.get_webview_window("main")) {
                // 窗口自带图标（WM_SETICON）：不设的话任务栏会去「按 exe 路径查图标缓存」，
                // exe 换了新图标它还显示旧的（2026-11-01 真机实测：任务栏一直是蓝方块，
                // 而 exe 里已经是四指橙图）。图标取编译期嵌进二进制的 app 图标。
                if let Some(icon) = app.default_window_icon() {
                    let _ = win.set_icon(icon.clone());
                }
                let w = win.clone();
                win.on_window_event(move |ev| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                });
                // 可见性轮询：窗口被完全遮挡/最小化时让服务端冻结页面动画（rAF 停住，
                // 最后一帧留在屏上，切回来无缝）；部分可见照常渲染（对齐 ZCode）。
                // 用轮询不用 Tauri 的 Focused 事件——真机上事件不可靠。
                if let Ok(hwnd) = win.hwnd() {
                    let main = hwnd.0 as isize;
                    // 登记主界面 WebView 的容器 HWND（此时仅有主界面一个 WRY_WEBVIEW 子窗）
                    if let Some(&main_wv) = list_wry_webview_children(main).first() {
                        MAIN_WEBVIEW_HWND.store(main_wv, Ordering::Relaxed);
                    }
                    // 启动即置前：没有这一步，从终端/explorer 拉起的壳会被全屏编辑器
                    // 压在后面，用户以为没打开。延迟再补一次，盖过 Tauri 首帧后的
                    // 焦点回落。
                    force_foreground(main);
                    std::thread::spawn(move || {
                        thread::sleep(Duration::from_millis(400));
                        force_foreground(main);
                    });
                    let vis_app = app.handle().clone();
                    std::thread::spawn(move || {
                        let mut last: Option<bool> = None;
                        let mut hidden_since: Option<std::time::Instant> = None;
                        loop {
                            let visible = main_window_on_screen(main);
                            if last != Some(visible) {
                                last = Some(visible);
                                notify_focus(visible);
                                if visible {
                                    // 若窗口经外部 Win32 ShowWindow 唤醒，无条件调一次 w.show()
                                    // 同步 tao 内部陈旧的 WindowFlags::VISIBLE=false（若已为 true
                                    // 则 apply_diff 为空操作），防止后续窗口操作误触发 SW_HIDE。
                                    if let Some(w) = vis_app.get_webview_window("main") {
                                        let _ = w.show();
                                    }
                                    hidden_since = None;
                                    RECLAIM_GEN.fetch_add(1, Ordering::Relaxed);
                                    if MAIN_IN_LOW_MEM.swap(false, Ordering::Relaxed) {
                                        set_main_webview_low_memory(&vis_app, false);
                                    }
                                    schedule_orphan_cleanup(&vis_app);
                                } else {
                                    hidden_since = Some(std::time::Instant::now());
                                }
                            } else if !visible
                                && !MAIN_IN_LOW_MEM.load(Ordering::Relaxed)
                                && hidden_since
                                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(5))
                            {
                                MAIN_IN_LOW_MEM.store(true, Ordering::Relaxed);
                                set_main_webview_low_memory(&vis_app, true);
                                schedule_webview_memory_reclaim(&vis_app);
                            }
                            thread::sleep(Duration::from_millis(500));
                        }
                    });
                }
                // 身份标记补打：壳窗口里的前端页面是启动时加载的，用户可能在浏览器里
                // 还开着一个旧版页面——两者都往服务端报面板矩形，服务端只认带壳标记的那个。
                // 页面刷新会丢掉注入，故按周期重打（脚本幂等，重复执行零副作用）。
                let marker = win.clone();
                std::thread::spawn(move || loop {
                    let _ = marker.eval(SHELL_CLIENT_JS);
                    let _ = marker.eval(WIN_CTRL_JS);
                    std::thread::sleep(std::time::Duration::from_secs(2));
                });
            } else {
                // 主窗口（含 WebView2）没建出来——典型是用户数据目录被另一个壳占着
                // （0x800700AA「请求的资源在使用中」）。绝不能让进程以「无窗口但占着
                // 单实例锁」的形态活着：用户看到的就是「说打开了但一直没有窗口」。
                // 直接弹框告诉用户，然后退出，把互斥体让出来。
                slog("主窗口没建出来（WebView2 环境不可用），退出并提示");
                unsafe {
                    use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW;
                    let text: Vec<u16> = "Pawch Agent 窗口创建失败：WebView2 环境被占用。\n\
                        请先退出托盘里的旧实例，再重新打开。\0"
                        .encode_utf16()
                        .collect();
                    let cap: Vec<u16> = "Pawch Agent\0".encode_utf16().collect();
                    MessageBoxW(0, text.as_ptr(), cap.as_ptr(), 0x0000_0010);
                }
                cleanup_shell_files();
                std::process::exit(1);
            }
            use tauri::menu::{Menu, MenuItem};
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

            let open = MenuItem::with_id(app, "open", "打开", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;

            let _tray = TrayIconBuilder::with_id("main-tray")
                .icon(app.default_window_icon().expect("缺窗口图标").clone())
                .tooltip(format!(
                    "Pawch Agent（127.0.0.1:{}）",
                    active_service_port()
                ))
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "open" => show_main_window(),
                    "quit" => {
                        cleanup_shell_files();
                        app.exit(0)
                    }
                    _ => {}
                })
                .on_tray_icon_event(|_tray, ev| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        show_main_window();
                    }
                })
                .build(app)?;

            // 控制通道客户端（连上服务端 9225；服务没起时每秒重试）
            spawn_ctl_client(app.handle().clone());

            // 服务守护：服务进程没了（stop.bat / 强杀 / 崩溃）→ 壳优雅退出。
            // 强杀壳会给 Windows 托盘留幽灵图标—— explorer 一直显示到鼠标划过才清
            // （2026-09-29 真机实测「每次重启服务托盘多出很多个 agent」）。优雅退出
            // 让 Tauri 自己 NIM_DELETE 托盘图标，一个都不留。5s 宽限期：容纳快速
            // stop→start 的重启（服务只是短暂不在）；真没了就退，start.bat 会带新的来。
            {
                let guard_app = app.handle().clone();
                std::thread::spawn(move || {
                    let mut dead_since: Option<std::time::Instant> = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        if service_alive() {
                            dead_since = None;
                            continue;
                        }
                        let since = *dead_since.get_or_insert_with(std::time::Instant::now);
                        if since.elapsed() >= std::time::Duration::from_secs(5) {
                            slog("服务已停止超过 5s，壳优雅退出（清理托盘图标）");
                            cleanup_shell_files();
                            guard_app.exit(0);
                            return;
                        }
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Pawch Agent 桌面壳启动失败");
    // 正常退出路径（事件循环返回）也收掉诊断 log / 旧 lock / shell.cdp.port
    cleanup_shell_files();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("pawch-shell-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn service_exe_prefers_sibling_in_install_layout() {
        let base = tmp("installed");
        let shell = base.join("Pawch Agent.exe");
        let svc = base.join("pawch-agent.exe");
        std::fs::write(&shell, b"x").unwrap();
        std::fs::write(&svc, b"x").unwrap();
        assert_eq!(service_exe_for(&shell), svc);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn service_exe_dev_layout_uses_repo_target_release() {
        let base = tmp("dev");
        let shell = base
            .join("desktop")
            .join("target")
            .join("release")
            .join("Pawch Agent.exe");
        std::fs::create_dir_all(shell.parent().unwrap()).unwrap();
        std::fs::write(&shell, b"x").unwrap();
        let want = base.join("target").join("release").join("pawch-agent.exe");
        assert_eq!(service_exe_for(&shell), want);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pick_preferred_or_free_port_falls_back_when_busy() {
        let busy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy_port = busy.local_addr().unwrap().port();
        let picked = pick_preferred_or_free_port(busy_port);
        assert_ne!(picked, busy_port);
        assert_ne!(picked, 0);
        drop(busy);
    }
}
