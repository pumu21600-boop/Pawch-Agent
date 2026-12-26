// 右侧面板拖拽调宽、标签页增删切换、文件预览缓存/编辑/保存、作用域重置与基线重拍控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { ApiError, apiFetchOk, apiGet, apiPost } from '../api';

export interface RightPanelTab {
  key: string;
  kind: string;
  name?: string;
  title?: string;
  path?: string;
  [k: string]: unknown;
}

export interface PreviewCacheEntry {
  loading?: boolean;
  error?: string;
  content?: string;
  editing?: boolean;
  draft?: string;
  base?: string;
  editNote?: string;
  savedAt?: string;
  saving?: boolean;
  rev?: number;
  diffTool?: unknown;
  [k: string]: unknown;
}

export interface RightPanelState {
  rpTabs: RightPanelTab[];
  rpTab: string;
  rightPanelOpen: boolean;
  terminalOpen: boolean;
  rpWidth: number;
  rpResizing: boolean;
  rpWebDragSnap: boolean;
  rpStripEl: HTMLElement | null;
  rpPreviewCache: Record<string, PreviewCacheEntry>;
  webNative: boolean;
  webActive: { shell_label?: string; [k: string]: unknown } | null;
  webShowShot: boolean;
  shellModalLive: boolean;
  webBodyEl: HTMLElement | null;
  webShotT: number;
  winApi: { setWebRect?: (label: string, x: number, y: number, w: number, h: number) => Promise<unknown> } | null;
  browserOn?: boolean;
  androidOn: boolean;
  currentSessionId: string;
}

export interface RightPanelDeps {
  RP_BUILTIN: RightPanelTab[];
  getState: () => RightPanelState;
  setRpTabs: (v: RightPanelTab[]) => void;
  setRpTab: (v: string) => void;
  setRpAddOpen: (v: boolean) => void;
  setRightPanelOpen: (v: boolean) => void;
  setTerminalOpen: (v: boolean) => void;
  setRpWidth: (v: number) => void;
  setRpResizing: (v: boolean) => void;
  setRpWebDragSnap: (v: boolean) => void;
  setRpPreviewPath: (v: string) => void;
  setRpPreviewCache: (v: Record<string, PreviewCacheEntry>) => void;
  setWebShotT: (v: number) => void;
  setWebViewportKey: (v: string) => void;
  webSyncViewport: (immediate?: boolean, force?: boolean) => void;
  setRvBaseline: (v: string) => void;
  setRvSource?: (v: string) => void;
  setRvTaskEnd: (v: string) => void;
  setRvOverview: (v: null) => void;
  setRvCumBase: (v: string) => void;
  setRvFiles: (v: unknown[]) => void;
  setRvOpen: (v: Record<string, boolean>) => void;
  setRvDiff: (v: Record<string, unknown>) => void;
  setRvWarn: (v: string) => void;
  setRpFiles: (v: unknown[]) => void;
  setRpSelPath: (v: string) => void;
  setArtMenu: (v: null) => void;
  setRpArtifactsNote: (v: string) => void;
  setRpBackfilled: (v: boolean) => void;
  setRpWarn: (v: string) => void;
  setManualBaseline: (v: string) => void;
  setRpStale: (v: boolean) => void;
  setRvStale: (v: boolean) => void;
  setRpStaleClosed: (v: boolean) => void;
  setRvStaleClosed: (v: boolean) => void;
  setRpStaleErr: (v: string) => void;
  setRvStaleErr: (v: string) => void;
  tick: () => Promise<void>;
  loadArtifacts: () => void;
  refreshGitPane: (immediate?: boolean) => void;
  loadWebState: () => void;
  confirmAsk: (msg: string) => Promise<boolean>;
  forgetPreviewDraft: (path: string) => void;
  restorePreviewDraft: (path: string, content: string) => void;
  touchMapKey: <T>(map: Record<string, T>, key: string, val: T) => Record<string, T>;
  prunePreviewCache: <T>(map: Record<string, T>, openPaths: string[]) => Record<string, T>;
  previewKind: (path: string) => string;
  previewTruncated: (content: string) => boolean;
  rpOpenExtByName: (name: string) => void;
}

export function createRightPanelController(deps: RightPanelDeps) {
  let rpDragSeq = 0;

  function rpSet(path: string, patch: Partial<PreviewCacheEntry>) {
    const s = deps.getState();
    const merged: PreviewCacheEntry = { ...(s.rpPreviewCache[path] || {}), ...patch };
    const openPaths = (s.rpTabs || []).filter((t) => t && t.kind === 'file' && t.path).map((t) => t.path!);
    deps.setRpPreviewCache(deps.prunePreviewCache(deps.touchMapKey(s.rpPreviewCache, path, merged), openPaths));
  }

  async function loadPreview(path: string, force = false) {
    const kind = deps.previewKind(path);
    const hit = deps.getState().rpPreviewCache[path];
    if (hit && !hit.loading && !hit.error && hit.content !== undefined && !force) return;
    const prevRev = hit?.rev || 0;
    const rev = Date.now() > prevRev ? Date.now() : prevRev + 1;
    rpSet(path, {
      loading: true,
      error: '',
      editing: false,
      draft: '',
      base: '',
      editNote: '',
      savedAt: '',
      rev,
    });
    if (kind === 'image' || kind === 'pdf') {
      rpSet(path, { loading: false, content: '', error: '' });
      return;
    }
    if (kind === 'media') {
      try {
        await apiFetchOk(`/api/workspace/raw?path=${encodeURIComponent(path)}`, {
          headers: { Range: 'bytes=0-0' },
        });
        if (deps.getState().rpPreviewCache[path]?.rev !== rev) return;
      } catch (e: unknown) {
        if (deps.getState().rpPreviewCache[path]?.rev !== rev) return;
        const msg =
          e instanceof ApiError
            ? e.message
            : `读取失败: ${e instanceof Error ? e.message : String(e)}`;
        rpSet(path, { loading: false, content: '', error: msg });
        return;
      }
      rpSet(path, { loading: false, content: '', error: '' });
      return;
    }
    try {
      if (kind === 'docx' || kind === 'xlsx' || kind === 'pptx') {
        rpSet(path, { loading: false, content: '', error: '' });
        return;
      }
      const url =
        kind === 'doc'
          ? `/api/workspace/doc?path=${encodeURIComponent(path)}`
          : `/api/workspace/file?path=${encodeURIComponent(path)}`;
      const r = await apiGet<{
        ok?: boolean;
        text?: string;
        content?: string;
        error?: string;
      }>(url);
      if (deps.getState().rpPreviewCache[path]?.rev !== rev) return;
      const content = r.ok ? (kind === 'doc' ? r.text || '' : r.content || '') : '';
      rpSet(path, { loading: false, content, error: r.ok ? '' : r.error || '读取失败' });
      if (r.ok && kind === 'text' && content && !deps.previewTruncated(content)) {
        deps.restorePreviewDraft(path, content);
      }
    } catch (e: unknown) {
      if (deps.getState().rpPreviewCache[path]?.rev !== rev) return;
      rpSet(path, { loading: false, content: '', error: e instanceof Error ? e.message : String(e) });
    }
  }

  function startEditPreview(path: string) {
    const base = (deps.getState().rpPreviewCache[path] || {}).content || '';
    rpSet(path, { editing: true, draft: base, base, editNote: '', error: '' });
  }

  function cancelEditPreview(path: string) {
    rpSet(path, { editing: false, draft: '', base: '', editNote: '' });
    deps.forgetPreviewDraft(path);
  }

  async function savePreview(path: string) {
    const hit = deps.getState().rpPreviewCache[path] || {};
    if (hit.saving) return;
    rpSet(path, { saving: true, error: '' });
    try {
      const r = await apiPost<{ ok?: boolean; error?: string }>('/api/workspace/file', {
        path,
        content: hit.draft || '',
      });
      if (!r.ok) {
        rpSet(path, { saving: false, error: r.error || '保存失败' });
        return;
      }
      deps.forgetPreviewDraft(path);
      rpSet(path, {
        saving: false,
        content: hit.draft || '',
        editing: false,
        draft: '',
        base: '',
        editNote: '',
        savedAt: new Date().toLocaleTimeString('zh-CN', { hour12: false }),
      });
    } catch (e: unknown) {
      rpSet(path, { saving: false, error: e instanceof Error ? e.message : String(e) });
    }
  }

  function activateRpTab(key: string, reload = true) {
    deps.setRpTab(key);
    deps.setRpAddOpen(false);
    void deps.tick().then(() => {
      const strip = deps.getState().rpStripEl;
      const el = strip && (strip.querySelector('.rp-tab.active') as HTMLElement | null);
      if (!strip || !el) return;
      const left = el.offsetLeft;
      const right = left + el.offsetWidth;
      if (left < strip.scrollLeft) strip.scrollLeft = Math.max(0, left - 8);
      else if (right > strip.scrollLeft + strip.clientWidth) strip.scrollLeft = right - strip.clientWidth + 8;
    });
    const t = deps.getState().rpTabs.find((x) => x.key === key);
    if (!t) return;
    if (t.kind === 'artifacts') deps.loadArtifacts();
    if (t.kind === 'git' && reload) deps.refreshGitPane(true);
    if (t.kind === 'web') deps.loadWebState();
    if (t.kind === 'file' && t.path) void loadPreview(t.path);
  }

  function addRpTab(p: { key: string; kind: string; name?: string; title?: string }) {
    const { rpTabs } = deps.getState();
    if (p.kind === 'git') deps.setRvSource?.('work');
    if (!rpTabs.some((t) => t.key === p.key)) {
      deps.setRpTabs([...rpTabs, { key: p.key, kind: p.kind, name: p.name, title: p.title }]);
    }
    activateRpTab(p.key);
  }

  function isTabVisible(t: RightPanelTab, s: RightPanelState) {
    if (t.kind === 'web') return s.browserOn !== false;
    if (t.kind === 'android') return s.androidOn;
    return true;
  }

  async function closeRpTab(key: string) {
    const s = deps.getState();
    const i = s.rpTabs.findIndex((t) => t.key === key);
    if (i < 0) return;
    const t = s.rpTabs[i];
    const c = t.kind === 'file' && t.path ? s.rpPreviewCache[t.path] : null;
    if (c && c.editing && (c.draft || '') !== (c.content || '')) {
      const ok = await deps.confirmAsk(`「${t.title || t.path}」有未保存的修改，仍要关闭？`);
      if (!ok) return;
      if (t.path) deps.forgetPreviewDraft(t.path);
    }
    const cur = deps.getState();
    const visibleBefore = cur.rpTabs.filter((x) => isTabVisible(x, cur));
    const visIdx = visibleBefore.findIndex((x) => x.key === key);
    const rest = cur.rpTabs.filter((x) => x.key !== key);
    const visibleRest = rest.filter((x) => isTabVisible(x, cur));
    deps.setRpTabs(rest);
    if (visibleRest.length === 0) {
      deps.setRpTab('');
      deps.setRpAddOpen(false);
      deps.setRightPanelOpen(false);
      return;
    }
    if (cur.rpTab === key) {
      const next = visibleRest[visIdx] || visibleRest[visIdx - 1] || visibleRest[0];
      deps.setRpTab(next ? next.key : '');
      if (next) activateRpTab(next.key);
    }
  }

  function openPreviewTab(path: string, keepDiff = false) {
    const s = deps.getState();
    if (!keepDiff && s.rpPreviewCache[path] && s.rpPreviewCache[path].diffTool) {
      rpSet(path, { diffTool: null });
    }
    const key = 'file:' + path;
    if (!s.rpTabs.some((t) => t.key === key)) {
      deps.setRpTabs([...s.rpTabs, { key, kind: 'file', path, title: path.split(/[\\/]/).pop() || path }]);
    }
    deps.setRpPreviewPath(path);
    deps.setRightPanelOpen(true);
    deps.setTerminalOpen(false);
    activateRpTab(key);
  }

  function openRightPanel() {
    const { rpTabs, rpTab } = deps.getState();
    const t = rpTabs.find((x) => x.key === rpTab);
    if (t) activateRpTab(t.key);
  }

  function rpOpenPanelByName(name: string) {
    const s = deps.getState();
    if (name === 'android') {
      if (!s.androidOn) return;
      addRpTab({ key: 'android', kind: 'android', title: '安卓模拟器' });
      deps.setRightPanelOpen(true);
      if (s.terminalOpen) deps.setTerminalOpen(false);
      return;
    }
    const b = deps.RP_BUILTIN.find((x) => x.kind === name);
    if (b) {
      addRpTab(b);
      deps.setRightPanelOpen(true);
      if (s.terminalOpen) deps.setTerminalOpen(false);
      return;
    }
    deps.rpOpenExtByName(name);
  }

  function rpClosePanelByName(name: string) {
    if (name === 'android' || deps.RP_BUILTIN.some((x) => x.kind === name)) void closeRpTab(name);
    else void closeRpTab('ext:' + name);
  }

  function resetScopedPanels(clearPreviewCache = false) {
    if (clearPreviewCache) {
      deps.setRpPreviewCache({});
    }
    deps.setRvBaseline('');
    deps.setRvTaskEnd('');
    deps.setRvOverview(null);
    deps.setRvCumBase('');
    deps.setRvFiles([]);
    deps.setRvOpen({});
    deps.setRvDiff({});
    deps.setRvWarn('');
    deps.setRpFiles([]);
    deps.setRpSelPath('');
    deps.setArtMenu(null);
    deps.setRpArtifactsNote('');
    deps.setRpBackfilled(false);
    deps.setRpWarn('');
    deps.setManualBaseline('');
    deps.setRpStale(false);
    deps.setRvStale(false);
    deps.setRpStaleClosed(false);
    deps.setRvStaleClosed(false);
    deps.setRpStaleErr('');
    deps.setRvStaleErr('');
    const { rpTab } = deps.getState();
    if (rpTab === 'git') deps.refreshGitPane(true);
    else if (rpTab === 'artifacts') deps.loadArtifacts();
  }

  async function rebaseline() {
    const { currentSessionId, rpTab } = deps.getState();
    const q = currentSessionId ? `?session=${encodeURIComponent(currentSessionId)}` : '';
    deps.setRpStaleErr('');
    deps.setRvStaleErr('');
    try {
      const r = await apiPost<{
        ok?: boolean;
        error?: string;
        note?: string;
        checkpoint?: { id: string };
      }>('/api/checkpoints' + q);
      if (r.error) {
        const err = `重拍失败: ${r.error}`;
        deps.setRpStaleErr(err);
        deps.setRvStaleErr(err);
        return;
      }
      if (!r.ok || !r.checkpoint) {
        const err = r.note || '拍不了基线';
        deps.setRpStaleErr(err);
        deps.setRvStaleErr(err);
        return;
      }
      deps.setManualBaseline(r.checkpoint.id);
      deps.setRvBaseline(r.checkpoint.id);
      deps.setRpStale(false);
      deps.setRvStale(false);
      deps.setRpStaleClosed(false);
      deps.setRvStaleClosed(false);
      deps.setRpArtifactsNote(r.note || '');
      deps.loadArtifacts();
      if (rpTab === 'git') deps.refreshGitPane(true);
    } catch (e: unknown) {
      const err = `重拍失败: ${e instanceof Error ? e.message : String(e)}`;
      deps.setRpStaleErr(err);
      deps.setRvStaleErr(err);
    }
  }

  function startRpResize(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    deps.setRpResizing(true);
    const seq = ++rpDragSeq;
    const handle = e.currentTarget as HTMLElement;
    try {
      handle.setPointerCapture(e.pointerId);
    } catch {}
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';

    const s0 = deps.getState();
    const dragLabel =
      s0.webNative &&
      s0.webActive &&
      s0.webShowShot &&
      s0.rpTab === 'web' &&
      s0.rightPanelOpen &&
      !s0.shellModalLive &&
      s0.webActive.shell_label &&
      s0.winApi?.setWebRect
        ? s0.webActive.shell_label
        : '';
    if (dragLabel) {
      const r0 = s0.webBodyEl ? s0.webBodyEl.getBoundingClientRect() : null;
      const parkW = r0 ? Math.max(200, Math.min(1600, Math.round(r0.width))) : 420;
      const parkH = r0 ? Math.max(200, Math.min(2400, Math.round(r0.height))) : 600;
      deps.setRpWebDragSnap(true);
      deps.setWebShotT(s0.webShotT + 1);
      let parked = false;
      const park = () => {
        const cur = deps.getState();
        if (parked || seq !== rpDragSeq || !cur.rpWebDragSnap || !cur.rpResizing) return;
        parked = true;
        cur.winApi?.setWebRect?.(dragLabel, -4000, -4000, parkW, parkH).catch(() => {});
      };
      void deps.tick().then(() => {
        const el = deps.getState().webBodyEl;
        const img = el && (el.querySelector('img.web-shot') as HTMLImageElement | null);
        if (!img || img.complete) return park();
        img.addEventListener('load', park, { once: true });
        img.addEventListener('error', park, { once: true });
        setTimeout(park, 120);
      });
    }

    let latestX = 0;
    let rafId = 0;
    const apply = () => {
      rafId = 0;
      const nextW = Math.min(
        Math.max(820, Math.round(window.innerWidth - 340)),
        Math.max(320, Math.round(window.innerWidth - latestX))
      );
      deps.setRpWidth(nextW);
      const cur = deps.getState();
      if (!cur.rpWebDragSnap && cur.webNative && cur.rpTab === 'web' && cur.rightPanelOpen) {
        void deps.tick().then(() => deps.webSyncViewport(true));
      }
    };
    const move = (ev: PointerEvent) => {
      latestX = ev.clientX;
      if (!rafId) rafId = requestAnimationFrame(apply);
    };
    const up = () => {
      if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
        apply();
      }
      deps.setRpResizing(false);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      localStorage.setItem('rpWidth', String(deps.getState().rpWidth));
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
      if (dragLabel) {
        void deps.tick().then(() => {
          if (seq !== rpDragSeq) return;
          const cur = deps.getState();
          const el = cur.webBodyEl;
          if (el && !cur.shellModalLive && cur.rpTab === 'web' && cur.rightPanelOpen) {
            const r = el.getBoundingClientRect();
            const w = Math.max(200, Math.min(1600, Math.round(r.width)));
            const h = Math.max(200, Math.min(2400, Math.round(r.height)));
            const x = Math.round(r.left);
            const y = Math.round(r.top);
            if (w && h) {
              cur.winApi?.setWebRect?.(dragLabel, x, y, w, h).catch(() => {});
            }
          }
          deps.setWebViewportKey('');
          deps.webSyncViewport(false, true);
          setTimeout(() => {
            if (seq !== rpDragSeq) return;
            deps.setRpWebDragSnap(false);
          }, 60);
        });
      } else {
        deps.setWebViewportKey('');
        deps.webSyncViewport(false);
      }
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }

  return {
    rpSet,
    loadPreview,
    startEditPreview,
    cancelEditPreview,
    savePreview,
    activateRpTab,
    addRpTab,
    closeRpTab,
    openPreviewTab,
    openRightPanel,
    rpOpenPanelByName,
    rpClosePanelByName,
    resetScopedPanels,
    rebaseline,
    startRpResize,
  };
}
