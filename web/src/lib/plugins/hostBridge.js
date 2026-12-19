import { tick } from 'svelte';
import { normPath } from '../format.js';

export function pluginAssetUrl(name, file) {
  return `/plugins/${encodeURIComponent(name)}/${String(file).split('/').map(encodeURIComponent).join('/')}`;
}

export function extTip(e) {
  const parts = [];
  if (e.version) parts.push(`v${e.version}`);
  if (e.dir) parts.push(e.dir);
  if (e.tools?.length) parts.push(`工具: ${e.tools.map((t) => `wasm__${e.name}__${t[0] ?? t.name}`).join('、')}`);
  if (e.mount) parts.push(`界面: host 模块 ${e.mount}`);
  return parts.join('\n');
}

export function sandboxProbeTip(p) {
  return (p.results || []).map((r) => `${r.ok ? '✓' : '✗'} ${r.name}${r.detail ? '：' + r.detail : ''}`).join('\n');
}

export function extInitPayloadOf(state, ext) {
  return {
    version: state.appVersion?.version || '',
    root: state.appVersion?.root || '',
    theme: state.theme,
    theme_mode: state.themeMode,
    selStyle: state.selStyle,
    sessionId: state.currentSessionId,
    title: state.displayTitle,
    ext: ext ? { name: ext.name, title: ext.title } : null,
  };
}

export function createHostBridge({
  getState,
  setState,
  applyWorkspace,
  startNewSession,
  resetComposerHeight,
  setTerminalOpen,
  confirmAsk,
  closeRpTab,
  loadExt,
  hostExtCall,
  importModule = (url) => import(/* @vite-ignore */ url),
}) {
  const hostExtInstalls = new Map(); // name -> { key, dispose }
  let hostExtSyncSeq = 0;
  let hostExtRetryQueued = false;

  function scheduleHostExtRetry() {
    if (hostExtRetryQueued) return;
    hostExtRetryQueued = true;
    queueMicrotask(() => {
      hostExtRetryQueued = false;
      void syncHostExtInstalls();
    });
  }

  async function createPluginSession({ workspace: ws, text }) {
    try {
      const { workspace, composerInputEl } = getState();
      if (ws && normPath(ws).toLowerCase() !== normPath(workspace).toLowerCase()) {
        await applyWorkspace(ws);
        if (normPath(getState().workspace).toLowerCase() !== normPath(ws).toLowerCase()) {
          return { ok: false, error: `没能切换到工作区：${ws}` };
        }
      }
      await startNewSession();
      if (text) {
        setState({ input: text });
        await tick();
        resetComposerHeight();
        composerInputEl?.focus();
      }
      setState({ pluginMakerOpen: false, settingsOpen: false });
      return { ok: true };
    } catch (e) {
      return { ok: false, error: String(e.message || e) };
    }
  }

  function openExt(e, _slotEvent) {
    if (!e || !e.mount) return;
    setState({
      extCurrent: e,
      extMsg: '',
      extOpen: true,
      settingsOpen: false,
      rightPanelOpen: false,
      extReloadSeq: (getState().extReloadSeq || 0) + 1,
    });
    setTerminalOpen(false);
  }

  async function toggleExt(e) {
    try {
      const on = e.feature ? e.feature_on === true : e.enabled !== false;
      const r = await fetch('/api/plugins/toggle', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: e.name, enabled: !on }),
      }).then((res) => res.json());
      if (r.plugins) {
        setState({ extList: r.plugins });
        syncHostExtInstalls();
      }
      const { extCurrent } = getState();
      if (on && extCurrent && extCurrent.name === e.name) setState({ extOpen: false });
    } catch (err) {
      setState({ extMsg: `切换失败: ${err.message || err}` });
    }
  }

  async function promoteExt(e) {
    try {
      const r = await fetch('/api/plugins/promote', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: e.name }),
      }).then((res) => res.json());
      if (r.error) setState({ extMsg: `转正失败: ${r.error}` });
      else setState({ extMsg: `已转正「${e.title || e.name}」（来源已改为 user，重启后仍在）` });
      if (r.plugins) {
        setState({ extList: r.plugins });
        syncHostExtInstalls();
      }
    } catch (err) {
      setState({ extMsg: `转正失败: ${err.message || err}` });
    }
  }

  async function discardExt(e) {
    if (!(await confirmAsk(`丢弃草稿插件「${e.title || e.name}」？内存内容将立即消失。`))) return;
    try {
      const r = await fetch(`/api/plugins/draft?name=${encodeURIComponent(e.name)}`, { method: 'DELETE' }).then((res) => res.json());
      if (r.error) setState({ extMsg: `丢弃失败: ${r.error}` });
      else setState({ extMsg: `已丢弃「${e.title || e.name}」` });
      if (r.plugins) {
        setState({ extList: r.plugins });
        syncHostExtInstalls();
      }
    } catch (err) {
      setState({ extMsg: `丢弃失败: ${err.message || err}` });
    }
  }

  async function removeExt(e) {
    if (!(await confirmAsk(`删除插件「${e.title || e.name}」？\n插件目录与全部文件会一并删除，不可恢复。`))) return;
    try {
      const r = await fetch('/api/plugins/remove', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: e.name }),
      }).then((res) => res.json());
      if (r.error) {
        setState({ extMsg: `删除失败: ${r.error}` });
        return;
      }
      setState({ extMsg: `已删除插件「${e.title || e.name}」（目录 ${r.dir || ''}）` });
      closeRpTab('ext:' + e.name);
      const { extCurrent } = getState();
      if (extCurrent && extCurrent.name === e.name) setState({ extOpen: false });
      if (r.plugins) {
        setState({ extList: r.plugins });
        syncHostExtInstalls();
      } else {
        await loadExt();
      }
    } catch (err) {
      setState({ extMsg: `删除失败: ${err.message || err}` });
    }
  }

  async function syncHostExtInstalls() {
    const my = ++hostExtSyncSeq;
    const { extList } = getState();
    const wanted = new Map(
      (extList || [])
        .filter((e) => e && e.enabled !== false && e.ok && e.install)
        .map((e) => [e.name, e])
    );
    for (const [name, rec] of hostExtInstalls) {
      const e = wanted.get(name);
      if (!e || e.install !== rec.key) {
        try { await rec.dispose?.(); } catch {}
        if (hostExtInstalls.get(name) === rec) {
          hostExtInstalls.delete(name);
        }
        if (my !== hostExtSyncSeq) {
          scheduleHostExtRetry();
          return;
        }
      }
    }
    for (const [name, e] of wanted) {
      if (hostExtInstalls.has(name)) continue;
      const rec = { key: e.install, dispose: null };
      hostExtInstalls.set(name, rec);
      try {
        const base = (f) => pluginAssetUrl(name, f);
        const links = [];
        if (e.style) {
          const link = document.createElement('link');
          link.rel = 'stylesheet';
          link.href = base(e.style);
          document.head.appendChild(link);
          links.push(link);
        }
        const mod = await importModule(base(e.install));
        if (my !== hostExtSyncSeq) {
          for (const l of links) l.remove();
          if (hostExtInstalls.get(name) === rec) {
            hostExtInstalls.delete(name);
          }
          scheduleHostExtRetry();
          return;
        }
        if (mod.install) {
          const disposers = [];
          const makeEntry = (item = {}, cls = 'plugin-entry') => {
            const b = document.createElement('button');
            b.type = 'button';
            b.className = cls;
            b.title = item.title || e.title || e.name;
            if (item.icon) {
              const img = document.createElement('img');
              img.src = base(item.icon);
              img.alt = '';
              img.style.width = '16px';
              img.style.height = '16px';
              b.appendChild(img);
            }
            if (item.html) b.insertAdjacentHTML('beforeend', String(item.html));
            else b.appendChild(document.createTextNode(item.title || e.title || e.name));
            if (item.order != null) b.style.order = String(item.order);
            const hasXY = item.x != null || item.y != null;
            if (hasXY) {
              const posKey = `pawchPluginTopbar:${e.name}:${item.id || 'default'}`;
              let saved = {};
              try { saved = JSON.parse(localStorage.getItem(posKey) || '{}') || {}; } catch {}
              b.style.position = 'fixed';
              b.style.left = Number(saved.x ?? item.x ?? 0) + 'px';
              b.style.top = Number(saved.y ?? item.y ?? 0) + 'px';
              b.style.zIndex = String(Number(item.z) || 40);
              if (item.w != null) b.style.width = Number(item.w) + 'px';
              if (item.h != null) b.style.height = Number(item.h) + 'px';
              if (item.draggable !== false) {
                let sx = 0, sy = 0, ox = 0, oy = 0, drag = false;
                b.addEventListener('pointerdown', (ev) => {
                  if (ev.button !== 0) return;
                  drag = true; sx = ev.clientX; sy = ev.clientY; ox = b.offsetLeft; oy = b.offsetTop;
                  b.setPointerCapture(ev.pointerId);
                });
                b.addEventListener('pointermove', (ev) => {
                  if (!drag) return;
                  b.style.left = Math.max(0, ox + ev.clientX - sx) + 'px';
                  b.style.top = Math.max(0, oy + ev.clientY - sy) + 'px';
                });
                const end = () => {
                  if (!drag) return;
                  drag = false;
                  try { localStorage.setItem(posKey, JSON.stringify({ x: b.offsetLeft, y: b.offsetTop })); } catch {}
                };
                b.addEventListener('pointerup', end);
                b.addEventListener('pointercancel', end);
              }
            }
            b.onclick = () => { if (typeof item.onClick === 'function') item.onClick(ctx); else ctx.open(); };
            return b;
          };
          const attachTo = (selector, item, cls) => {
            let btn = null;
            const sync = () => {
              const host = document.querySelector(selector);
              if (!host) {
                if (btn) btn.remove();
                btn = null;
                return;
              }
              if (!btn || !btn.isConnected || btn.parentElement !== host) {
                if (btn) btn.remove();
                btn = makeEntry(item, cls);
                host.appendChild(btn);
                if (item.order != null) btn.style.order = String(item.order);
              }
            };
            sync();
            const mo = new MutationObserver(sync);
            mo.observe(document.body, { childList: true, subtree: true });
            return () => { mo.disconnect(); if (btn) btn.remove(); };
          };
          const attachSidebarRow = (item = {}) => {
            let btn = null;
            const anchored = item.anchor != null || item.index != null;
            const sync = () => {
              const scroll = document.querySelector('.side-scroll');
              if (!scroll) {
                if (btn) btn.remove();
                btn = null;
                return;
              }
              if (!btn || !btn.isConnected) {
                if (btn) btn.remove();
                btn = makeEntry(item, 'plugin-side-row');
              }
              if (!anchored) {
                const host = scroll.querySelector('#pawch-plugin-rows');
                if (!host) return;
                if (btn.parentElement !== host) host.appendChild(btn);
                return;
              }
              let anchor = null;
              const a = item.anchor == null ? '' : String(item.anchor);
              if (a === 'current' || a === 'active') {
                anchor = scroll.querySelector('.conv.active');
              }
              const sid = a.startsWith('session:') ? a.slice('session:'.length) : a;
              if (!anchor && sid && sid !== 'current' && sid !== 'active') {
                try {
                  anchor = scroll.querySelector(`.conv[data-sid="${CSS.escape(sid)}"]`);
                } catch {
                  anchor = null;
                }
              }
              if (!anchor && item.index != null) {
                const rows = [...scroll.children].filter((el) => el.classList && (el.classList.contains('conv') || el.classList.contains('proj')));
                anchor = rows[Math.max(0, Number(item.index) || 0)] || null;
              }
              if (anchor) {
                if (btn.parentElement !== scroll || btn.nextSibling !== anchor) scroll.insertBefore(btn, anchor);
              } else if (btn.parentElement !== scroll) {
                scroll.appendChild(btn);
              }
            };
            sync();
            const mo = new MutationObserver(sync);
            mo.observe(document.body, { childList: true, subtree: true });
            return () => { mo.disconnect(); if (btn) btn.remove(); };
          };
          const ctx = {
            ext: { name: e.name, title: e.title, version: e.version },
            placements: e.placements || [],
            root: document.body,
            get session() { return getState().currentSessionId; },
            get workspace() { return getState().workspace; },
            get theme() { return document.documentElement.dataset.theme || 'dark'; },
            api: (url, opts) => fetch(url, opts),
            call: (method, params) => hostExtCall(e, method, params),
            open: () => openExt(e),
            addSidebarRow: (item = {}) => attachSidebarRow(item),
            addSettingsNav: (item = {}) => attachTo('#pawch-plugin-settings-nav', item),
            addTopbarButton: (item = {}) => attachTo('.chat-head', item),
            float: (item = {}) => {
              const key = `pawchPluginFloat:${e.name}:${item.id || 'default'}`;
              let saved = {};
              try { saved = JSON.parse(localStorage.getItem(key) || '{}') || {}; } catch {}
              const box = document.createElement('div');
              box.className = 'plugin-float';
              const x = Number(saved.x ?? item.x ?? 80);
              const y = Number(saved.y ?? item.y ?? 80);
              const w = Number(saved.w ?? item.w ?? 360);
              const h = Number(saved.h ?? item.h ?? 260);
              box.style.cssText = `left:${x}px;top:${y}px;width:${w}px;height:${h}px;z-index:${Number(item.z) || 50};`;
              if (item.resizable !== false) box.style.resize = 'both';
              const bar = document.createElement('div');
              bar.className = 'plugin-float-bar';
              bar.textContent = item.title || e.title || e.name;
              const xbtn = document.createElement('button');
              xbtn.type = 'button';
              xbtn.className = 'plugin-float-x';
              xbtn.textContent = '×';
              let ro = null;
              const close = () => { try { ro?.disconnect(); } catch {} box.remove(); };
              xbtn.onclick = close;
              bar.appendChild(xbtn);
              const body = document.createElement('div');
              body.className = 'plugin-float-body';
              box.appendChild(bar);
              box.appendChild(body);
              document.body.appendChild(box);
              if (item.draggable !== false) {
                let sx = 0, sy = 0, ox = 0, oy = 0, drag = false;
                bar.addEventListener('pointerdown', (ev) => {
                  if (ev.button !== 0 || ev.target === xbtn) return;
                  drag = true; sx = ev.clientX; sy = ev.clientY; ox = box.offsetLeft; oy = box.offsetTop;
                  bar.setPointerCapture(ev.pointerId);
                });
                bar.addEventListener('pointermove', (ev) => {
                  if (!drag) return;
                  box.style.left = Math.max(0, ox + ev.clientX - sx) + 'px';
                  box.style.top = Math.max(0, oy + ev.clientY - sy) + 'px';
                });
                const end = () => {
                  if (!drag) return;
                  drag = false;
                  try { localStorage.setItem(key, JSON.stringify({ x: box.offsetLeft, y: box.offsetTop, w: box.offsetWidth, h: box.offsetHeight })); } catch {}
                };
                bar.addEventListener('pointerup', end);
                bar.addEventListener('pointercancel', end);
              }
              if (item.resizable !== false && typeof ResizeObserver !== 'undefined') {
                ro = new ResizeObserver(() => {
                  try { localStorage.setItem(key, JSON.stringify({ x: box.offsetLeft, y: box.offsetTop, w: box.offsetWidth, h: box.offsetHeight })); } catch {}
                });
                ro.observe(box);
              }
              return { root: body, box, close, dispose: close };
            },
            addStyle: (href) => {
              const link = document.createElement('link');
              link.rel = 'stylesheet';
              link.href = base(href);
              document.head.appendChild(link);
              return () => link.remove();
            },
            when: (selector, cb) => {
              const run = () => {
                const el = document.querySelector(selector);
                return el ? cb(el) : null;
              };
              const hit = run();
              if (hit) {
                if (typeof hit === 'function') disposers.push(hit);
                return hit;
              }
              const mo = new MutationObserver(() => {
                const r = run();
                if (r) { mo.disconnect(); if (typeof r === 'function') disposers.push(r); }
              });
              mo.observe(document.body, { childList: true, subtree: true });
              return () => mo.disconnect();
            },
            dispose: (fn) => { if (typeof fn === 'function') disposers.push(fn); },
            onDispose: (fn) => { if (typeof fn === 'function') disposers.push(fn); },
          };
          const ret = await mod.install(ctx);
          if (typeof ret === 'function') disposers.push(ret);
          for (const l of links) disposers.push(() => l.remove());
          const disposeFn = async () => {
            try { await mod.uninstall?.(); } catch {}
            for (const d of disposers.reverse()) { try { await d(); } catch {} }
          };
          if (my !== hostExtSyncSeq) {
            await disposeFn();
            if (hostExtInstalls.get(name) === rec) {
              hostExtInstalls.delete(name);
            }
            scheduleHostExtRetry();
            return;
          }
          rec.dispose = disposeFn;
        } else {
          for (const l of links) l.remove();
        }
      } catch (err) {
        if (hostExtInstalls.get(name) === rec) {
          hostExtInstalls.delete(name);
        }
        console.error(`[plugin:${name}] install 失败`, err);
        setState({ extMsg: `插件 ${name} 安装脚本失败：${err && err.message ? err.message : err}` });
      }
    }
  }

  function extInitPayload(ext) {
    return extInitPayloadOf(getState(), ext);
  }

  return {
    hostExtInstalls,
    createPluginSession,
    openExt,
    toggleExt,
    promoteExt,
    discardExt,
    removeExt,
    syncHostExtInstalls,
    extInitPayload,
  };
}
