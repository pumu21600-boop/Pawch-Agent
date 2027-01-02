// SSE 流式分发、发送队列（outbox）、引导/打断、重附着与服务端对账控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { apiGet, apiPost } from '../api';
import { threadLedger } from '../session/threadStateLedger.js';

export interface StreamAttachment {
  name?: string;
  mime?: string;
  data?: string;
  [k: string]: unknown;
}

export interface StreamFileRef {
  path: string;
  size?: number;
  [k: string]: unknown;
}

export interface StreamAbilityRef {
  ref: string;
  [k: string]: unknown;
}

export interface StreamToolCall {
  id: string;
  name: string;
  args: string;
  status: string;
  preview?: string;
}

export interface StreamPart {
  type?: string;
  text?: string;
  approval?: { id: string; [k: string]: unknown };
  [k: string]: unknown;
}

export interface StreamMsg {
  id: string;
  role: string;
  content?: string;
  thinking?: string;
  tools?: StreamToolCall[];
  parts?: StreamPart[];
  streaming?: boolean;
  queued?: boolean;
  steered?: boolean;
  interrupted?: boolean;
  workStartedAt?: number;
  thinkMs?: number;
  thinkPhaseStart?: number;
  stats?: Record<string, unknown>;
  approval?: { id: string; decided?: boolean | null; [k: string]: unknown };
  question?: { id: string; answered?: unknown; [k: string]: unknown };
  files?: StreamFileRef[];
  abilities?: StreamAbilityRef[];
  attachments?: StreamAttachment[];
  convs?: unknown[];
  ts?: number;
  [k: string]: unknown;
}

export interface StreamOutboxItem {
  id: string;
  text: string;
  atts: StreamAttachment[];
  convs?: unknown[];
  refs?: string[];
  files?: StreamFileRef[];
  abilities?: StreamAbilityRef[];
  ts?: number;
}

export interface StreamEntry {
  asstId: string;
  controller: AbortController;
  attach?: boolean;
}

export interface StreamUsageSnapshot {
  ctx: {
    projected: number;
    pressure: number | null;
    window: number;
    breakdown: unknown;
  };
  api: { prompt: number; cached: number };
}

export interface StreamResumeOpts {
  session: string;
  asstId: string;
  after: number;
  stale?: boolean;
  resyncRequired?: boolean;
  latestSeq?: number;
}

export interface StreamDeliverOpts {
  resume?: StreamResumeOpts | null;
  convs?: unknown[];
  refs?: string[];
  files?: StreamFileRef[];
  abilities?: StreamAbilityRef[];
  bubbleId?: string;
  steer?: boolean;
  silentSteer?: boolean;
  interrupt?: boolean;
  promote?: boolean;
  /** 内部自动唤醒（如后台任务结束）：仅模型可见，不渲染用户气泡 */
  modelOnly?: boolean;
}

interface StreamSsePayload {
  seq?: number;
  resync_required?: boolean;
  oldest_seq?: number;
  latest_seq?: number;
  session?: string;
  worktree?: unknown;
  queued?: boolean;
  steered?: boolean;
  turn?: { messages?: { content?: string; ts?: number }[] };
  steer?: { messages?: { content?: unknown; interrupted?: boolean; ts?: number }[] };
  content?: string;
  reasoning?: string;
  reset?: { content?: number; reasoning?: number; tool_ids?: string[] };
  tool_call?: { id?: string; name: string; args: string };
  tool_call_args?: { id?: string; name: string; args: string };
  tool_result?: { id?: string; name: string; ok: boolean; preview: string };
  approval_request?: {
    id: string;
    tool: string;
    args: unknown;
    risk?: number;
    risk_label?: string;
    reason?: string;
  };
  approval_decided?: { id: string; approved: boolean };
  ask_request?: Record<string, unknown>;
  ask_timeout?: { id: string };
  compact_started?: { id: string; text?: string };
  compact_done?: { id: string; text?: string };
  compact_failed?: { id: string; text?: string };
  context_usage?: { projected?: number; pressure?: number | null; window?: number; breakdown?: unknown };
  api_usage?: { prompt_tokens?: number; cached_tokens?: number };
  turn_stats?: Record<string, unknown>;
  step_limit?: number;
  error?: string;
  restarted?: boolean;
  cancelled?: boolean;
  done?: boolean;
  task_baseline?: { id: string };
  checkpoint?: { id: string; [k: string]: unknown };
  [k: string]: unknown;
}

export interface StreamControllerState {
  currentSessionId: string | null;
  editTarget: unknown;
  input: string;
  pendingAttachments: StreamAttachment[];
  pendingConvs: unknown[];
  pendingFiles: StreamFileRef[];
  pendingAbilities: StreamAbilityRef[];
  sessionMsgs: Record<string, StreamMsg[]>;
  streams: Record<string, StreamEntry>;
  outbox: Record<string, StreamOutboxItem[]>;
  guided: Record<string, { text: string }[]>;
  chatSeq: Record<string, number>;
  worktreeBySession: Record<string, unknown>;
  worktreeOptIn: Record<string, boolean>;
  composerConfigId: string;
  activeConfigId: string;
  composerModel: string;
  model: string;
  configs: { id: string; base_url?: string; [k: string]: unknown }[];
  baseUrl: string;
  composerThinkVal: string;
  approvalBySession: Record<string, string>;
  approvalMode: string;
  workspace: string;
  ctxWindow: number;
  ctxUsage: StreamUsageSnapshot['ctx'];
  rpTab: string;
  controller: AbortController | null;
}

export interface StreamControllerDeps {
  LIVE_SID_KEY: string;
  getState: () => StreamControllerState;
  curKey: () => string;
  setInput: (v: string) => void;
  setRefTokens: (v: string[]) => void;
  setPendingAttachments: (v: StreamAttachment[]) => void;
  setPendingConvs: (v: unknown[]) => void;
  setPendingFiles: (v: StreamFileRef[]) => void;
  setPendingAbilities: (v: StreamAbilityRef[]) => void;
  setPlusMenuOpen: (v: boolean) => void;
  setAbilityMenuOpen: (v: boolean) => void;
  setModelMenuOpen: (v: boolean) => void;
  setCurrentTitle: (v: string) => void;
  setStreams: (v: Record<string, StreamEntry>) => void;
  setOutbox: (v: Record<string, StreamOutboxItem[]>) => void;
  setGuided: (v: Record<string, { text: string }[]>) => void;
  setChatSeq: (fn: (prev: Record<string, number>) => Record<string, number>) => void;
  setWorktreeBySession: (v: Record<string, unknown>) => void;
  clearSessionWorktreeState?: (sid: string) => void;
  setSessionMsgs: (v: Record<string, StreamMsg[]>) => void;
  setUsageBySession: (fn: (prev: Record<string, StreamUsageSnapshot>) => Record<string, StreamUsageSnapshot>) => void;
  setCtxUsage: (v: StreamUsageSnapshot['ctx']) => void;
  setApiTotals: (v: StreamUsageSnapshot['api']) => void;
  bumpTraceReload: () => void;
  saveComposerEdit: () => Promise<void>;
  usedConvs: (convs: unknown[], msg: string) => unknown[];
  convBlocks: (convs: unknown[]) => string;
  tick: () => Promise<void>;
  resetComposerHeight: () => void;
  persistComposer: (key: string) => void;
  nextId: () => string;
  pushMsg: (key: string, msg: StreamMsg) => void;
  updMsgs: (key: string, fn: (arr: StreamMsg[]) => StreamMsg[]) => void;
  patchAsst: (key: string, asstId: string, fn: (m: StreamMsg) => StreamMsg) => void;
  syncCur: () => void;
  pinToBottom?: () => void;
  rekey: (from: string, to: string) => void;
  endTurn: (m: StreamMsg) => StreamMsg;
  contentText: (c: unknown) => string;
  appendContent: (parts: StreamPart[], text: string) => StreamPart[];
  appendThinking: (parts: StreamPart[], text: string) => StreamPart[];
  settleThinking: (parts: StreamPart[], closed: number) => StreamPart[];
  trimParts: (parts: StreamPart[], kind: string, n: number) => StreamPart[];
  settleToolArgs: (parts: StreamPart[], idx: number, name: string, args: string) => StreamPart[];
  addToolPart: (parts: StreamPart[], item: StreamToolCall & { toolIndex: number }) => StreamPart[];
  settleToolPart: (parts: StreamPart[], name: string, ok: boolean, preview: string, id: string) => StreamPart[];
  attachApprovalToToolPart: (parts: StreamPart[], appr: Record<string, unknown>) => StreamPart[];
  settleApprovalOnParts: (parts: StreamPart[], id: string, approved: boolean) => StreamPart[];
  refreshGitPane: (immediate?: boolean) => void;
  attachCpToLastUser: (key: string, id: string) => void;
  refreshDock: () => void;
  loadArtifacts: () => void;
  startCompactMarker: (key: string, id: string, text: string) => void;
  settleCompactMarker: (key: string, id: string, text: string | undefined, state: string) => void;
  warnSlowStream: (batchMs: number, count: number) => void;
  loadSessions: () => void;
  clearLiveStash: () => void;
  restoreQueuedOutbox: (key: string, items: StreamOutboxItem[]) => void;
  swapMsgsKeepScroll: (key: string, next: StreamMsg[]) => Promise<void>;
  withRunningCompacts: (key: string, msgs: StreamMsg[]) => StreamMsg[];
  rebuildFromSession: (msgs: unknown[]) => StreamMsg[];
}

export function createStreamController(deps: StreamControllerDeps) {
  const reconcileTimers: Record<string, ReturnType<typeof setInterval>> = {};
  let localSteers: string[] = [];

  function pendingRefText() {
    const s = deps.getState();
    return [...s.pendingAbilities.map((a) => a.ref), ...s.pendingFiles.map((f) => `@${f.path}`)];
  }

  function queueOut(
    key: string,
    text: string,
    atts: StreamAttachment[],
    convs: unknown[] = [],
    refs: string[] = [],
    files: StreamFileRef[] = [],
    abilities: StreamAbilityRef[] = []
  ) {
    const item: StreamOutboxItem = { id: deps.nextId(), text, atts, convs, refs, files, abilities, ts: Date.now() };
    const { outbox } = deps.getState();
    deps.setOutbox({ ...outbox, [key]: [...(outbox[key] || []), item] });
    deps.pushMsg(key, {
      id: item.id,
      role: 'user',
      content: text,
      attachments: atts,
      convs,
      files,
      abilities,
      queued: true,
      ts: item.ts,
    });
  }

  function markQueued(
    key: string,
    text: string,
    atts: StreamAttachment[],
    convs: unknown[] = [],
    files: StreamFileRef[] = [],
    abilities: StreamAbilityRef[] = []
  ) {
    const s = deps.getState();
    const arr = s.sessionMsgs[key] || [];
    const hit = [...arr].reverse().find((m) => m.role === 'user' && m.content === text && !m.queued);
    const id = hit ? hit.id : deps.nextId();
    deps.updMsgs(key, (a) =>
      hit
        ? a.map((m) => (m.id === id ? { ...m, queued: true } : m))
        : [...a, { id, role: 'user', content: text, attachments: atts, convs, files, abilities, queued: true, ts: Date.now() }]
    );
    const curOutbox = deps.getState().outbox;
    deps.setOutbox({
      ...curOutbox,
      [key]: [...(curOutbox[key] || []), { id, text, atts, convs, files, abilities, ts: Date.now() }],
    });
    return id;
  }

  function handleDelta(d: StreamSsePayload, patch: (fn: (m: StreamMsg) => StreamMsg) => void): boolean {
    if (d.content) {
      const content = d.content;
      patch((m) => {
        const closed = m.thinkPhaseStart ? Date.now() - m.thinkPhaseStart : 0;
        return {
          ...m,
          content: m.content + content,
          parts: deps.appendContent(deps.settleThinking(m.parts || [], closed), content),
          thinkMs: (m.thinkMs || 0) + closed,
          thinkPhaseStart: 0,
        };
      });
      return true;
    }
    if (d.reasoning) {
      const reasoning = d.reasoning;
      patch((m) => ({
        ...m,
        thinking: (m.thinking || '') + reasoning,
        parts: deps.appendThinking(m.parts || [], reasoning),
        thinkPhaseStart: m.thinkPhaseStart || Date.now(),
      }));
      return true;
    }
    if (d.reset) {
      const reset = d.reset;
      const dropIds = Array.isArray(reset.tool_ids) && reset.tool_ids.length > 0
        ? new Set(reset.tool_ids)
        : null;
      patch((m) => {
        let nextTools = m.tools;
        let nextParts = deps.trimParts(
          deps.trimParts(m.parts || [], 'content', reset.content || 0),
          'thinking',
          reset.reasoning || 0
        );
        if (dropIds) {
          const origTools = m.tools || [];
          const keptTools: typeof origTools = [];
          const indexMap = new Map<number, number>();
          for (let i = 0; i < origTools.length; i++) {
            const t = origTools[i];
            if (t.status === 'running' && t.id && dropIds.has(t.id)) {
              continue;
            }
            indexMap.set(i, keptTools.length);
            keptTools.push(t);
          }
          nextTools = keptTools;
          nextParts = nextParts
            .filter((p) => !(p.type === 'tool' && p.status === 'running' && p.id && dropIds.has(String(p.id))))
            .map((p) => {
              if (p.type === 'tool' && typeof p.toolIndex === 'number' && indexMap.has(p.toolIndex)) {
                const mapped = indexMap.get(p.toolIndex)!;
                return mapped === p.toolIndex ? p : { ...p, toolIndex: mapped };
              }
              return p;
            });
        }
        return {
          ...m,
          content: (m.content || '').slice(0, Math.max(0, (m.content || '').length - (reset.content || 0))),
          thinking: (m.thinking || '').slice(0, Math.max(0, (m.thinking || '').length - (reset.reasoning || 0))),
          tools: nextTools,
          parts: nextParts,
        };
      });
      return true;
    }
    return false;
  }

  function handleToolCall(d: StreamSsePayload, patch: (fn: (m: StreamMsg) => StreamMsg) => void): boolean {
    if (d.tool_call) {
      const tc = d.tool_call;
      patch((m) => {
        const closed = m.thinkPhaseStart ? Date.now() - m.thinkPhaseStart : 0;
        const tools = [...(m.tools || [])];
        const cid = tc.id || '';
        let dup = -1;
        if (cid) {
          for (let i = tools.length - 1; i >= 0; i--) {
            if (tools[i].id === cid && tools[i].status === 'running') {
              dup = i;
              break;
            }
          }
        } else {
          for (let i = tools.length - 1; i >= 0; i--) {
            if (tools[i].name === tc.name && tools[i].status === 'running') {
              dup = i;
              break;
            }
          }
        }
        if (dup >= 0) {
          tools[dup] = { ...tools[dup], args: tc.args };
          return {
            ...m,
            tools,
            parts: deps.settleToolArgs(m.parts || [], dup, tc.name, tc.args),
            thinkMs: (m.thinkMs || 0) + closed,
            thinkPhaseStart: 0,
          };
        }
        const toolIndex = (m.tools || []).length;
        return {
          ...m,
          tools: [...tools, { id: cid, name: tc.name, args: tc.args, status: 'running' }],
          parts: deps.addToolPart(deps.settleThinking(m.parts || [], closed), {
            id: cid,
            name: tc.name,
            args: tc.args,
            status: 'running',
            toolIndex,
          }),
          thinkMs: (m.thinkMs || 0) + closed,
          thinkPhaseStart: 0,
        };
      });
      return true;
    }
    if (d.tool_call_args) {
      const tca = d.tool_call_args;
      patch((m) => {
        const tools = [...(m.tools || [])];
        const cid = tca.id || '';
        let hit = -1;
        if (cid) {
          for (let i = tools.length - 1; i >= 0; i--) {
            if (tools[i].id === cid && tools[i].status === 'running') {
              hit = i;
              break;
            }
          }
        }
        if (hit < 0) {
          for (let i = tools.length - 1; i >= 0; i--) {
            if (tools[i].name === tca.name && tools[i].status === 'running') {
              hit = i;
              break;
            }
          }
        }
        if (hit < 0) return m;
        tools[hit] = { ...tools[hit], args: tca.args };
        return {
          ...m,
          tools,
          parts: deps.settleToolArgs(m.parts || [], hit, tca.name, tca.args),
        };
      });
      return true;
    }
    return false;
  }

  function handleToolResult(d: StreamSsePayload, patch: (fn: (m: StreamMsg) => StreamMsg) => void): boolean {
    if (!d.tool_result) return false;
    const tr = d.tool_result;
    patch((m) => {
      const tools = [...(m.tools || [])];
      const cid = tr.id || '';
      let hit = -1;
      if (cid) {
        for (let i = tools.length - 1; i >= 0; i--) {
          if (tools[i].id === cid && tools[i].status === 'running') {
            hit = i;
            break;
          }
        }
      }
      if (hit < 0) {
        for (let i = tools.length - 1; i >= 0; i--) {
          if (tools[i].name === tr.name && tools[i].status === 'running') {
            hit = i;
            break;
          }
        }
      }
      if (hit >= 0) {
        tools[hit] = { ...tools[hit], status: tr.ok ? 'ok' : 'fail', preview: tr.preview };
      }
      const parts = deps.settleToolPart(m.parts || [], tr.name, tr.ok, tr.preview, cid);
      if (tr.name === 'ask' && m.question && m.question.answered === null) {
        return { ...m, tools, parts, question: { ...m.question, answered: { dismissed: true } } };
      }
      return { ...m, tools, parts };
    });
    deps.refreshGitPane();
    return true;
  }

  function handleApprovalAndAsk(d: StreamSsePayload, patch: (fn: (m: StreamMsg) => StreamMsg) => void): boolean {
    if (d.approval_request) {
      const req = d.approval_request;
      patch((m) => {
        const appr = {
          id: req.id,
          tool: req.tool,
          args: req.args,
          risk: req.risk ?? 1,
          riskLabel: req.risk_label || '',
          reason: req.reason || '',
          decided: null,
        };
        const parts = deps.attachApprovalToToolPart(m.parts || [], appr);
        const inFlow = Array.isArray(parts) && parts.some((p) => p && p.approval && p.approval.id === appr.id);
        return { ...m, approval: inFlow ? { ...appr, inFlow: true } : appr, parts };
      });
      return true;
    }
    if (d.approval_decided) {
      const dec = d.approval_decided;
      patch((m) => {
        if (!(m.approval && m.approval.id === dec.id)) return m;
        return {
          ...m,
          approval: { ...m.approval, decided: dec.approved },
          parts: deps.settleApprovalOnParts(m.parts || [], dec.id, dec.approved),
        };
      });
      return true;
    }
    if (d.ask_request) {
      const askReq = d.ask_request;
      patch((m) => ({ ...m, question: { id: String(askReq.id || ''), ...askReq, answered: null } }));
      return true;
    }
    if (d.ask_timeout) {
      const to = d.ask_timeout;
      patch((m) => {
        if (!(m.question && m.question.id === to.id)) return m;
        return { ...m, question: { ...m.question, answered: { dismissed: true, timeout: true } } };
      });
      return true;
    }
    return false;
  }

  function handleCompact(d: StreamSsePayload, skey: string): boolean {
    if (d.compact_started) {
      deps.startCompactMarker(skey, d.compact_started.id, d.compact_started.text || '————正在压缩上下文————');
      return true;
    }
    if (d.compact_done) {
      deps.settleCompactMarker(skey, d.compact_done.id, d.compact_done.text, 'done');
      return true;
    }
    if (d.compact_failed) {
      deps.settleCompactMarker(
        skey,
        d.compact_failed.id,
        d.compact_failed.text || '————压缩失败，下轮结束后重试————',
        'failed'
      );
      return true;
    }
    return false;
  }

  function handleUsage(
    d: StreamSsePayload,
    skey: string,
    ac: AbortController,
    patch: (fn: (m: StreamMsg) => StreamMsg) => void
  ): boolean {
    if (d.context_usage) {
      const s = deps.getState();
      const reg0 = s.streams[skey];
      if (!(reg0 && reg0.controller !== ac)) {
        const ctx = {
          projected: d.context_usage.projected || 0,
          pressure: d.context_usage.pressure ?? null,
          window: s.ctxWindow || d.context_usage.window || 0,
          breakdown: d.context_usage.breakdown || null,
        };
        deps.setUsageBySession((prev) => ({
          ...prev,
          [skey]: { ctx, api: (prev[skey] || {}).api || { prompt: 0, cached: 0 } },
        }));
        if (skey === deps.curKey()) deps.setCtxUsage(ctx);
      }
      return true;
    }
    if (d.api_usage) {
      const s = deps.getState();
      const p = d.api_usage.prompt_tokens || 0;
      const c = d.api_usage.cached_tokens || 0;
      let nextApi = { prompt: p, cached: c };
      deps.setUsageBySession((prevMap) => {
        const prev = (prevMap[skey] || {}).api || { prompt: 0, cached: 0 };
        nextApi = { prompt: prev.prompt + p, cached: prev.cached + c };
        return {
          ...prevMap,
          [skey]: { ctx: (prevMap[skey] || {}).ctx || s.ctxUsage, api: nextApi },
        };
      });
      if (skey === deps.curKey()) deps.setApiTotals(nextApi);
      return true;
    }
    if (d.turn_stats) {
      const stats = d.turn_stats;
      patch((m) => ({ ...m, stats: { ...(m.stats || {}), ...stats } }));
      return true;
    }
    return false;
  }

  function handleDone(
    d: StreamSsePayload,
    skey: string,
    ac: AbortController,
    patch: (fn: (m: StreamMsg) => StreamMsg) => void
  ): boolean {
    if (d.step_limit) {
      patch(deps.endTurn);
      deps.pushMsg(skey, {
        id: deps.nextId(),
        role: 'error',
        content: `已达步数上限 ${d.step_limit}，本轮先停在这（进度都在，重启不丢）——回复「继续」我会接着跑；想一次跑完更多，去 config.toml 把 max_steps 调大或设 0（不限）`,
      });
      return true;
    }
    if (d.error) {
      patch(deps.endTurn);
      deps.pushMsg(skey, { id: deps.nextId(), role: 'error', content: d.error });
      return true;
    }
    if (d.restarted) {
      patch(deps.endTurn);
      return true;
    }
    if (d.cancelled) {
      patch(deps.endTurn);
      deps.pushMsg(skey, { id: deps.nextId(), role: 'system', content: '已停止' });
      return true;
    }
    if (d.done) {
      patch(deps.endTurn);
      deps.refreshGitPane(true);
      const s = deps.getState();
      if (d.seq) {
        const nextGuided = { ...s.guided };
        delete nextGuided[skey];
        deps.setGuided(nextGuided);
      }
      const reg = s.streams[skey];
      if (reg && reg.controller === ac) {
        const nextStreams = { ...s.streams };
        delete nextStreams[skey];
        deps.setStreams(nextStreams);
        deps.syncCur();
        if (s.rpTab === 'artifacts') deps.loadArtifacts();
        if (s.rpTab === 'trace') deps.bumpTraceReload();
      }
      return true;
    }
    return false;
  }

  function dispatchSseEvent(
    d: StreamSsePayload,
    ctx: {
      resume: StreamResumeOpts | null;
      effectiveMsg: string;
      atts: StreamAttachment[];
      ac: AbortController;
      stream: { asstId: string; controller: AbortController };
      getSkey: () => string;
      setSkey: (v: string) => void;
      adoptTurn?: () => void;
    }
  ) {
    let skey = ctx.getSkey();
    const patch = (fn: (m: StreamMsg) => StreamMsg) => deps.patchAsst(ctx.getSkey(), ctx.stream.asstId, fn);

    if (d.session && !ctx.resume) {
      deps.rekey(skey, d.session);
      skey = d.session;
      ctx.setSkey(skey);
      if ('worktree' in d) {
        if (d.worktree) {
          deps.setWorktreeBySession({ ...deps.getState().worktreeBySession, [skey]: d.worktree });
        } else if (deps.clearSessionWorktreeState) {
          deps.clearSessionWorktreeState(skey);
        } else {
          const next = { ...deps.getState().worktreeBySession };
          delete next[skey];
          deps.setWorktreeBySession(next);
        }
      }
      return;
    }
    if ('worktree' in d) {
      if (d.worktree) {
        deps.setWorktreeBySession({ ...deps.getState().worktreeBySession, [skey]: d.worktree });
      } else if (deps.clearSessionWorktreeState) {
        deps.clearSessionWorktreeState(skey);
      } else {
        const next = { ...deps.getState().worktreeBySession };
        delete next[skey];
        deps.setWorktreeBySession(next);
      }
      return;
    }
    if (d.queued && !ctx.resume) {
      deps.updMsgs(skey, (a) => a.filter((m) => m.id !== ctx.stream.asstId));
      const qid = markQueued(skey, ctx.effectiveMsg, ctx.atts);
      const curOut = deps.getState().outbox;
      deps.setOutbox({ ...curOut, [skey]: (curOut[skey] || []).filter((x) => x.id !== qid) });
      reconcileServerQueued(skey);
      return;
    }
    if (d.steered) {
      deps.updMsgs(skey, (a) => a.filter((m) => m.id !== ctx.stream.asstId));
      return;
    }
    if (d.interrupted) {
      return;
    }
    // 若 steer / interrupt 请求触发服务端 M2 接管（上一轮刚结束，由本次响应直接跑新轮），
    // 在首个真实轮次事件到达时惰性物化助手气泡并登记 streams，杜绝回复隐身或空泡残留。
    if (
      !ctx.resume &&
      ctx.adoptTurn &&
      (d.content ||
        d.reasoning ||
        d.tool_call ||
        d.turn_stats ||
        d.task_baseline ||
        d.checkpoint ||
        d.step_limit ||
        d.approval_request ||
        d.ask_request)
    ) {
      ctx.adoptTurn();
    }
    if (d.turn) {
      const s = deps.getState();
      if ((s.guided[skey] || []).length) {
        const nextGuided = { ...s.guided };
        delete nextGuided[skey];
        deps.setGuided(nextGuided);
      }
      const adds: StreamMsg[] = [];
      for (const m of d.turn.messages || []) {
        const q = (deps.getState().sessionMsgs[skey] || []).find(
          (x) => (x.queued || x.steered) && x.role === 'user' && x.content === m.content
        );
        if (q) deps.updMsgs(skey, (a) => a.map((x) => (x.id === q.id ? { ...x, queued: false } : x)));
        else adds.push({ id: deps.nextId(), role: 'user', content: m.content || '', ts: m.ts || Date.now() });
      }
      const nid = deps.nextId();
      ctx.stream.asstId = nid;
      const turnReg = deps.getState().streams[skey];
      if (turnReg && turnReg.controller === ctx.ac) {
        deps.setStreams({ ...deps.getState().streams, [skey]: { ...turnReg, asstId: nid } });
      }
      deps.updMsgs(skey, (a) => [
        ...a,
        ...adds,
        { id: nid, role: 'assistant', content: '', thinking: '', tools: [], parts: [], streaming: true, workStartedAt: Date.now(), ts: Date.now() },
      ]);
      return;
    }
    if (handleDelta(d, patch)) return;
    if (d.steer) {
      const add: StreamMsg[] = [];
      for (const m of d.steer.messages || []) {
        const st = deps.contentText(m.content);
        const matchIdx = localSteers.findIndex((t) => !!t && (st === t || st.startsWith(t)));
        const matchedLocal = matchIdx >= 0;
        if (matchedLocal) localSteers.splice(matchIdx, 1);
        if (m.interrupted) {
          add.push({ id: deps.nextId(), role: 'user', content: st, interrupted: true, ts: m.ts || Date.now() });
        } else {
          const part = { type: 'steer', text: st, ts: m.ts || Date.now() };
          deps.updMsgs(skey, (arr) => {
            for (let i = arr.length - 1; i >= 0; i--) {
              if (arr[i].role === 'assistant') {
                const prevParts = arr[i].parts || [];
                const tail = prevParts[prevParts.length - 1];
                if (tail && tail.type === 'steer' && tail.text === st) return arr;
                const next = [...arr];
                next[i] = { ...next[i], parts: [...prevParts, part] };
                return next;
              }
            }
            return [...arr, { id: deps.nextId(), role: 'user', content: st, steered: true, ts: m.ts || Date.now() }];
          });
          if (!matchedLocal) {
            const curG = deps.getState().guided;
            const cur = curG[skey] || [];
            if (!cur.some((g) => g.text === st)) deps.setGuided({ ...curG, [skey]: [...cur, { text: st }] });
          }
        }
      }
      if (add.length) deps.updMsgs(skey, (a) => [...a, ...add]);
      return;
    }
    if (handleToolCall(d, patch)) return;
    if (handleToolResult(d, patch)) return;
    if (handleApprovalAndAsk(d, patch)) return;
    if (d.task_baseline) {
      deps.attachCpToLastUser(skey, d.task_baseline.id);
      deps.refreshDock();
      deps.refreshGitPane(true);
      return;
    }
    if (d.checkpoint) {
      deps.pushMsg(skey, { id: deps.nextId(), role: 'cp', cp: d.checkpoint });
      deps.refreshDock();
      deps.refreshGitPane(true);
      const { rpTab } = deps.getState();
      if (rpTab === 'artifacts') deps.loadArtifacts();
      if (rpTab === 'trace') deps.bumpTraceReload();
      deps.attachCpToLastUser(skey, d.checkpoint.id);
      return;
    }
    if (d.notice) {
      deps.pushMsg(skey, { id: deps.nextId(), role: 'system', content: '[通知] ' + d.notice });
      return;
    }
    if (d.notice_clear) {
      deps.updMsgs(skey, (a) => {
        const want = '[通知] ' + d.notice_clear;
        for (let i = a.length - 1; i >= 0; i--) {
          if (a[i].role === 'system' && a[i].content === want) {
            const next = [...a];
            next.splice(i, 1);
            return next;
          }
        }
        return a;
      });
      return;
    }
    if (handleUsage(d, skey, ctx.ac, patch)) return;
    if (handleCompact(d, skey)) return;
    handleDone(d, skey, ctx.ac, patch);
  }

  async function deliver(
    key: string,
    text: string,
    atts: StreamAttachment[],
    opts: StreamDeliverOpts = {}
  ): Promise<boolean> {
    const resume = opts.resume || null;
    const convs = resume ? [] : opts.convs || [];
    const refs = resume ? [] : opts.refs || [];
    const files = resume ? [] : opts.files || [];
    const abilities = resume ? [] : opts.abilities || [];
    let effectiveMsg = '';
    if (!resume) {
      const refText = refs.join(' ');
      const fullMsg = [text || '', refText].filter((s) => s && s.trim()).join('\n') + deps.convBlocks(convs);
      effectiveMsg = fullMsg.trim();
      if (!effectiveMsg && atts.length === 0) return true;
      deps.setPlusMenuOpen(false);
      deps.setAbilityMenuOpen(false);
      deps.setModelMenuOpen(false);
      if (!deps.getState().currentSessionId && effectiveMsg) deps.setCurrentTitle(effectiveMsg.slice(0, 10));
    }

    const s0 = deps.getState();
    const history: { role: string; content: string; ts?: number }[] = [];
    if (!resume) {
      for (const m of s0.sessionMsgs[key] || []) {
        if ((m.role === 'user' && m.content && !m.queued) || (m.role === 'assistant' && m.content && !m.streaming)) {
          history.push({ role: m.role, content: m.content });
        }
      }
      history.push({ role: 'user', content: effectiveMsg, ts: Date.now() });
    }

    const asstId = resume ? resume.asstId : deps.nextId();
    let userBubbleId = opts.bubbleId || '';
    if (!resume) {
      const hasBubble = opts.bubbleId && (s0.sessionMsgs[key] || []).some((m) => m.id === opts.bubbleId);
      if (opts.silentSteer) {
        // 不预先插空 assistant 气泡（避免 50ms 闪烁及失败时残留在消息列表）；
        // 仅在服务端命中 M2 接管开始流式输出时由 adoptTurn 惰性物化。
        deps.updMsgs(key, (a) => a.filter((m) => m.id !== opts.bubbleId));
      } else if (opts.interrupt) {
        if (!hasBubble) userBubbleId = deps.nextId();
        deps.updMsgs(key, (a) =>
          hasBubble
            ? a.map((m) => (m.id === opts.bubbleId ? { ...m, queued: true, steered: false, interrupted: false } : m))
            : [...a, { id: userBubbleId, role: 'user', content: text, attachments: atts, convs, files, abilities, queued: true, ts: Date.now() }]
        );
      } else if (opts.modelOnly) {
        deps.updMsgs(key, (a) => [
          ...a,
          { id: asstId, role: 'assistant', content: '', thinking: '', tools: [], parts: [], streaming: true, workStartedAt: Date.now(), ts: Date.now() },
        ]);
      } else {
        if (!hasBubble) userBubbleId = deps.nextId();
        deps.updMsgs(key, (a) => [
          ...a.map((m) =>
            opts.bubbleId && m.id === opts.bubbleId
              ? { ...m, queued: false, steered: !!opts.steer, interrupted: !!opts.interrupt }
              : m
          ),
          ...(hasBubble ? [] : [{ id: userBubbleId, role: 'user', content: text, attachments: atts, convs, files, abilities, ts: Date.now() }]),
          { id: asstId, role: 'assistant', content: '', thinking: '', tools: [], parts: [], streaming: true, workStartedAt: Date.now(), ts: Date.now() },
        ]);
      }
      if (!opts.silentSteer && key === deps.curKey()) {
        deps.pinToBottom?.();
      }
    }

    const ac = new AbortController();
    const ownsTurn = !resume && opts.steer !== true && opts.interrupt !== true;
    let adoptedTurn = ownsTurn;
    if (ownsTurn) {
      deps.setStreams({ ...deps.getState().streams, [key]: { asstId, controller: ac } });
      deps.setChatSeq((prev) => ({ ...prev, [key]: 0 }));
    } else if (resume) {
      deps.setStreams({ ...deps.getState().streams, [key]: { asstId: resume.asstId, controller: ac, attach: true } });
    }
    deps.syncCur();

    const stream = { asstId, controller: ac };
    let skey = key;
    const patch = (fn: (m: StreamMsg) => StreamMsg) => deps.patchAsst(skey, stream.asstId, fn);
    let ok = false;

    const adoptTurn = () => {
      if (adoptedTurn) return;
      adoptedTurn = true;
      const st = deps.getState();
      if ((st.guided[skey] || []).length) {
        const nextGuided = { ...st.guided };
        delete nextGuided[skey];
        deps.setGuided(nextGuided);
      }
      deps.updMsgs(skey, (a) => {
        const hasAsst = a.some((m) => m.id === stream.asstId);
        const hasUser = userBubbleId && a.some((m) => m.id === userBubbleId);
        const base = hasUser
          ? a.map((m) => (m.id === userBubbleId ? { ...m, queued: false, steered: false, interrupted: false } : m))
          : [
              ...a,
              {
                id: userBubbleId || deps.nextId(),
                role: 'user',
                content: text,
                attachments: atts,
                convs,
                files,
                abilities,
                ts: Date.now(),
              },
            ];
        return hasAsst
          ? base
          : [
              ...base,
              {
                id: stream.asstId,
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
      });
      deps.setStreams({ ...deps.getState().streams, [skey]: { asstId: stream.asstId, controller: ac } });
      deps.setChatSeq((prev) => ({ ...prev, [skey]: 0 }));
      deps.syncCur();
      if (skey === deps.curKey()) deps.pinToBottom?.();
    };

    try {
      const sReq = deps.getState();
      const res = resume
        ? await fetch(`/api/chat/attach?session=${encodeURIComponent(resume.session || key)}&after=${resume.after || 0}`, {
            signal: ac.signal,
          })
        : await fetch('/api/chat', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              messages: opts.modelOnly ? undefined : history,
              message: effectiveMsg,
              attachments: atts.length > 0 ? atts.map((a) => ({ name: a.name, mime: a.mime, data: a.data })) : undefined,
              config_id: sReq.composerConfigId || sReq.activeConfigId,
              model: sReq.composerModel || sReq.model,
              base_url: sReq.configs.find((c) => c.id === sReq.composerConfigId)?.base_url || sReq.baseUrl,
              thinking: sReq.composerThinkVal,
              approval_mode: sReq.approvalBySession[key] || sReq.approvalMode,
              session_id: skey === '@new' ? '' : skey,
              steer: opts.steer === true,
              interrupt: opts.interrupt === true,
              promote: opts.promote === true,
              model_only: opts.modelOnly === true,
              workspace: skey === '@new' ? sReq.workspace || '' : '',
              worktree: !!sReq.worktreeOptIn[key] && !sReq.worktreeBySession[key],
            }),
            signal: ac.signal,
          });

      if (!res.ok || !res.body) {
        let detail = '';
        try {
          detail = ((await res.json()) as { error?: string }).error || '';
        } catch {}
        const err = new Error(detail || `HTTP ${res.status}`) as Error & {
          busy?: boolean;
          attachGone?: boolean;
          serverDetail?: boolean;
        };
        err.busy = res.status === 409;
        if (detail) err.serverDetail = true;
        if (resume) err.attachGone = true;
        throw err;
      }

      ok = true;
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buf = '';
      let attachStale = false;
      let evBatchT0 = performance.now();
      let evBatchN = 0;

      attachOuter: for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        evBatchT0 = performance.now();
        evBatchN = 0;
        buf += decoder.decode(value, { stream: true });
        let idx: number;
        while ((idx = buf.indexOf('\n\n')) !== -1) {
          const raw = buf.slice(0, idx);
          buf = buf.slice(idx + 2);
          for (const line of raw.split('\n')) {
            if (!line.startsWith('data: ')) continue;
            try {
              const d = JSON.parse(line.slice(6));
              evBatchN++;
              if (resume && d.resync_required) {
                resume.resyncRequired = true;
                if (typeof d.latest_seq === 'number') resume.latestSeq = d.latest_seq;
                break attachOuter;
              }
              if (resume && d.seq && d.seq <= (resume.after || 0)) {
                attachStale = true;
                break attachOuter;
              }
              if (d.seq && (deps.getState().chatSeq[skey] || 0) >= d.seq) continue;
              dispatchSseEvent(d, {
                resume,
                effectiveMsg,
                atts,
                ac,
                stream,
                getSkey: () => skey,
                setSkey: (v) => (skey = v),
                adoptTurn,
              });
              if (d.seq) deps.setChatSeq((prev) => ({ ...prev, [skey]: d.seq }));
            } catch {}
          }
          const batchMs = performance.now() - evBatchT0;
          if (batchMs > 300 && evBatchN > 0) deps.warnSlowStream(batchMs, evBatchN);
          evBatchT0 = performance.now();
          evBatchN = 0;
        }
      }
      if (attachStale && resume) resume.stale = true;
    } catch (e: unknown) {
      const errObj = e as { name?: string; busy?: boolean; message?: string };
      if (resume) {
        ok = false;
      } else if (errObj?.name !== 'AbortError') {
        deps.pushMsg(skey, {
          id: deps.nextId(),
          role: 'error',
          content:
            errObj?.busy || (errObj as { serverDetail?: boolean })?.serverDetail
              ? errObj.message || String(e)
              : `[连接错误] ${e}`,
        });
      }
      if (!resume) {
        deps.updMsgs(skey, (a) =>
          a.map((m) =>
            m.approval && m.approval.decided === null ? { ...m, approval: { ...m.approval, decided: false } } : m
          )
        );
        patch(deps.endTurn);
      }
    } finally {
      if (resume) {
        const curStreams = deps.getState().streams;
        const reg = curStreams[skey];
        if (reg && reg.controller === ac && reg.attach) {
          const nextStreams = { ...curStreams };
          delete nextStreams[skey];
          deps.setStreams(nextStreams);
          deps.syncCur();
        }
      } else if (adoptedTurn) {
        const sFin = deps.getState();
        const reg = sFin.streams[skey];
        if (!reg || reg.controller === ac) {
          const nextStreams = { ...sFin.streams };
          delete nextStreams[skey];
          deps.setStreams(nextStreams);
          localSteers = [];
          const nextGuided = { ...sFin.guided };
          delete nextGuided[skey];
          deps.setGuided(nextGuided);
          deps.syncCur();
        }
        if (deps.getState().sessionMsgs[skey]) {
          // 兜底：若流正常 EOF 但未收到 done/error/cancelled 事件，仍要收尾停表并收起过程块
          deps.patchAsst(skey, stream.asstId, (m) => (m.streaming ? deps.endTurn(m) : m));
          deps.updMsgs(skey, (a) =>
            a.filter(
              (m) => m.id !== stream.asstId || m.content || m.thinking || (m.tools && m.tools.length) || m.approval
            )
          );
        }
        deps.loadSessions();
        drainOutbox(skey);
      }
    }
    return ok;
  }

  async function send() {
    const s = deps.getState();
    if (s.editTarget) return deps.saveComposerEdit();
    const msg = s.input.trim();
    const atts = [...s.pendingAttachments];
    const convs = deps.usedConvs(s.pendingConvs, msg);
    const refs = pendingRefText();
    const files = [...s.pendingFiles];
    const abilities = [...s.pendingAbilities];
    if (!msg && atts.length === 0 && convs.length === 0 && refs.length === 0) return;
    const key = deps.curKey();
    deps.setInput('');
    deps.setRefTokens([]);
    await deps.tick();
    deps.resetComposerHeight();
    deps.setPendingAttachments([]);
    deps.setPendingConvs([]);
    deps.setPendingFiles([]);
    deps.setPendingAbilities([]);
    deps.persistComposer(key);
    deps.pinToBottom?.();
    if (deps.getState().streams[key]) {
      queueOut(key, msg, atts, convs, refs, files, abilities);
      return;
    }
    await deliver(key, msg, atts, { convs, refs, files, abilities });
  }

  async function sendNow(itemId: string, mode = 'interrupt') {
    const key = deps.curKey();
    const s0 = deps.getState();
    const queuedMsg = (s0.sessionMsgs[key] || []).find((m) => m.id === itemId && m.queued);
    const item =
      (s0.outbox[key] || []).find((x) => x.id === itemId) ||
      (queuedMsg
        ? {
            id: queuedMsg.id,
            text: queuedMsg.content || '',
            atts: queuedMsg.attachments || [],
            convs: queuedMsg.convs || [],
            files: queuedMsg.files || [],
            abilities: queuedMsg.abilities || [],
            refs: [
              ...(queuedMsg.abilities || []).map((a) => a.ref),
              ...(queuedMsg.files || []).map((f) => `@${f.path}`),
            ],
          }
        : null);
    if (!item) return;

    const serverQueued = !!queuedMsg && !(s0.outbox[key] || []).some((x) => x.id === itemId);
    const label = mode === 'steer' ? '引导' : '立即发送';
    const nAtt = (item.atts || []).length;
    const refTail = (item.refs || []).join(' ');
    const sentText = [item.text || '', refTail].filter((s) => s && s.trim()).join('\n');
    const guidedText = nAtt ? `${item.text || '附件消息'}（附件 ${nAtt}）` : item.text;
    // 后端对纯附件引导会补兜底文本「请查看附带的媒体文件」；带附件+文本时 content 也会带附加说明。
    // localSteers 按后端实际回显前缀登记，避免 d.steer 回来后因与 guidedText 不相等再塞一条重复 chip。
    const steerMatch = nAtt && !sentText ? '请查看附带的媒体文件' : sentText;

    deps.setOutbox({ ...s0.outbox, [key]: (s0.outbox[key] || []).filter((x) => x.id !== itemId) });

    type CancelStatus = { running?: boolean; pending_queued?: string[]; pending_steers?: string[] };
    let status: CancelStatus | null = null;
    if (key !== '@new' && (serverQueued || !deps.getState().streams[key])) {
      try {
        status = await apiGet<CancelStatus>(`/api/cancel?session=${encodeURIComponent(key)}`);
      } catch {}
    }
    if (serverQueued && status) {
      const queued = status.pending_queued || [];
      const steers = status.pending_steers || [];
      if (mode === 'steer' && steers.includes(sentText)) {
        localSteers.push(steerMatch);
        const g = deps.getState().guided;
        deps.setGuided({ ...g, [key]: [...(g[key] || []), { text: guidedText }] });
        deps.updMsgs(key, (a) => a.filter((m) => m.id !== itemId));
        return;
      }
      const delivered = (deps.getState().sessionMsgs[key] || []).some(
        (m) => m.role === 'user' && !m.queued && deps.contentText(m.content) === sentText
      );
      if (![...queued, ...steers].includes(sentText) && delivered) {
        deps.updMsgs(key, (a) => a.filter((m) => m.id !== itemId));
        deps.pushMsg(key, { id: deps.nextId(), role: 'system', content: '[通知] 这条消息已经在对话里了，已从排队中移除' });
        return;
      }
    }

    let running = !!deps.getState().streams[key];
    if (!running && status) running = !!status.running;
    if (!running) {
      await deliver(key, item.text, item.atts, {
        bubbleId: item.id,
        convs: item.convs,
        refs: item.refs,
        files: item.files,
        abilities: item.abilities,
      });
      return;
    }
    if (item.convs && item.convs.length) {
      deps.pushMsg(key, {
        id: deps.nextId(),
        role: 'error',
        content: `「${label}」暂不支持带引用对话的消息：这一轮结束后会自动发出去。`,
      });
      return;
    }

    if (mode === 'steer') {
      localSteers.push(steerMatch);
      const g = deps.getState().guided;
      deps.setGuided({ ...g, [key]: [...(g[key] || []), { text: guidedText }] });
    }
    const ok = await deliver(key, item.text, item.atts || [], {
      bubbleId: item.id,
      convs: item.convs,
      refs: item.refs,
      files: item.files,
      abilities: item.abilities,
      steer: mode === 'steer',
      silentSteer: mode === 'steer',
      interrupt: mode === 'interrupt',
      promote: serverQueued,
    });
    if (!ok) {
      localSteers = localSteers.filter((t) => t !== steerMatch);
      if (mode === 'steer') {
        const g = deps.getState().guided;
        deps.setGuided({ ...g, [key]: (g[key] || []).filter((x) => x.text !== guidedText) });
        deps.updMsgs(key, (a) => [
          ...a,
          {
            id: item.id,
            role: 'user',
            content: item.text,
            attachments: item.atts,
            convs: item.convs,
            files: item.files,
            abilities: item.abilities,
            queued: true,
          },
        ]);
      }
      const curOut = deps.getState().outbox;
      deps.setOutbox({ ...curOut, [key]: [item, ...(curOut[key] || [])] });
      if (mode === 'interrupt') {
        deps.updMsgs(key, (a) =>
          a.map((m) => (m.id === item.id ? { ...m, queued: true, steered: false, interrupted: false } : m))
        );
      }
    }
  }

  async function cancelQueued(itemId: string) {
    const key = deps.curKey();
    const s = deps.getState();
    const queuedMsg = (s.sessionMsgs[key] || []).find((m) => m.id === itemId && m.queued);
    const outItem = (s.outbox[key] || []).find((x) => x.id === itemId);
    if (!queuedMsg && !outItem) return;
    const serverQueued = !!queuedMsg && !outItem;
    deps.setOutbox({ ...s.outbox, [key]: (s.outbox[key] || []).filter((x) => x.id !== itemId) });
    deps.updMsgs(key, (a) => a.filter((m) => m.id !== itemId));
    if (serverQueued && key !== '@new') {
      const files = queuedMsg.files || [];
      const abilities = queuedMsg.abilities || [];
      const refs = [...abilities.map((a) => a.ref), ...files.map((f) => `@${f.path}`)];
      const sentText = [queuedMsg.content || '', refs.join(' ')].filter((x) => x && x.trim()).join('\n');
      try {
        await apiPost('/api/chat/queue/cancel', { session_id: key, text: sentText }).catch(() => null);
      } catch {}
    }
  }

  function stop() {
    const s = deps.getState();
    const { currentSessionId, controller } = s;
    const key = deps.curKey();
    const q = currentSessionId ? `?session=${encodeURIComponent(currentSessionId)}` : '';
    apiPost('/cancel' + q).catch(() => {});
    if (controller) controller.abort();
    // 立即在前端收尾当前会话的流式/运行中工具状态（含刷新重连的 attach 流），避免一直转到下次手动刷新
    if (s.sessionMsgs[key]) {
      deps.updMsgs(key, (a) =>
        a.map((m) => (m.role === 'assistant' && m.streaming ? deps.endTurn(m) : m))
      );
    }
    if (s.streams[key]) {
      const nextStreams = { ...deps.getState().streams };
      delete nextStreams[key];
      deps.setStreams(nextStreams);
    }
    if (s.guided[key]) {
      const nextGuided = { ...deps.getState().guided };
      delete nextGuided[key];
      deps.setGuided(nextGuided);
    }
    localSteers = [];
    deps.syncCur();
  }

  async function ensureIdle(key: string) {
    if (!deps.getState().streams[key]) return;
    if (key === deps.curKey()) stop();
    else {
      const q = key === '@new' ? '' : `?session=${encodeURIComponent(key)}`;
      apiPost('/cancel' + q).catch(() => {});
    }
    for (let i = 0; i < 100; i++) {
      await new Promise((r) => setTimeout(r, 100));
      if (!deps.getState().streams[key]) return;
    }
  }

  function drainOutbox(key: string) {
    const s = deps.getState();
    const q = s.outbox[key] || [];
    if (!q.length || s.streams[key]) return;
    const [item, ...rest] = q;
    deps.setOutbox({ ...s.outbox, [key]: rest });
    void deliver(key, item.text, item.atts, {
      bubbleId: item.id,
      convs: item.convs,
      refs: item.refs,
      files: item.files,
      abilities: item.abilities,
    });
  }

  function reconcileServerQueued(skey: string) {
    if (reconcileTimers[skey]) return;
    let misses = 0;
    reconcileTimers[skey] = setInterval(async () => {
      try {
        if (deps.getState().streams[skey]) return;
        const c = await apiGet<{
          running?: boolean;
          pending_steers?: string[];
        }>(`/api/cancel?session=${encodeURIComponent(skey)}`);
        if (c.running) {
          const cur = deps.getState();
          if (!cur.streams[skey] && !cur.guided[skey] && Array.isArray(c.pending_steers) && c.pending_steers.length) {
            deps.setGuided({ ...cur.guided, [skey]: c.pending_steers.map((t) => ({ text: t })) });
          }
          return;
        }
        clearInterval(reconcileTimers[skey]);
        delete reconcileTimers[skey];
        const nextGuided = { ...deps.getState().guided };
        delete nextGuided[skey];
        deps.setGuided(nextGuided);
        deps.clearLiveStash();
        const sAfter = deps.getState();
        if (sAfter.currentSessionId !== skey) {
          const next = { ...sAfter.sessionMsgs };
          delete next[skey];
          deps.setSessionMsgs(next);
          return;
        }
        if (sAfter.streams[skey]) return;
        const requestedAt = Date.now();
        const r = await apiGet<{
          messages?: unknown[];
        }>(`/api/session?id=${encodeURIComponent(skey)}`);
        if ((r.messages || []).length > 0) {
          const stNow = deps.getState();
          const rebuilt = deps.withRunningCompacts(skey, deps.rebuildFromSession(r.messages || []));
          const rec = threadLedger.reconcileSnapshot(
            skey,
            stNow.sessionMsgs[skey] || [],
            rebuilt,
            requestedAt,
            { streaming: !!stNow.streams[skey] }
          );
          if (rec.applied) {
            await deps.swapMsgsKeepScroll(skey, rec.messages);
            deps.syncCur();
          }
          deps.loadSessions();
        }
        const q = deps.getState().outbox[skey] || [];
        if (q.length) {
          deps.restoreQueuedOutbox(skey, q);
          drainOutbox(skey);
        }
      } catch {
        misses += 1;
        if (misses >= 30) {
          clearInterval(reconcileTimers[skey]);
          delete reconcileTimers[skey];
        }
      }
    }, 2000);
  }

  async function attachLiveSession(id: string) {
    for (let i = 0; i < 120; i++) {
      const s = deps.getState();
      const arr = s.sessionMsgs[id];
      if (!arr) return;
      let target: StreamMsg | null = null;
      for (let j = arr.length - 1; j >= 0; j--) {
        if (arr[j].role === 'assistant') {
          target = arr[j];
          break;
        }
      }
      if (!target) break;
      const resume: StreamResumeOpts = {
        session: id,
        asstId: target.id,
        after: s.chatSeq[id] || 0,
      };
      const ok = await deliver(id, '', [], { resume });
      if (resume.resyncRequired) {
        try {
          const requestedAt = Date.now();
          const r = await apiGet<{ messages?: unknown[] }>(`/api/session?id=${encodeURIComponent(id)}`);
          if (Array.isArray(r.messages)) {
            const stNow = deps.getState();
            const rebuilt = deps.withRunningCompacts(id, deps.rebuildFromSession(r.messages));
            const rec = threadLedger.reconcileSnapshot(
              id,
              stNow.sessionMsgs[id] || [],
              rebuilt,
              requestedAt,
              { streaming: false }
            );
            if (rec.applied) {
              await deps.swapMsgsKeepScroll(id, rec.messages);
              if (deps.getState().currentSessionId === id) deps.syncCur();
            }
          }
        } catch {}
        deps.setChatSeq((prev) => ({ ...prev, [id]: resume.latestSeq || 0 }));
      }
      if (resume.stale) break;
      let running = false;
      try {
        running = !!(await apiGet<{ running?: boolean }>(`/api/cancel?session=${encodeURIComponent(id)}`)).running;
      } catch {}
      if (!running) break;
      if (!ok) await new Promise((r) => setTimeout(r, 700));
    }
    deps.setChatSeq((prev) => ({ ...prev, [id]: 0 }));
    try {
      const requestedAt = Date.now();
      const r = await apiGet<{
        messages?: unknown[];
      }>(`/api/session?id=${encodeURIComponent(id)}`);
      if (Array.isArray(r.messages) && r.messages.length) {
        const stNow = deps.getState();
        const rebuilt = deps.withRunningCompacts(id, deps.rebuildFromSession(r.messages));
        const rec = threadLedger.reconcileSnapshot(
          id,
          stNow.sessionMsgs[id] || [],
          rebuilt,
          requestedAt,
          { streaming: !!stNow.streams[id] }
        );
        if (rec.applied) {
          await deps.swapMsgsKeepScroll(id, rec.messages);
          if (deps.getState().currentSessionId === id) deps.syncCur();
        }
        deps.loadSessions();
      }
      if (deps.getState().currentSessionId === id) {
        deps.clearLiveStash();
        try {
          sessionStorage.removeItem(deps.LIVE_SID_KEY);
        } catch {}
      }
      const c = await apiGet<{
        running?: boolean;
      }>(`/api/cancel?session=${encodeURIComponent(id)}`);
      if (!c.running) drainOutbox(id);
    } catch {}
  }

  async function wakeFromBgTask(sessionId: string, message: string) {
    const sid = String(sessionId || '').trim();
    const msg = String(message || '').trim();
    if (!sid || !msg) return;
    if (deps.getState().streams[sid]) return;
    await deliver(sid, msg, [], { modelOnly: true });
  }

  return {
    send,
    wakeFromBgTask,
    pendingRefText,
    queueOut,
    markQueued,
    deliver,
    sendNow,
    cancelQueued,
    stop,
    ensureIdle,
    drainOutbox,
    reconcileServerQueued,
    attachLiveSession,
  };
}
