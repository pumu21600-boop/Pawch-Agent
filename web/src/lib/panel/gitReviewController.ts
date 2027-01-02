// 右侧面板 Git Review / Diff / Commit / Dock 检查点刷新控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { apiGet, apiPost } from '../api';

export interface ReviewFileItem {
  path: string;
  base?: string;
  adds?: number;
  dels?: number;
  status?: string;
  [k: string]: unknown;
}

export interface ReviewDiffEntry {
  loading?: boolean;
  text?: string;
  error?: string;
}

export interface GitOverviewData {
  cumulative?: { base?: string };
  [k: string]: unknown;
}

export interface DockCpState {
  id: string;
  end?: string;
  files?: number;
  additions?: number | null;
  deletions?: number | null;
}

export interface ToolDiffInfo {
  name?: string;
  args?: unknown;
  adds?: number;
  dels?: number;
  diffId?: string | null;
  diffIds?: string[];
  ops?: ToolDiffInfo[];
  fromTurnSummary?: boolean;
  seq?: number;
  unifiedDiff?: string;
  diffLoading?: boolean;
  path?: string;
}

export interface GitReviewState {
  rpTabs: { key: string; kind?: string; title?: string; [k: string]: unknown }[];
  rightPanelOpen: boolean;
  rpTab: string;
  rvSource: string;
  rvBaseline: string;
  rvTaskEnd: string;
  rvFiles: ReviewFileItem[];
  rvLoading: boolean;
  rvOpen: Record<string, boolean>;
  rvDiff: Record<string, ReviewDiffEntry>;
  rvOverview: GitOverviewData | null;
  rvCumBase: string;
  rvFocusSeq: number;
  rpPreviewCache: Record<string, { diffTool?: ToolDiffInfo | null; [k: string]: unknown }>;
  gitMissing: boolean;
  dockCp: DockCpState | null;
  currentSessionId: string;
  commitSel: Record<string, boolean>;
  commitMsg: string;
  commitBusy: boolean;
}

export interface GitReviewDeps {
  getState: () => GitReviewState;
  setRpTabs: (v: { key: string; kind?: string; title?: string; [k: string]: unknown }[]) => void;
  setRightPanelOpen: (v: boolean) => void;
  setTerminalOpen: (v: boolean) => void;
  activateRpTab: (key: string, reload?: boolean) => void;
  normRelPath: (p: string) => string;
  setRvSource: (v: string) => void;
  setRvBaseline: (v: string) => void;
  setRvTaskEnd: (v: string) => void;
  setRvFiles: (v: ReviewFileItem[]) => void;
  setRvLoading: (v: boolean) => void;
  setRvError: (v: string) => void;
  setRvWarn: (v: string) => void;
  setRvStale: (v: boolean) => void;
  setRvOpen: (v: Record<string, boolean>) => void;
  setRvDiff: (v: Record<string, ReviewDiffEntry>) => void;
  setRvOverview: (v: GitOverviewData | null) => void;
  setRvCumBase: (v: string) => void;
  setRvFocusPath: (v: string) => void;
  setRvFocusTool: (v: ToolDiffInfo | null) => void;
  setRvFocusSeq: (v: number) => void;
  setCommitSel: (v: Record<string, boolean>) => void;
  setCommitMsg: (v: string) => void;
  setCommitBusy: (v: boolean) => void;
  setCommitErr: (v: string) => void;
  setDockCp: (v: DockCpState | null) => void;
  rpSet: (path: string, patch: Record<string, unknown>) => void;
  openPreviewTab: (path: string, keepDiff?: boolean) => void;
  toast: (msg: string) => void;
  taskRunning: () => boolean;
  resolveTaskEnd: (baseline: string) => Promise<string>;
  resolveBaseline: () => Promise<{ id?: string; end?: string }>;
  currentBaseline: () => string;
  initCommitSel: (files: ReviewFileItem[], overview: GitOverviewData | null) => void;
  refreshGit: () => void;
}

export function createGitReviewController(deps: GitReviewDeps) {
  let rvLoadSeq = 0;
  let dockSeq = 0;
  let gitPaneTimer: ReturnType<typeof setTimeout> | undefined;
  let gitPaneLastAt = 0;
  let gitPaneBusy = false;
  let gitPanePending = false;

  async function gitFetchJson<T = Record<string, unknown>>(url: string, timeoutMs = 15000): Promise<T> {
    const ac = new AbortController();
    const timer = setTimeout(() => ac.abort(), timeoutMs);
    try {
      return await apiGet<T>(url, { signal: ac.signal });
    } catch (e) {
      if (ac.signal.aborted) {
        throw new Error(`读取超时（${Math.round(timeoutMs / 1000)} 秒），点右上角刷新重试`);
      }
      throw e;
    } finally {
      clearTimeout(timer);
    }
  }

  function openGitPanel() {
    const { rpTabs } = deps.getState();
    deps.setRvSource('work');
    if (!rpTabs.some((t) => t.kind === 'git')) {
      deps.setRpTabs([...rpTabs, { kind: 'git', key: 'git', title: 'git' }]);
    }
    deps.setRightPanelOpen(true);
    deps.setTerminalOpen(false);
    deps.activateRpTab('git', true);
  }

  function withSessionId(url: string, sid?: string): string {
    if (!sid) return url;
    const sep = url.includes('?') ? '&' : '?';
    return `${url}${sep}session_id=${encodeURIComponent(sid)}`;
  }

  async function loadGitOverview(taskBase = '', taskEnd = '') {
    try {
      const { currentSessionId } = deps.getState();
      const qs: string[] = [];
      if (taskBase) qs.push(`baseline=${encodeURIComponent(taskBase)}`);
      if (taskBase && taskEnd) qs.push(`end=${encodeURIComponent(taskEnd)}`);
      const q = qs.length ? `?${qs.join('&')}` : '';
      const r = await gitFetchJson<GitOverviewData & { error?: string }>(
        withSessionId(`/api/git/overview${q}`, currentSessionId)
      );
      if (r.error) {
        deps.setRvOverview(null);
        return;
      }
      deps.setRvOverview(r);
      deps.setRvCumBase(r.cumulative?.base || '');
    } catch {
      deps.setRvOverview(null);
    }
  }

  function diffUrlFor(s: GitReviewState, f: ReviewFileItem): string {
    const base =
      s.rvSource === 'cum'
        ? f.base
          ? `/api/review/diff?baseline=${encodeURIComponent(f.base)}&path=${encodeURIComponent(f.path)}`
          : `/api/review/diff?origin=workspace&baseline=${encodeURIComponent(s.rvCumBase || 'HEAD')}&path=${encodeURIComponent(f.path)}`
        : s.rvSource === 'work'
          ? `/api/review/diff?origin=workspace&baseline=HEAD&path=${encodeURIComponent(f.path)}`
          : `/api/review/diff?baseline=${encodeURIComponent(s.rvBaseline)}${deps.taskRunning() ? '' : `&end=${encodeURIComponent(s.rvTaskEnd || s.rvBaseline)}`}&path=${encodeURIComponent(f.path)}`;
    return withSessionId(base, s.currentSessionId);
  }

  async function loadRvDiff(f: ReviewFileItem) {
    if (!f || !f.path) return;
    const s = deps.getState();
    const hit = s.rvDiff[f.path] || {};
    if (hit.loading || (hit.text !== undefined && !hit.error)) return;
    const scope = {
      src: s.rvSource,
      base: s.rvBaseline,
      end: s.rvTaskEnd,
      cumBase: s.rvCumBase,
      sid: s.currentSessionId,
    };
    const isStaleScope = () => {
      const cur = deps.getState();
      return (
        cur.rvSource !== scope.src ||
        cur.rvBaseline !== scope.base ||
        cur.rvTaskEnd !== scope.end ||
        cur.rvCumBase !== scope.cumBase ||
        cur.currentSessionId !== scope.sid
      );
    };
    deps.setRvDiff({ ...s.rvDiff, [f.path]: { loading: true } });
    const url = diffUrlFor(s, f);
    try {
      const r = await gitFetchJson<{ ok?: boolean; diff?: string; error?: string }>(url, 30000);
      if (isStaleScope()) return;
      const curDiff = deps.getState().rvDiff;
      deps.setRvDiff({
        ...curDiff,
        [f.path]: r.ok
          ? { loading: false, text: r.diff || '', error: '' }
          : { loading: false, text: '', error: r.error || '读取失败' },
      });
    } catch (e: unknown) {
      if (isStaleScope()) return;
      const msg = e instanceof Error ? e.message : String(e);
      const curDiff = deps.getState().rvDiff;
      deps.setRvDiff({ ...curDiff, [f.path]: { loading: false, text: '', error: msg } });
    }
  }

  function rvLoadOpenDiffs() {
    const { rvFiles, rvOpen, rvDiff } = deps.getState();
    for (const f of rvFiles) {
      if (rvOpen[f.path] && !rvDiff[f.path]) void loadRvDiff(f);
    }
  }

  function toggleRv(f: ReviewFileItem) {
    const { rvOpen } = deps.getState();
    const open = !rvOpen[f.path];
    deps.setRvOpen({ ...rvOpen, [f.path]: open });
    if (open) void loadRvDiff(f);
  }

  async function loadReview(keepBaseline = false, presolvedBase = '') {
    const seq = ++rvLoadSeq;
    const sidAt = deps.getState().currentSessionId;
    const stale = () => seq !== rvLoadSeq || deps.getState().currentSessionId !== sidAt;
    deps.setRvLoading(!deps.getState().rvFiles.length);
    deps.setRvError('');
    deps.setRvWarn('');
    try {
      const s0 = deps.getState();
      if (s0.rvSource === 'cum' || s0.rvSource === 'work') {
        try {
          const url = withSessionId(
            s0.rvSource === 'cum' ? '/api/changes?origin=cumulative' : '/api/changes?origin=workspace',
            s0.currentSessionId
          );
          const r = await gitFetchJson<{ error?: string; files?: ReviewFileItem[]; warning?: string }>(url);
          if (stale()) return;
          if (r.error) {
            deps.setRvFiles([]);
            deps.setRvError(r.error);
          } else {
            const nextFiles = r.files || [];
            deps.setRvWarn(r.warning || '');
            const cur = deps.getState();
            if (JSON.stringify(nextFiles) !== JSON.stringify(cur.rvFiles)) {
              deps.setRvFiles(nextFiles);
              deps.initCommitSel(nextFiles, cur.rvOverview);
            }
          }
        } catch (e: unknown) {
          if (stale()) return;
          deps.setRvFiles([]);
          deps.setRvError(e instanceof Error ? e.message : String(e));
        }
        return;
      }

      try {
        if (!keepBaseline) {
          if (presolvedBase) {
            deps.setRvBaseline(presolvedBase);
            const end = await deps.resolveTaskEnd(presolvedBase);
            if (stale()) return;
            deps.setRvTaskEnd(end);
          } else {
            const rb = await deps.resolveBaseline();
            if (stale()) return;
            if (rb.id) deps.setRvBaseline(rb.id);
            deps.setRvTaskEnd(rb.end || '');
          }
        }
      } catch (e: unknown) {
        if (stale()) return;
        deps.setRvFiles([]);
        deps.setRvError(e instanceof Error ? e.message : String(e));
        return;
      }

      if (stale()) return;
      const s1 = deps.getState();
      if (!s1.rvBaseline) {
        deps.setRvFiles([]);
        return;
      }
      const reqEnd = deps.taskRunning() ? '' : s1.rvTaskEnd || s1.rvBaseline;
      try {
        const sidQ = s1.currentSessionId ? `&session=${encodeURIComponent(s1.currentSessionId)}` : '';
        const endQ = reqEnd ? `&end=${encodeURIComponent(reqEnd)}` : '';
        const r = await gitFetchJson<{ error?: string; files?: ReviewFileItem[] }>(
          `/api/changes?baseline=${encodeURIComponent(s1.rvBaseline)}${sidQ}${endQ}`
        );
        if (stale()) return;
        if (r.error) {
          deps.setRvFiles([]);
          deps.setRvError(r.error);
        } else {
          const nextFiles = r.files || [];
          deps.setRvFiles(nextFiles);
          deps.initCommitSel(nextFiles, deps.getState().rvOverview);
          deps.setRvWarn('');
          deps.setRvStale(false);
        }
      } catch (e: unknown) {
        if (stale()) return;
        deps.setRvFiles([]);
        deps.setRvError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      if (!stale()) {
        deps.setRvLoading(false);
        rvLoadOpenDiffs();
      }
    }
  }

  async function openReviewDiff(rawPath: string, baseline: string, fallbackTool: ToolDiffInfo | null = null) {
    const path = deps.normRelPath(rawPath);
    if (!path) return;
    const s0 = deps.getState();
    if (!s0.rpTabs.some((t) => t.kind === 'git')) {
      deps.setRpTabs([...s0.rpTabs, { kind: 'git', key: 'git', title: 'git' }]);
    }
    deps.setRightPanelOpen(true);
    deps.setTerminalOpen(false);
    deps.activateRpTab('git', false);

    const matchFile = () => deps.getState().rvFiles.find((x) => deps.normRelPath(x.path) === path);
    const s1 = deps.getState();
    if (baseline && (s1.rvSource !== 'task' || baseline !== s1.rvBaseline)) {
      deps.setRvSource('task');
      deps.setRvBaseline(baseline);
      const end = await deps.resolveTaskEnd(baseline);
      deps.setRvTaskEnd(end);
      deps.setRvFiles([]);
      deps.setRvDiff({});
      deps.setRvOpen({ [path]: true });
      const reqEnd = deps.taskRunning() ? '' : end || baseline;
      void loadGitOverview(baseline, reqEnd);
      await loadReview(true);
    } else if (!s1.rvFiles.length && !s1.rvLoading) {
      await loadReview(false);
    }

    if (!matchFile()) {
      for (const nextSrc of ['work', 'cum']) {
        if (deps.getState().rvSource === nextSrc) continue;
        deps.setRvSource(nextSrc);
        deps.setRvFiles([]);
        deps.setRvDiff({});
        await loadReview(true);
        if (matchFile()) break;
      }
    }

    const hit = matchFile();
    if (hit) {
      deps.setRvOpen({ [hit.path]: true });
      deps.setRvFocusPath(hit.path);
      deps.setRvFocusTool(fallbackTool || null);
      deps.setRvFocusSeq(deps.getState().rvFocusSeq + 1);
      void loadRvDiff(hit);
      return;
    }

    if (fallbackTool) {
      deps.rpSet(path, { diffTool: fallbackTool });
      deps.toast('该文件相对当前 git 基线已无改动，已打开文件预览');
      deps.openPreviewTab(path, true);
    } else {
      deps.toast('该文件相对当前 git 基线已无改动');
    }
  }

  async function openToolDiff(detail: string | ToolDiffInfo) {
    const path = typeof detail === 'string' ? detail : detail && detail.path;
    if (!path) return;
    const normPath = deps.normRelPath(path);
    const diffTool =
      typeof detail === 'object' && detail
        ? {
            name: detail.name,
            args: detail.args,
            adds: detail.adds,
            dels: detail.dels,
            diffId: detail.diffId || null,
            diffIds: Array.isArray(detail.diffIds)
              ? detail.diffIds.filter(Boolean)
              : detail.diffId
                ? [detail.diffId]
                : [],
            ops: Array.isArray(detail.ops) ? detail.ops : undefined,
            fromTurnSummary: !!detail.fromTurnSummary,
            seq: Date.now(),
          }
        : null;
    const ids = diffTool && diffTool.diffIds && diffTool.diffIds.length
      ? diffTool.diffIds
      : diffTool && diffTool.diffId
        ? [diffTool.diffId]
        : [];
    deps.rpSet(normPath, {
      diffTool: diffTool && ids.length > 0 ? { ...diffTool, diffLoading: true } : diffTool,
    });
    deps.openPreviewTab(normPath, true);
    if (!diffTool) return;

    if (ids.length > 0) {
      try {
        const results = await Promise.all(
          ids.map((id) =>
            apiGet<{ diff?: string }>(`/api/tool-diff?id=${encodeURIComponent(id)}`).catch(() => null)
          )
        );
        const diffs = results
          .map((r) => (r && typeof r.diff === 'string' ? r.diff.trimEnd() : ''))
          .filter(Boolean);
        const cache = deps.getState().rpPreviewCache;
        if (cache[normPath]?.diffTool?.seq === diffTool.seq) {
          if (diffs.length > 0) {
            deps.rpSet(normPath, { diffTool: { ...diffTool, unifiedDiff: diffs.join('\n'), diffLoading: false } });
            return;
          }
          deps.rpSet(normPath, { diffTool: { ...diffTool, diffLoading: false } });
        }
      } catch {
        const cache = deps.getState().rpPreviewCache;
        if (cache[normPath]?.diffTool?.seq === diffTool.seq) {
          deps.rpSet(normPath, { diffTool: { ...diffTool, diffLoading: false } });
        }
      }
    }

    if (diffTool.name === 'write_file' && Number(diffTool.dels) > 0 && !deps.getState().gitMissing) {
      try {
        const { dockCp } = deps.getState();
        let base = dockCp ? dockCp.id : '';
        let end = '';
        if (!base) {
          const rb = await deps.resolveBaseline();
          base = rb && rb.id ? rb.id : '';
          end = rb && rb.end ? rb.end : '';
        } else {
          end = await deps.resolveTaskEnd(base);
        }
        if (base) {
          const endQ = !deps.taskRunning() && end ? `&end=${encodeURIComponent(end)}` : '';
          const r = await gitFetchJson<{ diff?: string }>(
            withSessionId(
              `/api/review/diff?baseline=${encodeURIComponent(base)}&path=${encodeURIComponent(normPath)}&origin=shadow${endQ}`,
              deps.getState().currentSessionId
            )
          );
          const cache = deps.getState().rpPreviewCache;
          if (r && r.diff && cache[normPath]?.diffTool?.seq === diffTool.seq) {
            deps.rpSet(normPath, { diffTool: { ...diffTool, unifiedDiff: r.diff } });
          }
        }
      } catch {}
    }
  }

  /// Git 面板右键「审查改动」：在右侧栏新标签页以与执行中/本轮改动完全一致的 PreviewPane diff 模式打开。
  async function openGitFileDiffTab(raw: string | ReviewFileItem) {
    const rawPath = typeof raw === 'string' ? raw : raw?.path;
    if (!rawPath) return;
    const normPath = deps.normRelPath(rawPath);
    if (!normPath) return;
    const s0 = deps.getState();
    const f: ReviewFileItem =
      (typeof raw === 'object' && raw) ||
      s0.rvFiles.find((x) => deps.normRelPath(x.path) === normPath) || { path: rawPath };
    const cached = s0.rvDiff[f.path];
    const seq = Date.now();
    const baseTool: ToolDiffInfo = {
      name: 'git',
      path: normPath,
      adds: typeof f.adds === 'number' ? f.adds : undefined,
      dels: typeof f.dels === 'number' ? f.dels : undefined,
      seq,
    };

    if (cached && !cached.loading && !cached.error && typeof cached.text === 'string' && cached.text.trim()) {
      deps.rpSet(normPath, { diffTool: { ...baseTool, unifiedDiff: cached.text } });
      deps.openPreviewTab(normPath, true);
      return;
    }

    deps.rpSet(normPath, { diffTool: { ...baseTool, diffLoading: true } });
    deps.openPreviewTab(normPath, true);

    try {
      const url = diffUrlFor(s0, f);
      const r = await gitFetchJson<{ ok?: boolean; diff?: string; error?: string }>(url, 30000);
      const cache = deps.getState().rpPreviewCache;
      if (cache[normPath]?.diffTool?.seq !== seq) return;
      if (r.ok && r.diff && r.diff.trim()) {
        deps.rpSet(normPath, { diffTool: { ...baseTool, unifiedDiff: r.diff, diffLoading: false } });
        const curDiff = deps.getState().rvDiff;
        deps.setRvDiff({ ...curDiff, [f.path]: { loading: false, text: r.diff, error: '' } });
      } else {
        deps.rpSet(normPath, { diffTool: null });
        if (r.error) deps.toast(`读取改动失败：${r.error}`);
      }
    } catch (e: unknown) {
      const cache = deps.getState().rpPreviewCache;
      if (cache[normPath]?.diffTool?.seq !== seq) return;
      deps.rpSet(normPath, { diffTool: null });
      deps.toast(`读取改动失败：${e instanceof Error ? e.message : String(e)}`);
    }
  }

  function refreshGitPane(immediate = false) {
    const s = deps.getState();
    if (!s.rightPanelOpen || s.rpTab !== 'git') return;
    if (gitPaneBusy) {
      gitPanePending = true;
      return;
    }
    const run = async () => {
      gitPaneLastAt = Date.now();
      gitPaneBusy = true;
      const src = deps.getState().rvSource;
      try {
        const { id, end } = await deps.resolveBaseline();
        if (id) deps.setRvBaseline(id);
        deps.setRvTaskEnd(end || '');
        const reqEnd = deps.taskRunning() ? '' : end || id || '';
        await loadGitOverview(id || '', reqEnd);
        if (deps.getState().rvSource !== src) return;
        await loadReview(false, id || '');
        deps.refreshGit();
      } finally {
        gitPaneBusy = false;
        if (gitPanePending) {
          gitPanePending = false;
          refreshGitPane();
        }
      }
    };
    const wait = 3000 - (Date.now() - gitPaneLastAt);
    if (immediate || wait <= 0) {
      if (gitPaneTimer !== undefined) {
        clearTimeout(gitPaneTimer);
        gitPaneTimer = undefined;
      }
      void run();
    } else if (gitPaneTimer === undefined) {
      gitPaneTimer = setTimeout(() => {
        gitPaneTimer = undefined;
        void run();
      }, wait);
    }
  }

  function toggleCommitFile(path: string) {
    const { commitSel } = deps.getState();
    deps.setCommitSel({ ...commitSel, [path]: !commitSel[path] });
    deps.setCommitErr('');
  }

  async function doCommit() {
    const s = deps.getState();
    if (s.commitBusy) return;
    const msg = s.commitMsg.trim();
    if (!msg) {
      deps.setCommitErr('写一句提交信息');
      return;
    }
    const files = s.rvFiles.filter((f) => s.commitSel[f.path]).map((f) => f.path);
    if (!files.length) {
      deps.setCommitErr('至少勾一个文件');
      return;
    }
    deps.setCommitBusy(true);
    deps.setCommitErr('');
    try {
      const r = await apiPost<{ ok?: boolean; error?: string }>('/api/git/commit', {
        message: msg,
        files,
        session_id: s.currentSessionId || '',
      });
      if (!r.ok) {
        deps.setCommitBusy(false);
        deps.setCommitErr(r.error || '提交失败');
        return;
      }
      deps.setCommitBusy(false);
      deps.setCommitMsg('');
      deps.setCommitErr('');
      refreshGitPane(true);
    } catch (e: unknown) {
      deps.setCommitBusy(false);
      deps.setCommitErr(`提交失败: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  async function refreshDock() {
    const seq = ++dockSeq;
    const sidAt = deps.getState().currentSessionId;
    deps.refreshGit();
    const inStream = deps.currentBaseline();
    if (inStream) {
      deps.setDockCp({ id: inStream });
      return;
    }
    const { id: baseline, end } = await deps.resolveBaseline();
    if (seq !== dockSeq || deps.getState().currentSessionId !== sidAt) return;
    if (!baseline) {
      deps.setDockCp(null);
      return;
    }
    try {
      const { currentSessionId } = deps.getState();
      const sidQ = currentSessionId ? `&session=${encodeURIComponent(currentSessionId)}` : '';
      const reqEnd = deps.taskRunning() ? '' : end || baseline;
      const endQ = reqEnd ? `&end=${encodeURIComponent(reqEnd)}` : '';
      const c = await apiGet<{ files?: unknown[] }>(
        `/api/changes?baseline=${encodeURIComponent(baseline)}${sidQ}${endQ}`
      );
      if (seq !== dockSeq || deps.getState().currentSessionId !== sidAt) return;
      deps.setDockCp({ id: baseline, end, files: (c.files || []).length, additions: null, deletions: null });
    } catch {
      if (seq !== dockSeq || deps.getState().currentSessionId !== sidAt) return;
      deps.setDockCp(null);
    }
  }

  return {
    gitFetchJson,
    openGitPanel,
    openReviewDiff,
    openToolDiff,
    openGitFileDiffTab,
    loadReview,
    loadGitOverview,
    refreshGitPane,
    rvLoadOpenDiffs,
    toggleRv,
    loadRvDiff,
    toggleCommitFile,
    doCommit,
    refreshDock,
  };
}
