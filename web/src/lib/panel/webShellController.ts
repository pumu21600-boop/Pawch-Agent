import { tick } from 'svelte';
import { requestJson } from '../api';
import {
  resolveWebModeFrom,
  normalizeWebDeviceMode,
  clampWebViewport,
  computeWebViewportRect,
  webViewportKeyOf,
} from './webBrowserController.js';

export interface WebTabItem {
  id: string;
  url?: string;
  shell_label?: string;
  [k: string]: unknown;
}

export interface WebShellControllerDeps {
  getState: () => {
    currentSessionId?: string;
    webNative: boolean;
    webActive: WebTabItem | null;
    webActiveId: string;
    webTabs?: WebTabItem[];
    webShowShot: boolean;
    webMode: string;
    webMenuOpen: boolean;
    webDeviceMenuOpen: boolean;
    webStateReady: boolean;
    webBodyEl: HTMLElement | null;
    rpTab: string;
    rightPanelOpen: boolean;
    rpResizing: boolean;
    rpWebDragSnap: boolean;
    shellModalLive: boolean;
    webModalSrc: string;
    webViewportKey: string;
    webDeviceMode: string;
    webShotT: number;
    browserOn: boolean;
    winApi: { setWebRect?: (label: string, x: number, y: number, w: number, h: number, zoom?: number) => Promise<unknown> } | null;
  };
  setState: (patch: Partial<{
    webMenuOpen: boolean;
    webDeviceMenuOpen: boolean;
    webMode: string;
    webDialog: unknown;
    webStateReady: boolean;
    allWebTabs: WebTabItem[];
    webTabs: WebTabItem[];
    webError: string;
    webActiveId: string;
    webAddress: string;
    rightPanelOpen: boolean;
    shellModalLive: boolean;
    webModalSrc: string;
    webViewportKey: string;
    webDeviceMode: string;
    webViewportZoom: number;
    webShotT: number;
  }>) => void;
  uniqWebTabs: (list: unknown) => WebTabItem[];
  applyFilteredWebTabs: (keepActive?: boolean) => { act?: WebTabItem | null };
  addRpTab: (tab: { key: string; kind: string; title: string }) => void;
}

export function createWebShellController(deps: WebShellControllerDeps) {
  let shellSuppressSent = false;
  let modalGen = 0;
  let modalEntering = false;
  let modalFrameSeq = 0;
  let modalRefreshTimer: ReturnType<typeof setTimeout> | null = null;
  let modalRefreshBusy = false;
  let modalBlobUrl = '';
  let webAgentWatch: ReturnType<typeof setInterval> | null = null;
  let webAgentSeen = 0;
  let webViewportTimer: ReturnType<typeof setTimeout> | null = null;
  let webViewportLast = 0;
  let webRectObs: ResizeObserver | null = null;
  let lastServerViewportMode: string | null = null;

  function apiJson<T = Record<string, unknown>>(path: string, opts?: RequestInit, missingMsg = '服务端接口不可用'): Promise<T> {
    return requestJson<T>(path, opts, missingMsg);
  }

  function webApi<T = Record<string, unknown>>(path: string, opts?: RequestInit): Promise<T> {
    return apiJson<T>(path, opts, '服务端没有浏览器接口，跑的还是旧版程序——请重启服务（先 cargo build --release 再 start.bat）');
  }

  function inTauriShell() {
    const w = typeof window !== 'undefined' ? (window as unknown as Record<string, unknown>) : null;
    return !!w && !!(w.__TAURI_INTERNALS__ || w.__TAURI__);
  }

  function resolveWebMode(s: Record<string, unknown>) {
    return resolveWebModeFrom(s, inTauriShell());
  }

  function webMenuOverlay(body: Record<string, unknown>) {
    if (!deps.getState().webNative) return;
    webApi('/api/browser/overlay', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }).catch(() => {});
  }

  function webToggleMenu(btn: HTMLElement | null) {
    const s = deps.getState();
    if (!s.webNative) {
      deps.setState({ webMenuOpen: !s.webMenuOpen, webDeviceMenuOpen: false });
      return;
    }
    const p = document.querySelector('.right-panel');
    if (!p || !btn) return;
    const pr = p.getBoundingClientRect();
    const br = btn.getBoundingClientRect();
    const activeId = s.webActive?.id || s.webActiveId || '';
    const count = Array.isArray(s.webTabs) ? s.webTabs.length : activeId ? 1 : 0;
    const url = String(s.webActive?.url || '').trim();
    const isBlank = !activeId || !url || url === 'about:blank';
    try {
      localStorage.setItem('pawch.webMenuState', JSON.stringify({ activeId, count, isBlank }));
    } catch {}
    webMenuOverlay({
      toggle: true,
      kind: 'more',
      tab: activeId,
      panel: { x: pr.x, y: pr.y, w: pr.width, h: pr.height },
      anchor: { x: br.x, y: br.y, w: br.width, h: br.height },
    });
  }

  function webToggleDeviceMenu(btn: HTMLElement | null) {
    const s = deps.getState();
    if (!s.webNative) {
      deps.setState({ webDeviceMenuOpen: !s.webDeviceMenuOpen, webMenuOpen: false });
      return;
    }
    const p = document.querySelector('.right-panel');
    if (!p || !btn) return;
    const pr = p.getBoundingClientRect();
    const br = btn.getBoundingClientRect();
    webMenuOverlay({
      toggle: true,
      kind: 'viewport',
      device: normalizeWebDeviceMode(s.webDeviceMode),
      panel: { x: pr.x, y: pr.y, w: pr.width, h: pr.height },
      anchor: { x: br.x, y: br.y, w: br.width, h: br.height },
    });
  }

  function webToggleRpAddMenu(btn: HTMLElement | null) {
    const s = deps.getState();
    if (!s.webNative) return;
    const p = document.querySelector('.right-panel');
    if (!p || !btn) return;
    const pr = p.getBoundingClientRect();
    const br = btn.getBoundingClientRect();
    webMenuOverlay({
      toggle: true,
      kind: 'rp-add',
      panel: { x: pr.x, y: pr.y, w: pr.width, h: pr.height },
      anchor: { x: br.x, y: br.y, w: br.width, h: br.height },
    });
  }

  function webCloseMenu() {
    if (deps.getState().webNative) webMenuOverlay({ open: false });
    deps.setState({ webMenuOpen: false, webDeviceMenuOpen: false });
  }

  function preloadFrame(url: string, timeoutMs = 600): Promise<boolean> {
    return new Promise((resolve) => {
      if (typeof Image === 'undefined') return resolve(false);
      const img = new Image();
      let done = false;
      const finish = (ok: boolean) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        resolve(ok);
      };
      const timer = setTimeout(() => finish(false), timeoutMs);
      img.onload = () => {
        if (typeof img.decode === 'function') {
          img.decode().then(() => finish(true), () => finish(true));
        } else {
          finish(true);
        }
      };
      img.onerror = () => finish(false);
      img.src = url;
    });
  }

  async function fetchDecodedFrame(url: string, timeoutMs = 600): Promise<string | null> {
    if (typeof fetch === 'undefined' || typeof URL === 'undefined' || !URL.createObjectURL) {
      const ok = await preloadFrame(url, timeoutMs);
      return ok ? url : null;
    }
    const ctrl = typeof AbortController !== 'undefined' ? new AbortController() : null;
    const timer = setTimeout(() => ctrl?.abort(), timeoutMs);
    try {
      const res = await fetch(url, { cache: 'no-store', signal: ctrl?.signal });
      if (!res.ok) return null;
      const blob = await res.blob();
      if (!blob.size) return null;
      const objUrl = URL.createObjectURL(blob);
      const ok = await preloadFrame(objUrl, timeoutMs);
      if (!ok) {
        URL.revokeObjectURL(objUrl);
        return null;
      }
      return objUrl;
    } catch {
      return null;
    } finally {
      clearTimeout(timer);
    }
  }

  function swapModalBlobUrl(nextUrl: string) {
    const prev = modalBlobUrl;
    modalBlobUrl = nextUrl.startsWith('blob:') ? nextUrl : '';
    deps.setState({ webModalSrc: nextUrl });
    if (prev && prev !== nextUrl && prev.startsWith('blob:')) {
      // 延迟一拍回收旧 blob URL，确保新帧已提交到合成器
      setTimeout(() => { try { URL.revokeObjectURL(prev); } catch {} }, 120);
    }
  }

  function releaseModalBlobUrl() {
    if (modalBlobUrl && modalBlobUrl.startsWith('blob:')) {
      const old = modalBlobUrl;
      modalBlobUrl = '';
      setTimeout(() => { try { URL.revokeObjectURL(old); } catch {} }, 120);
    }
  }

  function nextModalFrameUrl(tabId: string) {
    modalFrameSeq += 1;
    return `/api/browser/frame?id=${encodeURIComponent(tabId)}&t=m${modalFrameSeq}&native=0`;
  }

  function stopModalRefresh() {
    if (modalRefreshTimer) {
      clearTimeout(modalRefreshTimer);
      modalRefreshTimer = null;
    }
    modalRefreshBusy = false;
  }

  function startModalRefresh(gen: number) {
    stopModalRefresh();
    const TARGET_FRAME_MS = 33; // ~30 FPS 流畅实时预览 + 离屏 Blob 预解码双缓冲零闪烁
    const pump = async () => {
      if (modalRefreshBusy || gen !== modalGen) return;
      const cur = deps.getState();
      if (!cur.shellModalLive || !cur.webNative || !cur.webActive || !cur.webShowShot || cur.rpTab !== 'web') {
        stopModalRefresh();
        return;
      }
      modalRefreshBusy = true;
      const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
      try {
        const url = nextModalFrameUrl(cur.webActive.id);
        const ready = await fetchDecodedFrame(url, 800);
        if (ready && gen === modalGen && deps.getState().shellModalLive) {
          swapModalBlobUrl(ready);
        } else if (ready && ready.startsWith('blob:')) {
          try { URL.revokeObjectURL(ready); } catch {}
        }
      } finally {
        modalRefreshBusy = false;
      }
      if (gen !== modalGen || !deps.getState().shellModalLive) return;
      const elapsed = (typeof performance !== 'undefined' ? performance.now() : Date.now()) - t0;
      const delay = Math.max(4, Math.round(TARGET_FRAME_MS - elapsed));
      modalRefreshTimer = setTimeout(pump, delay);
    };
    modalRefreshTimer = setTimeout(pump, TARGET_FRAME_MS);
  }

  const MODAL_OVERLAY_SELECTOR = '.modal-backdrop, .galaxy';

  async function shellModalOn() {
    const st = deps.getState();
    // 空白页（!webShowShot）根本没有展示原生 WebView2，绝不能触发 suppress 或拉帧——
    // 否则关弹层调用 webSyncViewport 会把白底 about:blank 原生窗口弹出来盖住空白引导页。
    if (!st.webNative || !st.webActive || !st.webShowShot || st.rpTab !== 'web' || st.shellModalLive || modalEntering) return;
    modalEntering = true;
    const gen = ++modalGen;
    try {
      const tabId = st.webActive.id;
      const firstUrl = nextModalFrameUrl(tabId);
      // 先离屏单次拉取 Blob 并解码首帧，再挂载 <img> 并等合成器画完，最后把原生 WebView2 移出屏幕——零闪烁
      const readyFirst = await fetchDecodedFrame(firstUrl, 600);
      if (gen !== modalGen) {
        if (readyFirst && readyFirst.startsWith('blob:')) { try { URL.revokeObjectURL(readyFirst); } catch {} }
        return;
      }
      if (!document.querySelector(MODAL_OVERLAY_SELECTOR)) {
        if (readyFirst && readyFirst.startsWith('blob:')) { try { URL.revokeObjectURL(readyFirst); } catch {} }
        return;
      }
      const cur = deps.getState();
      if (!cur.webNative || !cur.webActive || !cur.webShowShot || cur.rpTab !== 'web') {
        if (readyFirst && readyFirst.startsWith('blob:')) { try { URL.revokeObjectURL(readyFirst); } catch {} }
        return;
      }
      deps.setState({ shellModalLive: true });
      swapModalBlobUrl(readyFirst || firstUrl);
      await tick();
      if (typeof requestAnimationFrame === 'function') {
        await new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r())));
      }
      if (gen !== modalGen || !deps.getState().shellModalLive) return;
      shellSuppressSent = true;
      deps.setState({ webViewportKey: '' });
      webApi('/api/browser/shell-suppress', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ on: true }),
      }).catch(() => {});
      startModalRefresh(gen);
    } finally {
      if (gen === modalGen) modalEntering = false;
    }
  }

  async function shellModalOff() {
    const gen = ++modalGen;
    modalEntering = false;
    stopModalRefresh();
    if (!shellSuppressSent && !deps.getState().shellModalLive) return;
    if (shellSuppressSent) {
      shellSuppressSent = false;
      try {
        await webApi('/api/browser/shell-suppress', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ on: false }),
        });
        // 等原生 WebView2 回到屏幕并完成首帧合成后再卸掉垫底 <img>
        await new Promise((r) => setTimeout(r, 100));
      } catch {
        /* 服务端失败也照常切回 */
      }
    }
    if (gen !== modalGen) return;
    if (document.querySelector(MODAL_OVERLAY_SELECTOR)) {
      // 100ms 过渡窗内用户极快再次打开了弹层：不能留下 shellSuppressSent=false 但 shellModalLive=true 的僵死态，
      // 必须复位并立刻重新走一遍 suppress 流程，防止原生 WebView2 盖住新打开的弹层。
      releaseModalBlobUrl();
      deps.setState({ shellModalLive: false, webModalSrc: '' });
      void shellModalOn();
      return;
    }
    releaseModalBlobUrl();
    deps.setState({ shellModalLive: false, webModalSrc: '', webViewportKey: '' });
    if (deps.getState().webShowShot) webSyncViewport();
  }

  function shellSuppressSync() {
    const has = !!document.querySelector(MODAL_OVERLAY_SELECTOR);
    const live = deps.getState().shellModalLive;
    if (has && !live && !modalEntering) {
      void shellModalOn();
    } else if (!has && (live || modalEntering || shellSuppressSent || modalRefreshTimer)) {
      void shellModalOff();
    }
  }

  function webActivate(id: string) {
    webApi('/api/browser/activate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id, native: !!deps.getState().webNative }),
    }).catch(() => {});
  }

  function webNotifyHidden(visibleTabId = '') {
    deps.setState({ webViewportKey: '' });
    const keepVisible = !!visibleTabId;
    webApi('/api/browser/activate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        id: keepVisible ? visibleTabId : '',
        native: !!deps.getState().webNative,
        ...(keepVisible ? { hide_shell: true } : {}),
      }),
    }).catch(() => {});
  }

  async function loadWebState(keepActive = true) {
    try {
      const s = await webApi('/api/browser/state', { cache: 'no-store' });
      const tabs = deps.uniqWebTabs(s.tabs);
      deps.setState({
        allWebTabs: tabs,
        webMode: resolveWebMode(s),
        webDialog: s.dialog || null,
      });
      if (!deps.getState().webStateReady) {
        deps.setState({ webStateReady: true });
        webQueueViewport();
      }
      const { act } = deps.applyFilteredWebTabs(keepActive);
      const actBlank = !act || !act.url || act.url === 'about:blank';
      const st = deps.getState();
      if (st.webActiveId && !actBlank) webActivate(st.webActiveId);
      else if (st.webNative) webNotifyHidden(st.rpTab === 'web' && st.rightPanelOpen ? (st.webActiveId || '') : '');
    } catch (e: unknown) {
      deps.setState({
        allWebTabs: [],
        webTabs: [],
        webError: e instanceof Error ? e.message : String(e),
      });
    }
  }

  function webStartAgentWatch() {
    if (!deps.getState().browserOn) return;
    if (webAgentWatch) return;
    let webAgentWatchBusy = false;
    webAgentWatch = setInterval(async () => {
      if (webAgentWatchBusy) return;
      webAgentWatchBusy = true;
      try {
        const s = await webApi<{
          running?: boolean;
          mode?: string;
          dialog?: unknown;
          tabs?: WebTabItem[];
          viewportMode?: string;
          viewportZoom?: number;
          agentTouched?: number;
          agentTab?: string;
        }>('/api/browser/state', { cache: 'no-store' });
        const st = deps.getState();
        if (s.mode && s.mode !== st.webMode) deps.setState({ webMode: resolveWebMode(s) });
        if (s.dialog !== undefined) deps.setState({ webDialog: s.dialog || null });
        if (s.running && s.viewportMode) {
          const srvMode = normalizeWebDeviceMode(s.viewportMode);
          // 仅在服务端模式相对上次观测发生变化时同步到前端（如 Agent 调了 set_viewport），
          // 避免浏览器刚启动时的默认 auto 覆盖用户本地记忆的四态选择。
          if (lastServerViewportMode !== null && srvMode !== lastServerViewportMode && srvMode !== st.webDeviceMode) {
            deps.setState({ webDeviceMode: srvMode, webViewportKey: '' });
            try { localStorage.setItem('pawch.webDeviceMode', srvMode); } catch {}
          }
          lastServerViewportMode = srvMode;
          if (typeof s.viewportZoom === 'number' && Number.isFinite(s.viewportZoom)) {
            deps.setState({ webViewportZoom: s.viewportZoom });
          }
        }
        deps.setState({ allWebTabs: deps.uniqWebTabs(s.tabs) });
        deps.applyFilteredWebTabs(true);
        if (!deps.getState().webStateReady) {
          deps.setState({ webStateReady: true });
          webQueueViewport();
        }
        if (!s.agentTouched || Date.now() - s.agentTouched > 10000) return;
        if (s.agentTouched <= webAgentSeen) return;
        const agentTabObj = s.agentTab ? (s.tabs || []).find((t) => t.id === s.agentTab) : null;
        const curSid = String(deps.getState().currentSessionId || '');
        const tabSid = String(agentTabObj?.session_id || '');
        // 仅当本次 agent 浏览器操作属于当前会话（或无明确 session_id 的旧标签）时才自动拉起右侧栏「浏览器」标签，
        // 防止后台会话操作浏览器时串扰前台其他对话的右侧边栏。
        if (tabSid && tabSid !== curSid) return;
        webAgentSeen = s.agentTouched;
        deps.setState({ rightPanelOpen: true });
        deps.addRpTab({ key: 'web', kind: 'web', title: '浏览器' });
        const curActiveId = deps.getState().webActiveId;
        if (s.agentTab && s.agentTab !== curActiveId && agentTabObj) {
          deps.setState({ webActiveId: s.agentTab });
          if (document.activeElement !== document.querySelector('.web-address')) {
            deps.setState({ webAddress: agentTabObj.url === 'about:blank' ? '' : agentTabObj.url || '' });
          }
          webActivate(s.agentTab);
        }
      } catch {
      } finally {
        webAgentWatchBusy = false;
      }
    }, 2000);
  }

  function webStopAgentWatch() {
    if (webAgentWatch) {
      clearInterval(webAgentWatch);
      webAgentWatch = null;
    }
    stopModalRefresh();
  }

  function hasAgentWatch() {
    return !!webAgentWatch;
  }

  function webOnWindowResize() {
    webQueueViewport();
  }

  function webWatchRect(on: boolean) {
    const rootEl = document.querySelector('.app');
    const bodyEl = deps.getState().webBodyEl;
    if (on) {
      if (!webRectObs && typeof ResizeObserver !== 'undefined') {
        webRectObs = new ResizeObserver(() => webQueueViewport());
      }
      if (webRectObs) {
        if (bodyEl) webRectObs.observe(bodyEl);
        if (rootEl && rootEl !== bodyEl) webRectObs.observe(rootEl);
      }
      window.addEventListener('resize', webOnWindowResize);
    } else if (webRectObs) {
      if (bodyEl) webRectObs.unobserve(bodyEl);
      if (rootEl) webRectObs.unobserve(rootEl);
      window.removeEventListener('resize', webOnWindowResize);
    }
  }

  function webQueueViewport() {
    const st = deps.getState();
    if (st.rpWebDragSnap) return;
    if (st.rpResizing && st.webNative && st.winApi?.setWebRect) {
      webSyncViewport(true);
      return;
    }
    const now = Date.now();
    const wait = 16 - (now - webViewportLast);
    if (wait <= 0) {
      if (webViewportTimer) {
        clearTimeout(webViewportTimer);
        webViewportTimer = null;
      }
      webSyncViewport();
    } else if (!webViewportTimer) {
      webViewportTimer = setTimeout(() => {
        webViewportTimer = null;
        webSyncViewport();
      }, wait);
    }
  }

  function webSyncViewport(direct = false, force = false) {
    const st = deps.getState();
    if (!st.webActive || !st.webShowShot || st.rpTab !== 'web') return;
    if (st.rpWebDragSnap && !force) return;
    if (st.rpResizing && !st.webNative) return;
    if (!st.webStateReady) return;
    const el = st.webBodyEl;
    if (!el) return;
    const rect = clampWebViewport(el.getBoundingClientRect());
    const { x, y, w, h } = rect;
    if (!w || !h) return;
    if (st.shellModalLive) return;
    const device = normalizeWebDeviceMode(st.webDeviceMode);
    const layout = computeWebViewportRect(rect, device);
    const key = webViewportKeyOf(st.webActive.id, rect, device);
    if (key === st.webViewportKey && !force) return;
    deps.setState({ webViewportKey: key, webViewportZoom: layout.zoom });
    webViewportLast = Date.now();
    if ((st.rpResizing || direct) && st.webNative && st.webActive.shell_label && st.winApi?.setWebRect) {
      st.winApi
        .setWebRect(st.webActive.shell_label, layout.x, layout.y, layout.w, layout.h, layout.zoom)
        .catch(() => {
          deps.setState({ webViewportKey: '' });
        });
      return;
    }
    webApi<{ skipped?: string; zoom?: number; device?: string }>('/api/browser/viewport', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id: st.webActive.id, x, y, w, h, device, native: !!st.webNative }),
    })
      .then((res) => {
        const cur = deps.getState();
        if (res && res.device) lastServerViewportMode = normalizeWebDeviceMode(res.device);
        if (res && typeof res.zoom === 'number' && Number.isFinite(res.zoom)) {
          deps.setState({ webViewportZoom: res.zoom });
        }
        if (res && res.skipped) deps.setState({ webViewportKey: '' });
        else if (!cur.rpResizing) deps.setState({ webShotT: cur.webShotT + 1 });
      })
      .catch(() => {
        deps.setState({ webViewportKey: '' });
      });
  }

  return {
    apiJson,
    webApi,
    inTauriShell,
    resolveWebMode,
    webMenuOverlay,
    webToggleMenu,
    webToggleDeviceMenu,
    webToggleRpAddMenu,
    webCloseMenu,
    shellModalOn,
    shellModalOff,
    shellSuppressSync,
    webActivate,
    webNotifyHidden,
    loadWebState,
    webStartAgentWatch,
    webStopAgentWatch,
    hasAgentWatch,
    webWatchRect,
    webQueueViewport,
    webSyncViewport,
  };
}
