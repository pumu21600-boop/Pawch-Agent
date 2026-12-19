// 页面刷新/重开前的运行态快照（live stash）与排队恢复控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

export interface OutboxItem {
  id: string;
  text?: string;
  atts?: unknown[];
  convs?: unknown[];
  refs?: string[];
  files?: unknown[];
  abilities?: unknown[];
  ts?: number;
}

export interface StashMsgItem {
  id: string;
  role?: string;
  streaming?: boolean;
  [k: string]: unknown;
}

export interface LiveStashRecord {
  sid: string;
  ts: number;
  seq: number;
  msgs: StashMsgItem[];
  outbox: OutboxItem[];
}

export interface LiveStashState {
  currentSessionId: string | null;
  streams: Record<string, unknown>;
  chatSeq: Record<string, number>;
  sessionMsgs: Record<string, StashMsgItem[]>;
  outbox: Record<string, OutboxItem[]>;
}

export interface LiveStashDeps {
  LIVE_SID_KEY: string;
  getState: () => LiveStashState;
  curKey: () => string;
  persistComposer: (key: string) => void;
  persistFileDrafts: () => void;
  writeLiveStashRecord: (storage: Storage, record: LiveStashRecord) => boolean | void;
  readLiveStashRecord: (storage: Storage, id: string) => LiveStashRecord | null;
  clearLiveStashRecord: (storage: Storage) => void;
  outboxNotYetSent: (items: OutboxItem[], msgs: StashMsgItem[]) => OutboxItem[];
  setOutbox: (v: Record<string, OutboxItem[]>) => void;
  updMsgs: (key: string, fn: (arr: StashMsgItem[]) => StashMsgItem[]) => void;
}

export function createLiveStashController(deps: LiveStashDeps) {
  function stashLiveState() {
    try {
      const key = deps.curKey();
      deps.persistComposer(key);
      deps.persistFileDrafts();
      const s = deps.getState();
      const liveHit =
        !!s.streams[key] ||
        ((s.chatSeq[key] || 0) > 0 &&
          (s.sessionMsgs[key] || []).some((m) => m.role === 'assistant' && m.streaming));
      if (!liveHit) {
        try {
          sessionStorage.removeItem(deps.LIVE_SID_KEY);
        } catch {}
        return;
      }
      try {
        if (key !== '@new') sessionStorage.setItem(deps.LIVE_SID_KEY, key);
      } catch {}
      const msgs = s.sessionMsgs[key];
      if (!msgs || !msgs.length) return;
      const queued = (s.outbox[key] || []).map((it) => ({
        id: it.id,
        text: it.text,
        atts: it.atts || [],
        convs: it.convs || [],
        refs: it.refs || [],
        files: it.files || [],
        abilities: it.abilities || [],
        ts: it.ts || Date.now(),
      }));
      const payload: LiveStashRecord = {
        sid: s.currentSessionId || '',
        ts: Date.now(),
        seq: s.chatSeq[key] || 0,
        msgs,
        outbox: queued,
      };
      if (deps.writeLiveStashRecord(sessionStorage, payload) === false) {
        // 历史消息过大（如含截图附件）超 2MB 时，剥离旧消息的附件重试，避免整份快照丢失
        const lightMsgs = msgs.map((m, idx) =>
          idx < msgs.length - 2 && m.attachments ? { ...m, attachments: undefined } : m
        );
        deps.writeLiveStashRecord(sessionStorage, { ...payload, msgs: lightMsgs });
      }
    } catch {}
  }

  function readLiveStash(id: string) {
    return deps.readLiveStashRecord(sessionStorage, id);
  }

  function clearLiveStash() {
    deps.clearLiveStashRecord(sessionStorage);
  }

  function restoreQueuedOutbox(key: string, items: OutboxItem[]) {
    const s = deps.getState();
    const clean = deps
      .outboxNotYetSent(items, s.sessionMsgs[key] || [])
      .filter((it) => it && it.id)
      .map((it) => ({
        id: it.id,
        text: it.text || '',
        atts: it.atts || [],
        convs: it.convs || [],
        refs: it.refs || [],
        files: it.files || [],
        abilities: it.abilities || [],
        ts: it.ts || Date.now(),
      }));
    if (!clean.length) return;
    deps.setOutbox({ ...s.outbox, [key]: clean });
    const have = new Set((s.sessionMsgs[key] || []).map((m) => m.id));
    const bubbles = clean
      .filter((it) => !have.has(it.id))
      .map((it) => ({
        id: it.id,
        role: 'user',
        content: it.text,
        attachments: it.atts,
        convs: it.convs,
        files: it.files,
        abilities: it.abilities,
        queued: true,
        ts: it.ts,
      }));
    if (bubbles.length) deps.updMsgs(key, (a) => [...a, ...bubbles]);
  }

  return {
    stashLiveState,
    readLiveStash,
    clearLiveStash,
    restoreQueuedOutbox,
  };
}
