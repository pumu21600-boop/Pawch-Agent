import { tick } from 'svelte';
import { ApiError, apiFetchOk, apiGet, apiPost } from '../api';
import { threadLedger } from '../session/threadStateLedger.js';
import {
  fileUserIndexOf,
  deleteTargetsFromView,
  settleApprovalOnParts,
  attachAskToToolPart,
  tokensIn,
  usedConvs,
  bindConvTokens,
} from '../chat.js';

export interface MsgAttachment {
  name?: string;
  mime?: string;
  size?: number;
  data?: string;
  path?: string;
}

export interface MsgPart {
  type?: string;
  id?: string;
  text?: string;
  state?: string;
  [k: string]: unknown;
}

export interface ChatMsgItem {
  id: string;
  role: string;
  content?: unknown;
  kind?: string;
  state?: string;
  ts?: number;
  queued?: boolean;
  streaming?: boolean;
  parts?: MsgPart[];
  files?: { path: string; [k: string]: unknown }[];
  abilities?: { ref?: string; [k: string]: unknown }[];
  convs?: unknown[];
  attachments?: MsgAttachment[];
  approval?: { id: string; decided?: boolean | null; [k: string]: unknown };
  question?: { id: string; answered?: unknown; [k: string]: unknown };
  [k: string]: unknown;
}

export interface EditTargetState {
  id: string;
  backup: {
    input: string;
    atts: MsgAttachment[];
    convs: unknown[];
    refs: string[];
    files: { path: string; [k: string]: unknown }[];
    abilities: { ref?: string; [k: string]: unknown }[];
  };
}

export interface AskQuestionItem {
  id: string;
  multiSelect?: boolean;
  questions?: AskQuestionItem[];
  [k: string]: unknown;
}

export interface AskUiEntry {
  idx: number;
  items: { picked: string[]; other: string }[];
}

export interface MessageActionsDeps {
  getState: () => {
    currentSessionId: string | null;
    sessionMsgs: Record<string, ChatMsgItem[]>;
    input: string;
    refTokens: string[];
    pendingAttachments: MsgAttachment[];
    pendingConvs: unknown[];
    pendingFiles: { path: string; [k: string]: unknown }[];
    pendingAbilities: { ref?: string; [k: string]: unknown }[];
    editTarget: EditTargetState | null;
    composerInputEl: HTMLTextAreaElement | null;
    composerComposing: boolean;
    chatPinned: boolean;
    scrollFreeze: { truncated?: boolean; [k: string]: unknown } | null;
    chatBody: HTMLElement | null;
    msgSelectMode: boolean;
    msgSelected: string[];
    dockCp: { id: string; files?: number; [k: string]: unknown } | null;
    askUi: Record<string, AskUiEntry>;
  };
  setState: (patch: Partial<{
    input: string;
    refTokens: string[];
    pendingAttachments: MsgAttachment[];
    pendingConvs: unknown[];
    pendingFiles: { path: string; [k: string]: unknown }[];
    pendingAbilities: { ref?: string; [k: string]: unknown }[];
    editTarget: EditTargetState | null;
    chatPinned: boolean;
    scrollFreeze: { truncated?: boolean; [k: string]: unknown } | null;
    scrollSpacerPx: number;
    msgSelectMode: boolean;
    msgSelected: string[];
    askUi: Record<string, AskUiEntry>;
  }>) => void;
  setSelfCompacted: (key: string, at: number) => void;
  setSelfTruncated: (key: string, at: number) => void;
  curKey: () => string;
  setMsgs: (key: string, arr: ChatMsgItem[]) => void;
  updMsgs: (key: string, fn: (arr: ChatMsgItem[]) => ChatMsgItem[]) => void;
  pushMsg: (key: string, msg: ChatMsgItem) => void;
  nextId: () => string;
  syncCur: () => void;
  swapMsgsKeepScroll: (key: string, next: ChatMsgItem[]) => Promise<void>;
  rebuildFromSession: (msgs: unknown[]) => ChatMsgItem[];
  loadSessions: () => Promise<unknown>;
  confirmAsk: (msg: string, alertOnly?: boolean) => Promise<boolean>;
  resetComposerHeight: () => void;
  persistComposer: (key: string) => void;
  hydrateFileSizes?: (paths: string[]) => Promise<void> | void;
  pendingRefText: () => string;
  beginScrollFreeze: (key: string) => void;
  ensureIdle: (key: string) => Promise<unknown>;
  deliver: (
    key: string,
    text: string,
    atts: MsgAttachment[],
    extra: Record<string, unknown>
  ) => Promise<unknown>;
  contentText: (c: unknown) => string;
  refreshDock: () => void;
  refreshGitPane: (force?: boolean) => void;
}

export function createMessageActionsController(deps: MessageActionsDeps) {
  const askSending = new Set<string>();

  async function truncateRequest(key: string, userIndex: number, mode: string, cp = '', expect = '') {
    for (let i = 0; i < 25; i++) {
      try {
        return await apiPost('/api/sessions/truncate', {
          id: key,
          user_index: userIndex,
          mode,
          restore_checkpoint: cp || undefined,
          expect: expect || undefined,
        });
      } catch (e: unknown) {
        if (e instanceof ApiError && e.status === 409) {
          await new Promise((res) => setTimeout(res, 400));
          continue;
        }
        throw e;
      }
    }
    throw new Error('会话还在收尾，稍后再试');
  }

  function fileUserIndex(key: string, m: ChatMsgItem) {
    return fileUserIndexOf(deps.getState().sessionMsgs[key] || [], m.id);
  }

  async function reloadSessionView(key: string) {
    const requestedAt = Date.now();
    const r = await apiGet<{ messages?: unknown[] }>(`/api/session?id=${encodeURIComponent(key)}`);
    const rebuilt = withRunningCompacts(key, deps.rebuildFromSession(r.messages || []));
    const rec = threadLedger.reconcileSnapshot(
      key,
      deps.getState().sessionMsgs[key] || [],
      rebuilt,
      requestedAt,
      { force: true }
    );
    await deps.swapMsgsKeepScroll(key, rec.messages);
    deps.syncCur();
    deps.loadSessions();
  }

  async function retryCompact(m: ChatMsgItem) {
    const sid = deps.getState().currentSessionId;
    if (!sid) return;
    try {
      await apiPost('/api/compact/retry', { session_id: sid });
      deps.updMsgs(sid, (a) =>
        a.map((x) =>
          x.kind === 'compact_marker' && x.id === m.id && x.content === m.content
            ? { ...x, state: 'retried', content: '已恢复自动压缩：下轮结束后会再尝试' }
            : x
        )
      );
    } catch {}
  }

  function startCompactMarker(key: string, jobId: string, text: string) {
    const label = text || '————正在压缩上下文————';
    deps.updMsgs(key, (a) => {
      let idx = -1;
      for (let i = a.length - 1; i >= 0; i--) {
        if (a[i]?.role === 'assistant' && a[i]?.streaming) {
          idx = i;
          break;
        }
      }
      if (idx >= 0) {
        const m = a[idx];
        const parts = Array.isArray(m.parts) ? m.parts : [];
        if (parts.some((p) => p.type === 'compact' && p.id === jobId)) return a;
        const next = [...a];
        next[idx] = {
          ...m,
          parts: [...parts, { type: 'compact', id: jobId, text: label, state: 'running' }],
        };
        return next;
      }
      const cmId = 'cm-' + jobId;
      if (a.some((x) => x.id === cmId)) return a;
      return [
        ...a,
        { id: cmId, role: 'system', kind: 'compact_marker', content: label, state: 'running', ts: Date.now() },
      ];
    });
  }

  function settleCompactMarker(key: string, jobId: string, text: string, state: string) {
    const msgsNow = deps.getState().sessionMsgs[key] || [];
    const hasInProcess = msgsNow.some(
      (m) =>
        m?.role === 'assistant' &&
        Array.isArray(m.parts) &&
        m.parts.some((p) => p.type === 'compact' && (p.id === jobId || p.state === 'running'))
    );
    if (hasInProcess) {
      if (state === 'done') deps.setSelfCompacted(key, Date.now());
      deps.updMsgs(key, (a) =>
        a
          .filter((m) => m.kind !== 'compact_marker')
          .map((m) => {
            if (m?.role !== 'assistant' || !Array.isArray(m.parts)) return m;
            const hit = m.parts.some(
              (p) => p.type === 'compact' && (p.id === jobId || p.state === 'running')
            );
            if (!hit) return m;
            return {
              ...m,
              parts: m.parts.map((p) =>
                p.type === 'compact' && (p.id === jobId || p.state === 'running')
                  ? { ...p, text, state }
                  : p
              ),
            };
          })
      );
      return;
    }
    if (state === 'done') {
      deps.setSelfCompacted(key, Date.now());
      deps.updMsgs(key, (a) => {
        const next = a.filter((m) => m.kind !== 'compact_marker');
        next.push({ id: 'cm-' + jobId, role: 'system', kind: 'compact_marker', content: text, state, ts: Date.now() });
        return next;
      });
      return;
    }
    deps.updMsgs(key, (a) => {
      const wantId = 'cm-' + jobId;
      const byId = a.some((m) => m.id === wantId);
      let hit = false;
      const next = [...a];
      for (let i = next.length - 1; i >= 0; i--) {
        const m = next[i];
        const match = byId ? m.id === wantId : m.kind === 'compact_marker' && m.state === 'running';
        if (!match) continue;
        next[i] = { ...m, content: text, state };
        hit = true;
        break;
      }
      if (!hit) {
        const lastRow = next[next.length - 1];
        if (!(lastRow && lastRow.kind === 'compact_marker' && lastRow.state !== 'running')) {
          next.push({ id: wantId, role: 'system', kind: 'compact_marker', content: text, state, ts: Date.now() });
        }
      }
      return next;
    });
  }

  function withRunningCompacts(key: string, arr: ChatMsgItem[]) {
    const running = (deps.getState().sessionMsgs[key] || []).filter(
      (m) => m.kind === 'compact_marker' && m.state === 'running'
    );
    if (!running.length) return arr;
    const hasSettled = arr.some(
      (m) =>
        (m.kind === 'compact_marker' && m.state !== 'running') ||
        (m.role === 'assistant' &&
          Array.isArray(m.parts) &&
          m.parts.some((p) => p.type === 'compact' && p.state !== 'running'))
    );
    if (hasSettled) return arr;
    return [...arr, ...running];
  }

  function truncateViewBefore(key: string, targetId: string) {
    const arr = deps.getState().sessionMsgs[key] || [];
    const idx = arr.findIndex((m) => m.id === targetId);
    if (idx < 0) return false;
    deps.setMsgs(key, arr.slice(0, idx));
    return true;
  }

  async function attachmentsForComposer(list: MsgAttachment[]) {
    const out: MsgAttachment[] = [];
    for (const a of list || []) {
      let data = a.data || '';
      if (!data && a.path) {
        try {
          const r = await apiFetchOk('/api/workspace/raw?path=' + encodeURIComponent(a.path));
          const blob = await r.blob();
          data = await new Promise<string>((res) => {
            const fr = new FileReader();
            fr.onload = () => res(String(fr.result || ''));
            fr.onerror = () => res('');
            fr.readAsDataURL(blob);
          });
        } catch {}
      }
      if (!data) continue;
      const b64 = String(data).split(',')[1] || '';
      out.push({
        name: a.name || 'attachment',
        mime: a.mime || 'application/octet-stream',
        size: a.size || Math.round(b64.length * 0.75),
        data,
        path: a.path,
      });
    }
    return out;
  }

  async function beginEdit(m: ChatMsgItem) {
    const st = deps.getState();
    if (st.editTarget) return;
    const backup = {
      input: st.input,
      atts: [...st.pendingAttachments],
      convs: [...st.pendingConvs],
      refs: [...st.refTokens],
      files: [...st.pendingFiles],
      abilities: [...st.pendingAbilities],
    };
    const nextInput = typeof m.content === 'string' ? m.content : '';
    const nextFiles = Array.isArray(m.files) ? m.files.map((f) => ({ ...f })) : [];
    deps.setState({
      editTarget: { id: m.id, backup },
      input: nextInput,
      refTokens: tokensIn(nextInput),
      pendingAttachments: [],
      pendingFiles: nextFiles,
      pendingAbilities: Array.isArray(m.abilities) ? m.abilities.map((a) => ({ ...a })) : [],
      pendingConvs: Array.isArray(m.convs) ? bindConvTokens(m.convs, nextInput) : [],
    });
    const missingSizes = nextFiles.filter((f) => typeof f.size !== 'number').map((f) => f.path);
    if (missingSizes.length && deps.hydrateFileSizes) void deps.hydrateFileSizes(missingSizes);
    await tick();
    deps.resetComposerHeight();
    deps.persistComposer(deps.curKey());
    const el = deps.getState().composerInputEl;
    if (el) {
      el.focus();
      const pos = nextInput.length;
      el.setSelectionRange(pos, pos);
    }
    const atts = await attachmentsForComposer(m.attachments || []);
    const curEdit = deps.getState().editTarget;
    if (curEdit && curEdit.id === m.id) deps.setState({ pendingAttachments: atts });
  }

  async function restoreToComposer(m: ChatMsgItem) {
    const nextInput = typeof m.content === 'string' ? m.content : '';
    const nextFiles = Array.isArray(m.files) ? m.files.map((f) => ({ ...f })) : [];
    deps.setState({
      editTarget: null,
      input: nextInput,
      refTokens: tokensIn(nextInput),
      pendingAttachments: [],
      pendingFiles: nextFiles,
      pendingAbilities: Array.isArray(m.abilities) ? m.abilities.map((a) => ({ ...a })) : [],
      pendingConvs: Array.isArray(m.convs) ? bindConvTokens(m.convs, nextInput) : [],
    });
    const missingSizes = nextFiles.filter((f) => typeof f.size !== 'number').map((f) => f.path);
    if (missingSizes.length && deps.hydrateFileSizes) void deps.hydrateFileSizes(missingSizes);
    await tick();
    deps.resetComposerHeight();
    deps.persistComposer(deps.curKey());
    const el = deps.getState().composerInputEl;
    if (el) {
      el.focus();
      const pos = nextInput.length;
      el.setSelectionRange(pos, pos);
    }
    const atts = await attachmentsForComposer(m.attachments || []);
    if (atts.length) {
      deps.setState({ pendingAttachments: atts });
      deps.persistComposer(deps.curKey());
    }
  }

  function cancelComposerEdit() {
    const st = deps.getState();
    if (!st.editTarget) return;
    const b = st.editTarget.backup;
    deps.setState({
      input: b.input,
      refTokens: b.refs || [],
      pendingAttachments: b.atts,
      pendingConvs: b.convs,
      pendingFiles: b.files || [],
      pendingAbilities: b.abilities || [],
      editTarget: null,
    });
    deps.persistComposer(deps.curKey());
    tick().then(() => {
      deps.resetComposerHeight();
      const cur = deps.getState();
      if (cur.composerInputEl) {
        if (!cur.composerComposing) cur.composerInputEl.value = cur.input;
        cur.composerInputEl.focus();
      }
      deps.persistComposer(deps.curKey());
    });
  }

  async function saveComposerEdit() {
    const key = deps.curKey();
    const st = deps.getState();
    const target = (st.sessionMsgs[key] || []).find((x) => x.id === st.editTarget?.id);
    const text = st.input.trim();
    const atts = st.pendingAttachments.map((a) => ({ name: a.name, mime: a.mime, data: a.data }));
    const convs = usedConvs(st.pendingConvs, text);
    const refs = deps.pendingRefText();
    const files = [...st.pendingFiles];
    const abilities = [...st.pendingAbilities];
    if (!target) {
      deps.setState({ editTarget: null });
      return;
    }
    if (!text && !atts.length && !convs.length && !refs.length) return;
    const userIndex = fileUserIndex(key, target);
    if (userIndex < 0) {
      deps.setState({ editTarget: null });
      await reloadSessionView(key);
      await deps.confirmAsk('页面数据已刷新，请重新编辑消息', true);
      return;
    }
    // 编辑并重发会在截断后立即发送新一轮消息：解除旧的视口冻结并恢复钉底，
    // 避免用户先上翻点「编辑」导致 chatPinned 保持 false、新工具调用与正文全程停在顶部不动。
    deps.setState({
      editTarget: null,
      scrollFreeze: null,
      scrollSpacerPx: 0,
      chatPinned: true,
      input: '',
      refTokens: [],
      pendingAttachments: [],
      pendingConvs: [],
      pendingFiles: [],
      pendingAbilities: [],
    });
    await tick();
    deps.resetComposerHeight();
    deps.persistComposer(key);
    await deps.ensureIdle(key);
    threadLedger.markPendingReplacement(key, [target.id]);
    try {
      await truncateRequest(key, userIndex, 'rollback', '', deps.contentText(target.content).trim().slice(0, 80));
      if (truncateViewBefore(key, target.id)) {
        deps.setSelfTruncated(key, Date.now());
        deps.setState({ chatPinned: true });
        deps.loadSessions();
      }
      await deps.deliver(key, text, atts, { convs, refs, files, abilities });
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e);
      deps.setState({ scrollFreeze: null, scrollSpacerPx: 0 });
      if (msg.includes('消息序号和会话文件对不上')) await reloadSessionView(key);
      deps.pushMsg(key, { id: deps.nextId(), role: 'error', content: `[编辑重发失败] ${msg}` });
    } finally {
      threadLedger.clearPendingReplacement(key);
    }
  }

  function enterSelect() {
    deps.setState({ msgSelectMode: true, msgSelected: [], editTarget: null });
  }

  function exitSelect() {
    deps.setState({ msgSelectMode: false, msgSelected: [] });
  }

  function toggleSelect(id: string) {
    const cur = deps.getState().msgSelected;
    deps.setState({ msgSelected: cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id] });
  }

  function selectRow(m: ChatMsgItem) {
    if (!deps.getState().msgSelectMode) return;
    if (m.queued || (m.role === 'assistant' && m.streaming)) return;
    toggleSelect(m.id);
  }

  function selectedDeleteTargets() {
    const st = deps.getState();
    return deleteTargetsFromView(st.sessionMsgs[deps.curKey()] || [], st.msgSelected);
  }

  async function deleteSelected() {
    const key = deps.curKey();
    const st = deps.getState();
    const arr = st.sessionMsgs[key] || [];
    const targets = selectedDeleteTargets();
    if (!targets.length) return;
    const selCount = st.msgSelected.filter((id) =>
      arr.some((m) => m && m.id === id && (m.role === 'assistant' || (m.role === 'user' && !m.queued)))
    ).length;
    if (
      !(await deps.confirmAsk(
        `删除所选的 ${selCount} 条消息？\n只删勾选的这些，问答对里的另一半不连带；删除后不可恢复，工作区文件不受影响。`
      ))
    )
      return;
    await deps.ensureIdle(key);
    try {
      await apiPost('/api/sessions/truncate', { id: key, mode: 'delete_selected', targets });
      threadLedger.markTombstones(key, st.msgSelected);
      exitSelect();
      await reloadSessionView(key);
    } catch (e: unknown) {
      deps.pushMsg(key, {
        id: deps.nextId(),
        role: 'error',
        content: `[删除所选失败] ${e instanceof Error ? e.message : String(e)}`,
      });
    }
  }

  async function undoCheckpoint(cp: { id: string; files?: number }) {
    if (
      !(await deps.confirmAsk(
        `撤销本次任务的改动？\n${cp.files} 个文件将恢复到任务开始前（含删除本次新建的已跟踪文件）。\nshell 副作用不可回滚。`
      ))
    )
      return;
    try {
      const d = await apiPost<{ ok?: boolean; error?: string }>('/api/checkpoints/restore', {
        id: cp.id,
        session_id: deps.getState().currentSessionId,
      });
      deps.pushMsg(deps.curKey(), {
        id: deps.nextId(),
        role: 'system',
        content: d.ok ? `已撤销：${cp.files} 个文件恢复到任务开始前` : `撤销失败：${d.error}`,
      });
      deps.refreshDock();
    } catch (e) {
      deps.pushMsg(deps.curKey(), { id: deps.nextId(), role: 'error', content: `[撤销请求失败] ${e}` });
    }
  }

  async function undoFileCheckpoint(path: string) {
    const cp = deps.getState().dockCp;
    if (!cp || !path) return;
    if (!(await deps.confirmAsk(`撤销这个文件的改动？\n${path} 将恢复到任务开始前，其它文件不动。`))) return;
    try {
      const d = await apiPost<{ ok?: boolean; error?: string }>('/api/checkpoints/restore', {
        id: cp.id,
        path,
        session_id: deps.getState().currentSessionId,
      });
      deps.pushMsg(deps.curKey(), {
        id: deps.nextId(),
        role: 'system',
        content: d.ok ? `已撤销：${path} 恢复到任务开始前` : `撤销失败：${d.error}`,
      });
      deps.refreshDock();
      deps.refreshGitPane(true);
    } catch (e) {
      deps.pushMsg(deps.curKey(), { id: deps.nextId(), role: 'error', content: `[撤销请求失败] ${e}` });
    }
  }

  function patchMessageApproval(id: string, approved: boolean | null) {
    deps.updMsgs(deps.curKey(), (a) =>
      a.map((m) => {
        if (!(m.approval && m.approval.id === id)) return m;
        return {
          ...m,
          approval: { ...m.approval, decided: approved },
          parts: settleApprovalOnParts(m.parts, id, approved),
        };
      })
    );
  }

  async function decideApproval(id: string, approved: boolean, remember = false) {
    patchMessageApproval(id, approved);
    try {
      await apiPost('/api/approvals', { id, approved, remember });
    } catch (e) {
      patchMessageApproval(id, null);
      deps.pushMsg(deps.curKey(), {
        id: deps.nextId(),
        role: 'error',
        content: `[审批决定提交失败，已恢复待决定] ${e}`,
      });
    }
  }

  function askQs(q: AskQuestionItem) {
    return Array.isArray(q.questions) && q.questions.length ? q.questions : [q];
  }

  function askUiOf(q: AskQuestionItem): AskUiEntry {
    const cur = deps.getState().askUi[q.id];
    if (cur) return cur;
    return { idx: 0, items: askQs(q).map(() => ({ picked: [], other: '' })) };
  }

  function setAskIdx(q: AskQuestionItem, idx: number) {
    const cur = askUiOf(q);
    deps.setState({ askUi: { ...deps.getState().askUi, [q.id]: { ...cur, idx } } });
  }

  function setAskItem(q: AskQuestionItem, i: number, patch: Partial<{ picked: string[]; other: string }>) {
    const cur = askUiOf(q);
    const items = cur.items.map((it, j) => (j === i ? { ...it, ...patch } : it));
    deps.setState({ askUi: { ...deps.getState().askUi, [q.id]: { ...cur, items } } });
  }

  function pickAskOption(q: AskQuestionItem, label: string, item = 0) {
    const qs = askQs(q);
    const it = askUiOf(q).items[item] || { picked: [], other: '' };
    if ((qs[item] || qs[0]).multiSelect) {
      const picked = it.picked.includes(label) ? it.picked.filter((x) => x !== label) : [...it.picked, label];
      setAskItem(q, item, { picked });
    } else if (qs.length === 1) {
      answerAsk(q, { selected: [label] });
    } else {
      setAskItem(q, item, { picked: [label] });
    }
  }

  async function answerAsk(q: AskQuestionItem, payload: Record<string, unknown>) {
    if (askSending.has(q.id)) return;
    askSending.add(q.id);
    deps.updMsgs(deps.curKey(), (a) =>
      a.map((m) => (m.question && m.question.id === q.id ? { ...m, question: { ...m.question, answered: payload } } : m))
    );
    try {
      await apiPost('/api/ask', { id: q.id, ...payload });
      deps.updMsgs(deps.curKey(), (a) =>
        a.map((m) =>
          m.question && m.question.id === q.id
            ? { ...m, parts: attachAskToToolPart(m.parts, { id: q.id, ...payload }) }
            : m
        )
      );
    } catch (e) {
      deps.updMsgs(deps.curKey(), (a) =>
        a.map((m) => (m.question && m.question.id === q.id ? { ...m, question: { ...m.question, answered: null } } : m))
      );
      deps.pushMsg(deps.curKey(), { id: deps.nextId(), role: 'error', content: `[回答提交失败，已恢复待回答] ${e}` });
    } finally {
      askSending.delete(q.id);
    }
  }

  function submitAskOther(q: AskQuestionItem, item = 0) {
    const it = askUiOf(q).items[item] || { picked: [], other: '' };
    const other = (it.other || '').trim();
    if (!other) return;
    const qs = askQs(q);
    answerAsk(q, { selected: (qs[item] || qs[0]).multiSelect ? [...it.picked] : [], other });
  }

  function submitAskAll(q: AskQuestionItem) {
    const ui = askUiOf(q);
    const answers = askQs(q).map((_, i) => {
      const it = ui.items[i] || { picked: [], other: '' };
      return { selected: [...it.picked], other: (it.other || '').trim() };
    });
    answerAsk(q, { answers });
  }

  function nextAsk(q: AskQuestionItem, idx: number) {
    if (idx >= askQs(q).length - 1) submitAskAll(q);
    else setAskIdx(q, idx + 1);
  }

  return {
    truncateRequest,
    fileUserIndex,
    reloadSessionView,
    retryCompact,
    startCompactMarker,
    settleCompactMarker,
    withRunningCompacts,
    truncateViewBefore,
    attachmentsForComposer,
    beginEdit,
    restoreToComposer,
    cancelComposerEdit,
    saveComposerEdit,
    enterSelect,
    exitSelect,
    toggleSelect,
    selectRow,
    selectedDeleteTargets,
    deleteSelected,
    undoCheckpoint,
    undoFileCheckpoint,
    patchMessageApproval,
    decideApproval,
    askQs,
    askUiOf,
    setAskIdx,
    setAskItem,
    pickAskOption,
    answerAsk,
    submitAskOther,
    submitAskAll,
    nextAsk,
  };
}
