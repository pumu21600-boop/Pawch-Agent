import { tick } from 'svelte';
import { requestJson } from '../api';
import { resolveWebModeFrom, clampWebViewport, webViewportKeyOf } from './webBrowserController.js';

export interface WebTabItem {
  id: string;
  url?: string;
  shell_label?: string;
  [k: string]: unknown;
}

export interface WebShellControllerDeps {
  getState: () => {
    webNative: boolean;
    webActive: WebTabItem | null;
    webActiveId: string;
    webMode: string;
    webMenuOpen: boolean;
    webStateReady: boolean;
    webBodyEl: HTMLElement | null;
    rpTab: string;
    rightPanelOpen: boolean;
    rpResizing: boolean;
    rpWebDragSnap: boolean;
    shellModalLive: boolean;
    webViewportKey: string;
    webShotT: number;
    browserOn: boolean;
    winApi: { setWebRect?: (label: string, x: number, y: number, w: number, h: number) => Promise<unknown> } | null;
  };
  setState: (patch: Partial<{
    webMenuOpen: boolean;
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
    webViewportKey: string;
    webShotT: number;
  }>) => void;
  uniqWebTabs: (list: unknown) => WebTabItem[];
  applyFilteredWebTabs: (keepActive?: boolean) => { act?: WebTabItem | null };
  addRpTab: (tab: { key: string; kind: string; title: string }) => void;
}

export function createWebShellController(deps: WebShellControllerDeps) {
  let shellSuppressSent = false;
  let webAgentWatch: ReturnType<typeof setInterval> | null = null;
  let webAgentSeen = 0;
  let webViewportTimer: ReturnType<typeof setTimeout> | null = null;
  let webViewportLast = 0;
  let webRectObs: ResizeObserver | null = null;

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
      deps.setState({ webMenuOpen: !s.webMenuOpen });
      return;
    }
    const p = document.querySelector('.right-panel');
    if (!p || !btn) return;
    const pr = p.getBoundingClientRect();
    const br = btn.getBoundingClientRect();
    webMenuOverlay({
      toggle: true,
      panel: { x: pr.x, y: pr.y, w: pr.width, h: pr.height },
      anchor: { x: br.x, y: br.y, w: br.width, h: br.height },
    });
  }

  function webCloseMenu() {
    if (deps.getState().webNative) webMenuOverlay({ open: false });
    deps.setState({ webMenuOpen: false });
  }

  function shellModalOn() {
    const st = deps.getState();
    if (!st.webNative || !st.webActive || st.rpTab !== 'web' || st.shellModalLive) return;
    deps.setState({ shellModalLive: true, webShotT: st.webShotT + 1 });
    let sent = false;
    const apply = () => {
      if (sent) return;
      sent = true;
      if (!deps.getState().shellModalLive) return;
      shellSuppressSent = true;
      deps.setState({ webViewportKey: '' });
      webApi('/api/browser/shell-suppress', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ on: true }),
      }).catch(() => {});
    };
    tick().then(() => {
      const bodyEl = deps.getState().webBodyEl;
      const img = bodyEl && (bodyEl.querySelector('img.web-shot') as HTMLImageElement | null);
      if (!img || img.complete) return apply();
      img.addEventListener('load', apply, { once: true });
      img.addEventListener('error', apply, { once: true });
      setTimeout(apply, 200);
    });
  }

  async function shellModalOff() {
    if (!shellSuppressSent && !deps.getState().shellModalLive) return;
    if (shellSuppressSent) {
      shellSuppressSent = false;
      try {
        await webApi('/api/browser/shell-suppress', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ on: false }),
        });
        await new Promise((r) => setTimeout(r, 60));
      } catch {
        /* 服务端失败也照常切回 */
      }
    }
    if (document.querySelector('.modal-backdrop, .rp-add-menu, .galaxy')) return;
    deps.setState({ shellModalLive: false, webViewportKey: '' });
    webSyncViewport();
  }

  function shellSuppressSync() {
    const has = !!document.querySelector('.modal-backdrop, .rp-add-menu, .galaxy');
    const live = deps.getState().shellModalLive;
    if (has && !live) shellModalOn();
    else if (!has && live) shellModalOff();
  }

  function webActivate(id: string) {
    webApi('/api/browser/activate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id, native: !!deps.getState().webNative }),
    }).catch(() => {});
  }

  function webNotifyHidden() {
    deps.setState({ webViewportKey: '' });
    webApi('/api/browser/activate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id: '', native: !!deps.getState().webNative }),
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
      else if (st.webNative) webNotifyHidden();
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
          mode?: string;
          dialog?: unknown;
          tabs?: WebTabItem[];
          agentTouched?: number;
          agentTab?: string;
        }>('/api/browser/state', { cache: 'no-store' });
        const st = deps.getState();
        if (s.mode && s.mode !== st.webMode) deps.setState({ webMode: resolveWebMode(s) });
        if (s.dialog !== undefined) deps.setState({ webDialog: s.dialog || null });
        deps.setState({ allWebTabs: deps.uniqWebTabs(s.tabs) });
        deps.applyFilteredWebTabs(true);
        if (!deps.getState().webStateReady) {
          deps.setState({ webStateReady: true });
          webQueueViewport();
        }
        if (!s.agentTouched || Date.now() - s.agentTouched > 10000) return;
        if (s.agentTouched <= webAgentSeen) return;
        webAgentSeen = s.agentTouched;
        deps.setState({ rightPanelOpen: true });
        deps.addRpTab({ key: 'web', kind: 'web', title: '浏览器' });
        const curActiveId = deps.getState().webActiveId;
        if (s.agentTab && s.agentTab !== curActiveId && (s.tabs || []).some((t) => t.id === s.agentTab)) {
          deps.setState({ webActiveId: s.agentTab });
          const act = (s.tabs || []).find((t) => t.id === s.agentTab);
          if (act && document.activeElement !== document.querySelector('.web-address')) {
            deps.setState({ webAddress: act.url === 'about:blank' ? '' : act.url || '' });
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
    if (!st.webActive || st.rpTab !== 'web') return;
    if (st.rpWebDragSnap && !force) return;
    if (st.rpResizing && !st.webNative) return;
    if (!st.webStateReady) return;
    const el = st.webBodyEl;
    if (!el) return;
    const rect = clampWebViewport(el.getBoundingClientRect());
    const { x, y, w, h } = rect;
    if (!w || !h) return;
    if (st.shellModalLive) return;
    const key = webViewportKeyOf(st.webActive.id, rect);
    if (key === st.webViewportKey) return;
    deps.setState({ webViewportKey: key });
    webViewportLast = Date.now();
    if ((st.rpResizing || direct) && st.webNative && st.webActive.shell_label && st.winApi?.setWebRect) {
      st.winApi.setWebRect(st.webActive.shell_label, x, y, w, h).catch(() => {
        deps.setState({ webViewportKey: '' });
      });
      return;
    }
    webApi('/api/browser/viewport', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id: st.webActive.id, x, y, w, h, native: !!st.webNative }),
    })
      .then((res) => {
        const cur = deps.getState();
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
