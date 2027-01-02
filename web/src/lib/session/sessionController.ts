// 会话与工作区生命周期控制器（从 App.svelte 拆出）：
// - 统一切换/新建/删除/分叉/回滚会话、工作区切换、会话列表刷新与静默重拉、用量快照恢复与消息视图重建
// - 统一收口 resetSessionScopedUi()，避免切会话/切工作区遗留脏状态
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { apiDelete, apiGet, apiPost } from '../api';
import { threadLedger } from './threadStateLedger.js';

export interface SessionListItem {
  id: string;
  title?: string;
  workspace?: string;
  archived?: boolean;
  count?: number;
  created_at?: string;
  updated_at?: string;
  [k: string]: unknown;
}

export interface StoredToolCall {
  id?: string;
  function?: { name?: string; arguments?: string };
}

export interface StoredMsg {
  role?: string;
  content?: unknown;
  ts?: number | string;
  kind?: string;
  cp?: string;
  steered?: boolean;
  interrupted?: boolean;
  model_only?: boolean;
  attachments?: unknown[];
  convs?: unknown[];
  reasoning_content?: string;
  reasoning_ms?: number;
  tool_calls?: StoredToolCall[];
  tool_call_id?: string;
  work_ms?: number;
  step_ms?: number;
  stats?: unknown;
  [k: string]: unknown;
}

export interface UiToolItem {
  id?: string;
  name: string;
  args: string;
  status: string;
  preview: string;
}

export interface UiMsg {
  id: string;
  role: string;
  content: string;
  thinking?: string;
  tools?: UiToolItem[];
  parts?: unknown[];
  streaming?: boolean;
  files?: unknown[];
  abilities?: unknown[];
  attachments?: unknown[];
  convs?: unknown[];
  steered?: boolean;
  interrupted?: boolean;
  model_only?: boolean;
  workMs?: number;
  stepMs?: number;
  thinkMs?: number;
  stats?: unknown;
  kind?: string;
  ts?: number | string;
  cp?: string;
  [k: string]: unknown;
}

export interface StreamState {
  controller: AbortController;
  [k: string]: unknown;
}

export interface ServerUsageRaw {
  projected?: number;
  tokens?: number;
  pressure?: number | null;
  window?: number;
  budget?: number;
  messages?: number;
  tools?: number;
  system?: number;
  other?: number;
  tools_schema?: number;
  api_prompt?: number;
  api_cached?: number;
}

export interface CtxUsageState {
  projected: number;
  pressure: number | null;
  window: number;
  breakdown: {
    messages: number;
    tools: number;
    system: number;
    other: number;
    tools_schema: number;
  } | null;
}

export interface SessionUsageSnapshot {
  ctx: CtxUsageState;
  api: { prompt: number; cached: number };
}

export interface ScrollFreezeState {
  truncated?: boolean;
  [k: string]: unknown;
}

export interface SessionControllerState {
  currentSessionId: string | null;
  currentTitle: string;
  sessions: SessionListItem[];
  workspace: string;
  sessionMsgs: Record<string, UiMsg[]>;
  messages: UiMsg[];
  streams: Record<string, StreamState>;
  outbox: Record<string, unknown[]>;
  guided: Record<string, unknown[]>;
  worktreeBySession: Record<string, unknown>;
  worktreeOptIn: Record<string, boolean>;
  termBySession: Record<string, unknown>;
  computerLogBySession: Record<string, unknown[]>;
  usageBySession: Record<string, SessionUsageSnapshot>;
  serverUsage: Record<string, SessionUsageSnapshot>;
  approvalBySession: Record<string, string>;
  ctxWindow: number;
  ctxUsage: CtxUsageState;
  rpTabs: { key: string; kind?: string; [k: string]: unknown }[];
  expandedFlags: Record<string, boolean>;
  chatPinned: boolean;
  scrollFreeze: ScrollFreezeState | null;
  chatBody: HTMLElement | null;
  selfTruncatedKey: string;
  selfTruncatedAt: number;
  selfCompactedKey: string;
  selfCompactedAt: number;
}

export interface SessionControllerDeps {
  getState: () => SessionControllerState;
  curKey: () => string;
  setCurrentSessionId: (v: string | null) => void;
  setCurrentTitle: (v: string) => void;
  setProjectName: (v: string) => void;
  setSessions: (v: SessionListItem[]) => void;
  setWorkspaceBorn: (v: Record<string, number>) => void;
  setSessionMsgs: (v: Record<string, UiMsg[]>) => void;
  setMessages: (v: UiMsg[]) => void;
  setStreams: (v: Record<string, StreamState>) => void;
  setStreaming: (v: boolean) => void;
  setController: (v: AbortController | null) => void;
  setOutbox: (v: Record<string, unknown[]>) => void;
  setGuided: (v: Record<string, unknown[]>) => void;
  setWorktreeBySession: (v: Record<string, unknown>) => void;
  setWorktreeOptIn: (v: Record<string, boolean>) => void;
  setTermBySession: (v: Record<string, unknown>) => void;
  setComputerLogBySession: (v: Record<string, unknown[]>) => void;
  saveComputerLogs: () => void;
  setUsageBySession: (v: Record<string, SessionUsageSnapshot>) => void;
  setServerUsage: (v: Record<string, SessionUsageSnapshot>) => void;
  setApprovalBySession: (v: Record<string, string>) => void;
  setApprovalMode: (v: string) => void;
  setCtxUsage: (v: CtxUsageState) => void;
  setApiTotals: (v: { prompt: number; cached: number }) => void;
  setDockCp: (v: unknown) => void;
  setStartupError: (v: string) => void;
  setExpandedFlags: (v: Record<string, boolean>) => void;
  setSettingsOpen: (v: boolean) => void;
  setSubagentPanelOpen: (v: boolean) => void;
  setRpTabs: (v: { key: string; kind?: string; [k: string]: unknown }[]) => void;
  setEditTarget: (v: unknown) => void;
  setSessMenuId: (v: string | null) => void;
  setChatSeq: (fn: (prev: Record<string, number>) => Record<string, number>) => void;
  setChatPinned: (v: boolean) => void;
  setScrollFreeze: (v: ScrollFreezeState | null) => void;
  setScrollSpacerPx: (v: number) => void;
  setSelfTruncated: (key: string, at: number) => void;
  persistComposer: (key: string) => void;
  restoreComposer: (key: string) => void;
  composerMap: () => Record<string, unknown>;
  composerWrite: (map: Record<string, unknown>) => void;
  syncCur: () => void;
  loadSettings: () => Promise<void>;
  refreshDock: () => void;
  resetScopedPanels: (clearPreviewCache?: boolean) => void;
  normPath: (p: string) => string;
  isLegacySession: (s: SessionListItem) => boolean;
  confirmAsk: (msg: string, okOnly?: boolean) => Promise<boolean>;
  swapMsgsKeepScroll: (key: string, next: UiMsg[]) => Promise<void>;
  withRunningCompacts: (key: string, msgs: UiMsg[]) => UiMsg[];
  readLiveStash: (id: string) => { msgs?: UiMsg[]; outbox?: unknown[]; seq?: number } | null;
  clearLiveStash: () => void;
  attachLiveSession: (id: string) => void;
  reconcileServerQueued: (id: string) => void;
  restoreQueuedOutbox: (id: string, items: unknown[]) => void;
  drainOutbox: (id: string) => void;
  fileUserIndex: (key: string, m: UiMsg) => number;
  reloadSessionView: (key: string) => Promise<void>;
  beginScrollFreeze: (key: string) => void;
  ensureIdle: (key: string) => Promise<void>;
  truncateRequest: (key: string, userIndex: number, kind: string, cp: string, summary: string) => Promise<void>;
  tick: () => Promise<void>;
  truncateViewBefore: (key: string, id: string) => boolean;
  restoreToComposer?: (m: UiMsg) => Promise<void> | void;
  pushMsg: (key: string, msg: UiMsg) => void;
  nextId: () => string;
  contentText: (c: unknown) => string;
  splitConvBlocks: (t: string) => { text: string; convs: unknown[] };
  splitRefLine: (t: string) => { text: string; files: unknown[]; abilities: unknown[] };
  partsFromStoredMessage: (m: StoredMsg) => unknown[];
  attachToolPreview: (parts: unknown[], id: string, preview: string) => unknown[];
  mergeAssistantRun: (msgs: UiMsg[]) => UiMsg[];
}

export function createSessionController(deps: SessionControllerDeps) {
  let loadSessionSeq = 0;

  /**
   * 统一清理会话/工作区作用域内的瞬态 UI 状态（防止切会话或切项目遗留脏弹窗/脏面板）。
   */
  function resetSessionScopedUi(
    opts: { clearEdit?: boolean; resetPanels?: boolean; clearPreviewCache?: boolean } = {}
  ) {
    deps.setSubagentPanelOpen(false);
    const { rpTabs } = deps.getState();
    if (rpTabs.some((t) => t.kind === 'subagent')) {
      deps.setRpTabs(rpTabs.filter((t) => t.kind !== 'subagent'));
    }
    if (opts.clearEdit) deps.setEditTarget(null);
    if (opts.resetPanels) deps.resetScopedPanels(opts.clearPreviewCache);
  }

  function setCurSession(id: string | null, skipComposer = false) {
    const prev = deps.getState().currentSessionId || '@new';
    const next = id || '@new';
    if (prev !== next) {
      resetSessionScopedUi({ clearEdit: !skipComposer });
    }
    if (!skipComposer && prev !== next) {
      deps.persistComposer(prev);
      deps.restoreComposer(next);
    }
    deps.setCurrentSessionId(id);
    try {
      sessionStorage.setItem('curSession', id || '@new');
    } catch {}
  }

  function usageFromServer(su: ServerUsageRaw): SessionUsageSnapshot {
    return {
      ctx: {
        projected: su.projected ?? su.tokens ?? 0,
        pressure: su.pressure ?? null,
        window: su.window ?? su.budget ?? 0,
        breakdown: {
          messages: su.messages || 0,
          tools: su.tools || 0,
          system: su.system || 0,
          other: su.other || 0,
          tools_schema: su.tools_schema || 0,
        },
      },
      api: {
        prompt: su.api_prompt || 0,
        cached: su.api_cached || 0,
      },
    };
  }

  function restoreUsage(key: string) {
    const s = deps.getState();
    const u = s.usageBySession[key] || s.serverUsage[key];
    const win = s.ctxWindow || (u ? u.ctx.window : s.ctxUsage.window) || 0;
    if (u && !s.usageBySession[key]) {
      deps.setUsageBySession({ ...s.usageBySession, [key]: u });
    }
    if (u && u.ctx.window !== win) {
      const latest = deps.getState().usageBySession;
      deps.setUsageBySession({ ...latest, [key]: { ...u, ctx: { ...u.ctx, window: win } } });
    }
    deps.setCtxUsage(
      u ? { ...u.ctx, window: win } : { projected: 0, pressure: null, window: win, breakdown: null }
    );
    deps.setApiTotals(u ? u.api : { prompt: 0, cached: 0 });
  }

  function rebuildFromSession(msgs: StoredMsg[]): UiMsg[] {
    const out: UiMsg[] = [];
    const seen = new Map<string, number>();
    const stableId = (m: StoredMsg) => {
      const sig = [
        m.role || '',
        m.ts || '',
        m.kind || '',
        deps.contentText(m.content).slice(0, 120),
        (m.tool_calls || []).map((tc) => tc.id || '').join(','),
      ].join('|');
      let h = 2166136261;
      for (let i = 0; i < sig.length; i++) {
        h ^= sig.charCodeAt(i);
        h = Math.imul(h, 16777619);
      }
      const base = 'srv-' + (h >>> 0).toString(36);
      const n = seen.get(base) || 0;
      seen.set(base, n + 1);
      return n ? `${base}-${n}` : base;
    };
    for (const m of msgs) {
      if (m.model_only) {
        if (m.kind === 'bg_task_wake') {
          out.push({
            id: stableId(m),
            role: 'system',
            kind: 'wake_break',
            content: '',
          });
        }
        continue;
      }
      if (m.role === 'user') {
        const split = deps.splitConvBlocks(deps.contentText(m.content));
        const refSplit = deps.splitRefLine(split.text);
        out.push({
          id: stableId(m),
          role: 'user',
          content: refSplit.text,
          files: refSplit.files.length ? refSplit.files : undefined,
          abilities: refSplit.abilities.length ? refSplit.abilities : undefined,
          attachments: m.attachments || undefined,
          convs: m.convs && m.convs.length ? m.convs : split.convs.length ? split.convs : undefined,
          steered: !!m.steered,
          interrupted: !!m.interrupted,
          ts: m.ts,
          cp: m.cp,
        });
      } else if (m.role === 'assistant') {
        out.push({
          id: stableId(m),
          role: 'assistant',
          content: deps.contentText(m.content),
          thinking: m.reasoning_content || '',
          tools: (m.tool_calls || []).map((tc) => ({
            id: tc.id,
            name: tc.function?.name || '?',
            args: tc.function?.arguments || '',
            status: 'ok',
            preview: '',
          })),
          parts: deps.partsFromStoredMessage({
            reasoning_content: m.reasoning_content,
            reasoning_ms: m.reasoning_ms,
            content: deps.contentText(m.content),
            tool_calls: m.tool_calls,
          }),
          streaming: false,
          workMs: m.work_ms || 0,
          stepMs: m.step_ms || 0,
          thinkMs: m.reasoning_ms || 0,
          stats: m.stats || null,
          ts: m.ts,
        });
      } else if (m.role === 'system') {
        out.push({
          id: stableId(m),
          role: 'system',
          content: deps.contentText(m.content),
          kind: m.kind,
          ts: m.ts,
        });
      } else if (m.role === 'tool') {
        const asst = [...out]
          .reverse()
          .find((x) => x.role === 'assistant' && (x.tools || []).some((t) => t.id === m.tool_call_id));
        const t = asst && asst.tools?.find((x) => x.id === m.tool_call_id);
        if (t && m.tool_call_id) {
          t.preview = deps.contentText(m.content).slice(0, 300);
          asst.parts = deps.attachToolPreview(asst.parts || [], m.tool_call_id, t.preview);
        }
      }
    }
    return deps.mergeAssistantRun(out);
  }

  function moveMapKey<T>(map: Record<string, T>, from: string, to: string, setter: (v: Record<string, T>) => void) {
    if (!map[from]) return false;
    const next = { ...map };
    next[to] = next[from];
    delete next[from];
    setter(next);
    return true;
  }

  function rekey(from: string, to: string) {
    if (!from || from === to) return;
    const isCur = deps.curKey() === from;
    if (isCur) deps.persistComposer(from);
    threadLedger.rekey(from, to);
    const cmap = deps.composerMap();
    if (cmap[from]) {
      cmap[to] = cmap[from];
      delete cmap[from];
      deps.composerWrite(cmap);
    }
    const s = deps.getState();
    const arr = s.sessionMsgs[from] || [];
    const nextMsgs = { ...s.sessionMsgs };
    delete nextMsgs[from];
    nextMsgs[to] = arr;
    deps.setSessionMsgs(nextMsgs);

    moveMapKey(s.streams, from, to, deps.setStreams);
    moveMapKey(s.outbox, from, to, deps.setOutbox);
    moveMapKey(s.worktreeBySession, from, to, deps.setWorktreeBySession);
    moveMapKey(s.worktreeOptIn, from, to, deps.setWorktreeOptIn);
    moveMapKey(s.termBySession, from, to, deps.setTermBySession);
    if (moveMapKey(s.computerLogBySession, from, to, deps.setComputerLogBySession)) {
      deps.saveComputerLogs();
    }
    moveMapKey(s.usageBySession, from, to, deps.setUsageBySession);
    moveMapKey(s.approvalBySession, from, to, deps.setApprovalBySession);
    moveMapKey(s.guided, from, to, deps.setGuided);
    deps.setChatSeq((prev) => {
      if (!(from in prev)) return prev;
      const next = { ...prev, [to]: prev[from] };
      delete next[from];
      return next;
    });

    if (isCur) {
      setCurSession(to, true);
      deps.setMessages(arr);
    }
    deps.syncCur();
    if (from === '@new') void loadSessions();
  }

  async function loadSessions(autoPick = false, restoreSaved = false) {
    try {
      const r = await apiGet<{
        project?: string;
        sessions?: SessionListItem[];
        workspace_born?: Record<string, number>;
      }>('/api/sessions');
      deps.setProjectName(r.project || '');
      const list = r.sessions || [];
      deps.setSessions(list);
      deps.setWorkspaceBorn(r.workspace_born || {});
      const { currentSessionId, workspace } = deps.getState();
      if (autoPick && currentSessionId === null) {
        let restored = false;
        if (restoreSaved) {
          let saved = '';
          try {
            saved = sessionStorage.getItem('curSession') || '';
          } catch {}
          if (saved === '@new') {
            restored = true;
          } else if (saved) {
            const hit = list.find((x) => x.id === saved);
            if (
              hit &&
              !hit.archived &&
              hit.workspace &&
              deps.normPath(hit.workspace).toLowerCase() === deps.normPath(workspace).toLowerCase() &&
              !deps.isLegacySession(hit)
            ) {
              await loadSession(saved);
              restored = true;
            }
          }
        }
        if (!restored) {
          const sameWs = (a: string, b: string) =>
            deps.normPath(a).replace(/\//g, '\\').toLowerCase() ===
            deps.normPath(b).replace(/\//g, '\\').toLowerCase();
          const tsOf = (x: SessionListItem) => {
            const raw = x.updated_at || x.created_at || '';
            const t = Date.parse(raw);
            return Number.isFinite(t) ? t : 0;
          };
          const valid = list.filter((x) => !x.archived && x.workspace && !deps.isLegacySession(x));
          // 重启兜底（restoreSaved=true）：优先选跨工作区全局最近有消息互动的会话（open 端点会自动切回对应项目）；
          // 显式切项目（restoreSaved=false）：只选目标项目自己的会话，绝不能跨项目打开别的会话把刚切好的项目弹回去。
          const byRecentAll = [...valid].sort((a, b) => tsOf(b) - tsOf(a));
          const mine = byRecentAll.filter((x) => sameWs(x.workspace || '', workspace));
          const pick = restoreSaved
            ? byRecentAll.find((x) => (x.count || 0) > 0) || mine[0] || byRecentAll[0]
            : mine.find((x) => (x.count || 0) > 0) || mine[0];
          if (pick) await loadSession(pick.id);
        }
      }
    } catch (e: unknown) {
      deps.setSessions([]);
      if (autoPick) deps.setStartupError(`[启动失败] 读取会话列表失败：${e instanceof Error ? e.message : String(e)}`);
    }
  }

  async function refreshSessionsAndDropStale() {
    const seq = loadSessionSeq;
    const beforeList = deps.getState().sessions;
    const before = new Map<string, number>(
      beforeList.map((s) => [s.id, s.count === undefined ? -1 : s.count])
    );
    await loadSessions();
    if (seq !== loadSessionSeq) return;
    if (!before.size) return;
    const s = deps.getState();
    const changed: string[] = [];
    for (const item of s.sessions) {
      const prev = before.get(item.id);
      if (prev === undefined) continue;
      if ((item.count === undefined ? -1 : item.count) !== prev) changed.push(item.id);
    }
    if (!changed.length) return;
    const next = { ...s.sessionMsgs };
    const cur = s.currentSessionId;
    for (const id of changed) {
      if (!s.streams[id] && id !== cur) delete next[id];
    }
    deps.setSessionMsgs(next);
    if (cur && changed.includes(cur) && !s.streams[cur]) {
      if (s.scrollFreeze) return;
      if (s.selfTruncatedKey === cur && Date.now() - s.selfTruncatedAt < 8000) return;
      if (s.selfCompactedKey === cur && Date.now() - s.selfCompactedAt < 8000) return;
      try {
        const requestedAt = Date.now();
        const r = await apiGet<{
          messages?: StoredMsg[];
        }>(`/api/session?id=${encodeURIComponent(cur)}`);
        if (seq !== loadSessionSeq || deps.getState().currentSessionId !== cur) return;
        if (Array.isArray(r.messages) && r.messages.length) {
          const stNow = deps.getState();
          const rebuilt = deps.withRunningCompacts(cur, rebuildFromSession(r.messages));
          const rec = threadLedger.reconcileSnapshot(
            cur,
            stNow.sessionMsgs[cur] || [],
            rebuilt,
            requestedAt,
            { streaming: !!stNow.streams[cur] }
          );
          if (rec.applied) {
            await deps.swapMsgsKeepScroll(cur, rec.messages);
            deps.syncCur();
          }
        }
      } catch {}
    }
  }

  async function loadSession(id: string) {
    const seq = ++loadSessionSeq;
    const s0 = deps.getState();
    if (s0.streams[id]) {
      setCurSession(id);
      const hit = s0.sessions.find((x) => x.id === id);
      if (hit?.title !== undefined) deps.setCurrentTitle(hit.title);
      deps.syncCur();
      restoreUsage(id);
      deps.setDockCp(null);
      deps.refreshDock();
      return;
    }
    try {
      const requestedAt = Date.now();
      const r = await apiPost<{
        error?: string;
        warning?: string;
        switched?: boolean;
        title?: string;
        worktree?: unknown;
        usage?: ServerUsageRaw;
        messages?: StoredMsg[];
      }>('/api/sessions/open', { id });
      if (seq !== loadSessionSeq) return;
      if (r.error) {
        await deps.confirmAsk(`打开会话失败：${r.error}`, true);
        return;
      }
      setCurSession(id);
      const s1 = deps.getState();
      deps.setCurrentTitle(r.title || s1.sessions.find((x) => x.id === id)?.title || '');
      if (r.worktree) {
        deps.setWorktreeBySession({ ...s1.worktreeBySession, [id]: r.worktree });
      } else {
        if (s1.worktreeBySession[id]) {
          const nextWt = { ...s1.worktreeBySession };
          delete nextWt[id];
          deps.setWorktreeBySession(nextWt);
        }
        if (s1.worktreeOptIn[id]) {
          const nextOpt = { ...s1.worktreeOptIn };
          delete nextOpt[id];
          deps.setWorktreeOptIn(nextOpt);
        }
      }
      if (r.usage) {
        deps.setServerUsage({ ...deps.getState().serverUsage, [id]: usageFromServer(r.usage) });
      }
      const stOpen = deps.getState();
      const curMsgs = stOpen.sessionMsgs;
      const existing = curMsgs[id] || [];
      const rebuilt = rebuildFromSession(r.messages || []);
      const rec = threadLedger.reconcileSnapshot(id, existing, rebuilt, requestedAt, {
        streaming: !!stOpen.streams[id],
        force: !existing.length,
      });
      if (rec.applied) {
        deps.setSessionMsgs({ ...curMsgs, [id]: rec.messages });
      }
      const c = await apiGet<{ running?: boolean; pending_steers?: string[] }>(
        `/api/cancel?session=${encodeURIComponent(id)}`
      ).catch(() => null);
      if (seq !== loadSessionSeq) return;
      if (c) {
        const stashed = deps.readLiveStash(id);
        const cur = deps.getState();
        if (c.running && !cur.streams[id]) {
          if (!cur.guided[id] && Array.isArray(c.pending_steers) && c.pending_steers.length) {
            deps.setGuided({ ...cur.guided, [id]: c.pending_steers.map((t) => ({ text: t })) });
          }
          if (stashed && Array.isArray(stashed.msgs) && stashed.msgs.length) {
            const msgs = stashed.msgs.map((m) => (m.streaming ? { ...m, streaming: false } : m));
            let lastUser = -1;
            let li = -1;
            for (let j = msgs.length - 1; j >= 0; j--) {
              if (lastUser < 0 && msgs[j].role === 'user') lastUser = j;
              if (li < 0 && msgs[j].role === 'assistant') li = j;
              if (lastUser >= 0 && li >= 0) break;
            }
            if (li >= 0 && li > lastUser) {
              msgs[li] = { ...msgs[li], streaming: true };
            } else {
              msgs.push({
                id: deps.nextId(),
                role: 'assistant',
                content: '',
                thinking: '',
                tools: [],
                parts: [],
                streaming: true,
                workStartedAt: Date.now(),
                ts: Date.now(),
              });
            }
            deps.setSessionMsgs({ ...deps.getState().sessionMsgs, [id]: msgs });
            deps.setChatSeq((prev) => ({ ...prev, [id]: stashed.seq || 0 }));
            deps.attachLiveSession(id);
          } else {
            // 无快照（如超 2MB 限额或新开页）：以最后一个 user 消息为界，挂载流式占位气泡并从 after=0 重放事件流
            let lastUser = -1;
            for (let j = rebuilt.length - 1; j >= 0; j--) {
              if (rebuilt[j].role === 'user') {
                lastUser = j;
                break;
              }
            }
            const baseMsgs = lastUser >= 0 ? rebuilt.slice(0, lastUser + 1) : rebuilt;
            const liveMsgs: UiMsg[] = [
              ...baseMsgs,
              {
                id: deps.nextId(),
                role: 'assistant',
                content: '',
                thinking: '',
                tools: [],
                parts: [],
                streaming: true,
                workStartedAt: Date.now(),
                ts: Date.now(),
              },
            ];
            deps.setSessionMsgs({ ...deps.getState().sessionMsgs, [id]: liveMsgs });
            deps.setChatSeq((prev) => ({ ...prev, [id]: 0 }));
            deps.attachLiveSession(id);
          }
        }
        if (stashed && Array.isArray(stashed.outbox) && stashed.outbox.length) {
          deps.restoreQueuedOutbox(id, stashed.outbox);
          if (!c.running) {
            deps.clearLiveStash();
            deps.drainOutbox(id);
          }
        }
      }

      deps.syncCur();
      restoreUsage(id);
      if (!(r.messages || []).length) {
        const s2 = deps.getState();
        const prevU = s2.usageBySession[id];
        const win = s2.ctxWindow || (prevU ? prevU.ctx.window : s2.ctxUsage.window) || 0;
        const emptyCtx = { projected: 0, pressure: null, window: win, breakdown: null };
        deps.setUsageBySession({
          ...s2.usageBySession,
          [id]: { ctx: emptyCtx, api: prevU ? prevU.api : { prompt: 0, cached: 0 } },
        });
        deps.setCtxUsage(emptyCtx);
      }
      deps.setDockCp(null);
      if (r.warning) await deps.confirmAsk(r.warning, true);
      if (seq !== loadSessionSeq) return;
      if (r.switched) {
        await deps.loadSettings();
        await loadSessions();
      }
      if (seq !== loadSessionSeq) return;
      deps.refreshDock();
      deps.resetScopedPanels();
    } catch {}
  }

  async function startNewSession(targetWorkspace?: string) {
    const seq = ++loadSessionSeq;
    if (deps.getState().streams['@new']) return;
    const wsOverride =
      typeof targetWorkspace === 'string' && targetWorkspace.trim()
        ? targetWorkspace.trim()
        : '';
    setCurSession(null);
    deps.setCurrentTitle('');
    deps.setDockCp(null);
    deps.setSessionMsgs({ ...deps.getState().sessionMsgs, '@new': [] });
    deps.syncCur();
    restoreUsage('@new');
    try {
      const r = await apiPost<{
        ok?: boolean;
        id?: string;
        title?: string;
        workspace?: string;
        error?: string;
      }>('/api/sessions/new', wsOverride ? { workspace: wsOverride } : undefined);
      if (seq !== loadSessionSeq) return;
      if (r.ok && r.id) {
        rekey('@new', r.id);
        resetSessionScopedUi({ resetPanels: true, clearPreviewCache: true });
        deps.setCurrentTitle(r.title || '');
        const createdWs = (r.workspace || wsOverride || deps.getState().workspace || '').trim();
        if (createdWs && createdWs !== deps.getState().workspace) {
          await deps.loadSettings();
        }
        const ws = createdWs || deps.getState().workspace;
        if (ws) {
          const flags = { ...deps.getState().expandedFlags, [ws]: true };
          deps.setExpandedFlags(flags);
          localStorage.setItem('projExpanded', JSON.stringify(flags));
        }
        await loadSessions();
      } else if (r.error) {
        await deps.confirmAsk(`新建会话失败：${r.error}`, true);
      }
    } catch (e: unknown) {
      await deps.confirmAsk(`新建会话失败：${e instanceof Error ? e.message : String(e)}`, true);
    }
  }

  async function deleteSession(id: string) {
    if (!(await deps.confirmAsk('删除这条会话？其余会话不受影响'))) return;
    await apiDelete(`/api/session?id=${encodeURIComponent(id)}`).catch(() => {});
    threadLedger.clearSession(id);
    if (id === deps.getState().currentSessionId) {
      await startNewSession();
      return;
    }
    void loadSessions();
  }

  async function settleCurrentSessionAfterListChange() {
    const { currentSessionId, sessions, workspace } = deps.getState();
    if (!currentSessionId) return;
    const cur = sessions.find((x) => x.id === currentSessionId);
    if (cur) return;
    if (!workspace) {
      await startNewSession();
      return;
    }
    const ws = deps.normPath(workspace).replace(/\//g, '\\').toLowerCase();
    const tsOf = (x: SessionListItem) => {
      const raw = x.updated_at || x.created_at || '';
      const t = Date.parse(raw);
      return Number.isFinite(t) ? t : 0;
    };
    const next = [...sessions]
      .filter(
        (x) =>
          x.id !== currentSessionId &&
          !x.archived &&
          x.workspace &&
          deps.normPath(x.workspace).replace(/\//g, '\\').toLowerCase() === ws
      )
      .sort((a, b) => tsOf(b) - tsOf(a))[0];
    if (next) await loadSession(next.id);
    else await startNewSession();
  }

  async function forkSession(id: string) {
    deps.setSessMenuId(null);
    try {
      const r = await apiPost<{ id?: string }>('/api/sessions/fork', { id });
      await loadSessions();
      if (r.id) await loadSession(r.id);
    } catch (e: unknown) {
      await deps.confirmAsk(`分叉失败：${e instanceof Error ? e.message : String(e)}`, true);
    }
  }

  async function rollbackMsg(m: UiMsg) {
    const key = deps.curKey();
    deps.setEditTarget(null);
    if (
      !(await deps.confirmAsk(
        m.cp
          ? '回滚到这条消息？\n工作区文件会恢复到它发出前的检查点状态，这条和它之后的所有消息都会删除，不可恢复。'
          : '回滚到这条消息？\n这条消息没有文件基线记录（旧会话），只回滚对话、文件不动；这条和它之后的所有消息都会删除。'
      ))
    ) {
      return;
    }
    const wasPinned = deps.getState().chatPinned;
    const userIndex = deps.fileUserIndex(key, m);
    if (userIndex < 0) {
      await deps.reloadSessionView(key);
      await deps.confirmAsk('页面数据已刷新，请重新选择要回滚的消息', true);
      return;
    }
    if (!wasPinned) deps.beginScrollFreeze(key);
    await deps.ensureIdle(key);
    try {
      await deps.truncateRequest(
        key,
        userIndex,
        'rollback',
        m.cp || '',
        deps.contentText(m.content).trim().slice(0, 80)
      );
      const st = deps.getState();
      if (st.scrollFreeze && st.chatBody) {
        deps.setScrollSpacerPx(st.chatBody.clientHeight);
        await deps.tick();
        st.scrollFreeze.truncated = true;
      }
      if (deps.truncateViewBefore(key, m.id)) {
        deps.setSelfTruncated(key, Date.now());
        if (wasPinned) deps.setChatPinned(true);
        void deps.restoreToComposer?.(m);
        void loadSessions();
      } else if (deps.getState().scrollFreeze) {
        deps.setScrollFreeze(null);
      }
    } catch (e: unknown) {
      deps.setScrollFreeze(null);
      deps.setScrollSpacerPx(0);
      const msg = e instanceof Error ? e.message : String(e);
      if (msg.includes('消息序号和会话文件对不上')) await deps.reloadSessionView(key);
      deps.pushMsg(key, { id: deps.nextId(), role: 'error', content: `[回滚失败] ${msg}` });
    }
  }

  async function forkMsg(m: UiMsg) {
    const key = deps.curKey();
    if (!key) return;
    const userIndex = deps.fileUserIndex(key, m);
    if (userIndex < 0) {
      await deps.reloadSessionView(key);
      await deps.confirmAsk('页面数据已刷新，请重新选择要分叉的消息', true);
      return;
    }
    try {
      const r = await apiPost<{ id?: string; error?: string }>('/api/sessions/fork', {
        id: key,
        user_index: userIndex,
      });
      if (!r.id) throw new Error(r.error || '分叉失败');
      await loadSessions();
      await loadSession(r.id);
    } catch (e: unknown) {
      await deps.confirmAsk(`分叉失败：${e instanceof Error ? e.message : String(e)}`, true);
    }
  }

  async function applyWorkspace(path: string, opts?: { autoPick?: boolean }) {
    try {
      const d = await apiPost<{ error?: string }>('/api/workspace', { path });
      if (d?.error) throw new Error(d.error);

      deps.setApprovalMode('auto');
      deps.setApprovalBySession({ ...deps.getState().approvalBySession, '@new': 'auto' });
      localStorage.setItem('approvalMode', 'auto');
      localStorage.removeItem('fullAccessAcked');
      apiPost('/api/approval-mode', { mode: 'auto', session: '' }).catch(() => {});

      setCurSession(null);

      const s = deps.getState();
      const liveStreams: Record<string, StreamState> = {};
      const liveMsgs: Record<string, UiMsg[]> = {};
      const liveOut: Record<string, unknown[]> = {};
      const liveUsage: Record<string, SessionUsageSnapshot> = {};
      const liveGuided: Record<string, unknown[]> = {};
      for (const k of Object.keys(s.streams)) {
        const st = s.streams[k];
        if (!st) continue;
        if (k === '@new') {
          try {
            st.controller.abort();
          } catch {}
          continue;
        }
        liveStreams[k] = st;
        if (s.sessionMsgs[k]) liveMsgs[k] = s.sessionMsgs[k];
        if (s.outbox[k]) liveOut[k] = s.outbox[k];
        if (s.usageBySession[k]) liveUsage[k] = s.usageBySession[k];
        if (s.guided[k]) liveGuided[k] = s.guided[k];
      }
      deps.setStreams(liveStreams);
      deps.setStreaming(false);
      deps.setController(null);
      deps.setSessionMsgs(liveMsgs);
      deps.setOutbox(liveOut);
      deps.setUsageBySession(liveUsage);
      deps.setGuided(liveGuided);
      deps.syncCur();
      restoreUsage('@new');

      await deps.loadSettings();
      await loadSessions(opts?.autoPick !== false);

      const ws = deps.getState().workspace;
      const flags = ws
        ? { ...deps.getState().expandedFlags, [ws]: true }
        : deps.getState().expandedFlags;
      deps.setExpandedFlags(flags);
      localStorage.setItem('projExpanded', JSON.stringify(flags));

      resetSessionScopedUi({ resetPanels: true, clearPreviewCache: true });
    } catch (e: unknown) {
      await deps.confirmAsk(`切换项目失败：${e instanceof Error ? e.message : String(e)}`, true);
    }
  }

  async function openScheduleSession(id: string) {
    if (!id) return;
    deps.setSettingsOpen(false);
    await loadSession(id);
  }

  return {
    resetSessionScopedUi,
    setCurSession,
    usageFromServer,
    restoreUsage,
    rebuildFromSession,
    rekey,
    loadSessions,
    refreshSessionsAndDropStale,
    loadSession,
    startNewSession,
    deleteSession,
    settleCurrentSessionAfterListChange,
    forkSession,
    rollbackMsg,
    forkMsg,
    applyWorkspace,
    openScheduleSession,
  };
}
