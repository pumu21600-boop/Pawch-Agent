import { webNormalizeUrl } from '../format.js';

export function resolveWebModeFrom(state, isTauriShell) {
  const mode = state?.mode || 'headless';
  if (mode === 'headless' && state?.running === false && isTauriShell) return 'shell';
  return mode;
}

export function clampWebViewport(rect) {
  const w = Math.max(200, Math.min(1600, Math.round(rect.width)));
  const h = Math.max(200, Math.min(2400, Math.round(rect.height)));
  const x = Math.round(rect.left);
  const y = Math.round(rect.top);
  return { x, y, w, h };
}

export function webViewportKeyOf(id, rect) {
  return `${id}|${rect.x},${rect.y}|${rect.w}x${rect.h}`;
}

export function clampScrollDelta(dy) {
  return Math.max(-800, Math.min(800, dy || 0));
}

export function mapShotClickCoords(rect, naturalWidth, naturalHeight, clientX, clientY) {
  const nw = naturalWidth || 1280;
  const nh = naturalHeight || 900;
  return {
    x: Math.round(((clientX - rect.left) * nw) / rect.width),
    y: Math.round(((clientY - rect.top) * nh) / rect.height),
  };
}

export function createWebBrowserController({
  getState,
  setState,
  webApi,
  webCloseMenu,
  loadWebState,
  webActivate,
}) {
  let webScrollPending = 0;
  let webScrollTimer = null;

  async function webMenuAction(kind) {
    webCloseMenu();
    const { webActive } = getState();
    if (kind === 'close-all') {
      try {
        await webApi('/api/browser/close-all', { method: 'POST' });
        await loadWebState();
        setState({ webShotT: (getState().webShotT || 0) + 1 });
      } catch (e) {
        setState({ webError: String(e.message || e) });
      }
      return;
    }
    if (!webActive) return;
    try {
      await webApi(`/api/browser/${kind}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: webActive.id }),
      });
      if (kind === 'close-others') {
        await loadWebState();
        setState({ webShotT: (getState().webShotT || 0) + 1 });
      }
    } catch (e) {
      setState({ webError: String(e.message || e) });
    }
  }

  async function webDialogAction(accept) {
    const { webActive } = getState();
    if (!webActive) return;
    try {
      await webApi('/api/browser/dialog', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: webActive.id, accept }),
      });
      setState({ webDialog: null, webShotT: (getState().webShotT || 0) + 1 });
      await loadWebState();
    } catch (e) {
      setState({ webError: String(e.message || e) });
    }
  }

  async function webNewTab() {
    const { webBusy, webNative, currentSessionId } = getState();
    if (webBusy) return;
    setState({ webBusy: true, webError: '' });
    try {
      const r = await webApi('/api/browser/new', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ native: !!webNative, session_id: currentSessionId || undefined }),
      });
      if (r.id) setState({ webActiveId: r.id });
      else setState({ webError: r.error || '新建标签页失败' });
      await loadWebState(true);
      setState({ webShotT: (getState().webShotT || 0) + 1 });
    } catch (e) {
      setState({ webError: String(e.message || e) });
    }
    setState({ webBusy: false });
  }

  async function webOpenUrlInNewTab(url) {
    const norm = webNormalizeUrl(url);
    const { webBusy, webNative, currentSessionId } = getState();
    if (!norm || webBusy) return;
    setState({ webBusy: true, webError: '' });
    try {
      const r = await webApi('/api/browser/new', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url: norm, native: !!webNative, session_id: currentSessionId || undefined }),
      });
      if (r.id) setState({ webActiveId: r.id, webAddress: norm });
      else setState({ webError: r.error || '打开新标签页失败' });
      await loadWebState(true);
      setState({ webShotT: (getState().webShotT || 0) + 1 });
    } catch (e) {
      setState({ webError: String(e.message || e) });
    }
    setState({ webBusy: false });
  }

  async function webCloseTab(id) {
    setState({ webBusy: true, webError: '' });
    try {
      await webApi(`/api/browser/tab?id=${encodeURIComponent(id)}`, { method: 'DELETE' });
      await loadWebState();
      setState({ webShotT: (getState().webShotT || 0) + 1 });
    } catch {}
    setState({ webBusy: false });
  }

  function selectWebTab(t) {
    const { webBusy } = getState();
    const patch = {
      webActiveId: t.id,
      webShotT: (getState().webShotT || 0) + 1,
    };
    if (!webBusy) patch.webAddress = t.url === 'about:blank' ? '' : t.url || '';
    setState(patch);
    webActivate(t.id);
  }

  async function webGo() {
    const { webAddress, webBusy, webActive, webNative, currentSessionId } = getState();
    const url = webNormalizeUrl(webAddress);
    if (!url || webBusy) return;
    setState({ webBusy: true, webError: '' });
    try {
      if (!webActive || !webActive.url || webActive.url === 'about:blank') {
        const r = await webApi('/api/browser/new', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ url, native: !!webNative, session_id: currentSessionId || undefined }),
        });
        if (r.id) setState({ webActiveId: r.id });
        else setState({ webError: r.error || '打开网页失败' });
      } else {
        const r = await webApi('/api/browser/navigate', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ id: webActive.id, url, native: !!webNative }),
        });
        if (r.error) setState({ webError: r.error });
      }
      setState({ webShotT: (getState().webShotT || 0) + 1 });
      await loadWebState();
    } catch (e) {
      setState({ webError: String(e.message || e) });
    }
    setState({ webBusy: false });
  }

  async function webAction(action) {
    const { webActive, webBusy } = getState();
    if (!webActive || webBusy) return;
    setState({ webBusy: true });
    try {
      await webApi(`/api/browser/${action}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: webActive.id }),
      });
      setState({ webShotT: (getState().webShotT || 0) + 1 });
      await loadWebState();
    } catch {}
    setState({ webBusy: false });
  }

  async function webShotClick(d) {
    const { webActive, webBusy } = getState();
    if (!webActive || webBusy) return;
    const rect = d.el.getBoundingClientRect();
    const { x, y } = mapShotClickCoords(rect, d.el.naturalWidth, d.el.naturalHeight, d.x, d.y);
    setState({ webBusy: true });
    try {
      await webApi('/api/browser/click', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: webActive.id, x, y }),
      });
      setState({ webShotT: (getState().webShotT || 0) + 1 });
      await loadWebState();
    } catch {}
    setState({ webBusy: false });
  }

  function webShotWheel(d) {
    const { webActive } = getState();
    const dy = clampScrollDelta(d.deltaY);
    if (!dy || !webActive) return;
    webScrollPending += dy;
    if (webScrollTimer) return;
    webScrollTimer = setTimeout(() => {
      webScrollTimer = null;
      const batch = webScrollPending;
      webScrollPending = 0;
      const st = getState();
      if (!batch || !st.webActive || st.webBusy) return;
      webApi('/api/browser/scroll', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: st.webActive.id, deltaY: batch }),
      })
        .then(() => {
          setState({ webShotT: (getState().webShotT || 0) + 1 });
        })
        .catch(() => {});
    }, 120);
  }

  return {
    webMenuAction,
    webDialogAction,
    webNewTab,
    webOpenUrlInNewTab,
    webCloseTab,
    selectWebTab,
    webGo,
    webAction,
    webShotClick,
    webShotWheel,
  };
}
