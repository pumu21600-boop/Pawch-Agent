import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

registerHooks({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (e) {
      if (specifier.startsWith('.') && !/\.[a-z0-9]+$/i.test(specifier)) {
        return nextResolve(`${specifier}.ts`, context);
      }
      throw e;
    }
  },
});

const { createStreamController } = await import('../src/lib/chatview/streamController.ts');
const { addToolPart, settleToolPart, trimParts } = await import('../src/lib/chat.js');

function sseResponse(events) {
  const enc = new TextEncoder();
  const payload = events.map((ev) => `data: ${JSON.stringify(ev)}\n\n`).join('');
  const stream = new ReadableStream({
    start(controller) {
      controller.enqueue(enc.encode(payload));
      controller.close();
    },
  });
  return new Response(stream, { status: 200, headers: { 'Content-Type': 'text/event-stream' } });
}

function makeHarness(initialMsgs = []) {
  let idSeq = 1;
  const state = {
    currentSessionId: 's1',
    editTarget: null,
    input: '',
    pendingAttachments: [],
    pendingConvs: [],
    pendingFiles: [],
    pendingAbilities: [],
    sessionMsgs: { s1: initialMsgs },
    streams: {},
    outbox: {},
    guided: {},
    chatSeq: {},
    worktreeBySession: {},
    worktreeOptIn: {},
    composerConfigId: 'cfg1',
    activeConfigId: 'cfg1',
    composerModel: 'm1',
    model: 'm1',
    configs: [{ id: 'cfg1', base_url: 'http://127.0.0.1:9999' }],
    baseUrl: 'http://127.0.0.1:9999',
    composerThinkVal: '',
    approvalBySession: {},
    approvalMode: 'auto',
    workspace: '/ws',
    ctxWindow: 128000,
    ctxUsage: { projected: 0, pressure: null, window: 128000, breakdown: null },
    rpTab: '',
    controller: null,
  };
  const noop = () => {};
  const updMsgs = (key, fn) => {
    state.sessionMsgs = { ...state.sessionMsgs, [key]: fn(state.sessionMsgs[key] || []) };
  };
  const ctrl = createStreamController({
    LIVE_SID_KEY: 'live',
    getState: () => state,
    curKey: () => state.currentSessionId || '@new',
    setInput: (v) => { state.input = v; },
    setRefTokens: noop,
    setPendingAttachments: (v) => { state.pendingAttachments = v; },
    setPendingConvs: (v) => { state.pendingConvs = v; },
    setPendingFiles: (v) => { state.pendingFiles = v; },
    setPendingAbilities: (v) => { state.pendingAbilities = v; },
    setPlusMenuOpen: noop,
    setAbilityMenuOpen: noop,
    setModelMenuOpen: noop,
    setCurrentTitle: noop,
    setStreams: (v) => { state.streams = v; },
    setOutbox: (v) => { state.outbox = v; },
    setGuided: (v) => { state.guided = v; },
    setChatSeq: (fn) => { state.chatSeq = fn(state.chatSeq); },
    setWorktreeBySession: (v) => { state.worktreeBySession = v; },
    setSessionMsgs: (v) => { state.sessionMsgs = v; },
    setUsageBySession: noop,
    setCtxUsage: (v) => { state.ctxUsage = v; },
    setApiTotals: noop,
    bumpTraceReload: noop,
    saveComposerEdit: async () => {},
    usedConvs: (c) => c,
    convBlocks: () => '',
    tick: async () => {},
    resetComposerHeight: noop,
    persistComposer: noop,
    nextId: () => `id_${idSeq++}`,
    pushMsg: (key, msg) => updMsgs(key, (a) => [...a, msg]),
    updMsgs,
    patchAsst: (key, asstId, fn) =>
      updMsgs(key, (a) => a.map((m) => (m.id === asstId ? fn(m) : m))),
    syncCur: noop,
    rekey: noop,
    endTurn: (m) => ({ ...m, streaming: false }),
    contentText: (c) => (typeof c === 'string' ? c : ''),
    appendContent: (parts, text) => [...parts, { type: 'content', text }],
    appendThinking: (parts, text) => [...parts, { type: 'thinking', text }],
    settleThinking: (parts) => parts,
    trimParts,
    settleToolArgs: (parts) => parts,
    addToolPart,
    settleToolPart,
    attachApprovalToToolPart: (parts) => parts,
    settleApprovalOnParts: (parts) => parts,
    refreshGitPane: noop,
    attachCpToLastUser: noop,
    refreshDock: noop,
    loadArtifacts: noop,
    startCompactMarker: noop,
    settleCompactMarker: noop,
    warnSlowStream: noop,
    loadSessions: noop,
    clearLiveStash: noop,
    restoreQueuedOutbox: noop,
    swapMsgsKeepScroll: async () => {},
    withRunningCompacts: (_k, m) => m,
    rebuildFromSession: (m) => m,
  });
  return { state, ctrl };
}

test('deliver(silentSteer)：正常忙态引导不插入闪烁或残留的空助手气泡', async () => {
  const { state, ctrl } = makeHarness([
    { id: 'u1', role: 'user', content: '先跑一轮' },
    { id: 'a1', role: 'assistant', content: '运行中', streaming: true },
    { id: 'q1', role: 'user', content: '顺便看日志', queued: true },
  ]);
  const origFetch = globalThis.fetch;
  globalThis.fetch = async () => sseResponse([{ session: 's1' }, { steered: true }]);
  try {
    const ok = await ctrl.deliver('s1', '顺便看日志', [], {
      bubbleId: 'q1',
      steer: true,
      silentSteer: true,
    });
    assert.equal(ok, true);
    assert.equal(state.sessionMsgs.s1.length, 2, '只剩原有两条消息，不留空 assistant 气泡');
    assert.equal(state.sessionMsgs.s1[1].id, 'a1');
  } finally {
    globalThis.fetch = origFetch;
  }
});

test('deliver(interrupt)：命中服务端 M2 接管时惰性物化助手气泡并解除排队态', async () => {
  const { state, ctrl } = makeHarness([
    { id: 'u1', role: 'user', content: '上一轮' },
    { id: 'a1', role: 'assistant', content: '已结束', streaming: false },
    { id: 'q1', role: 'user', content: '改用 Python', queued: true },
  ]);
  const origFetch = globalThis.fetch;
  globalThis.fetch = async () =>
    sseResponse([
      { session: 's1' },
      { seq: 1, content: '好的，改用 Python。' },
      { seq: 2, done: true },
    ]);
  try {
    const ok = await ctrl.deliver('s1', '改用 Python', [], {
      bubbleId: 'q1',
      interrupt: true,
    });
    assert.equal(ok, true);
    const msgs = state.sessionMsgs.s1;
    assert.equal(msgs.length, 4, '应保留原 2 条 + 解除排队的 user + 新物化的 assistant');
    assert.equal(msgs[2].id, 'q1');
    assert.equal(msgs[2].queued, false);
    assert.equal(msgs[3].role, 'assistant');
    assert.equal(msgs[3].content, '好的，改用 Python。');
    assert.equal(msgs[3].streaming, false);
    assert.equal(state.streams.s1, undefined, 'done 后应清理 streams 登记');
  } finally {
    globalThis.fetch = origFetch;
  }
});

test('deliver(silentSteer)：命中服务端 M2 接管时恢复用户气泡、清理 guided 并渲染回复', async () => {
  const { state, ctrl } = makeHarness([
    { id: 'u1', role: 'user', content: '上一轮' },
    { id: 'a1', role: 'assistant', content: '已结束', streaming: false },
    { id: 'q1', role: 'user', content: '补充一条', queued: true },
  ]);
  state.guided = { s1: [{ text: '补充一条' }] };
  const origFetch = globalThis.fetch;
  globalThis.fetch = async () =>
    sseResponse([
      { session: 's1' },
      { seq: 1, content: '收到补充。' },
      { seq: 2, done: true },
    ]);
  try {
    const ok = await ctrl.deliver('s1', '补充一条', [], {
      bubbleId: 'q1',
      steer: true,
      silentSteer: true,
    });
    assert.equal(ok, true);
    const msgs = state.sessionMsgs.s1;
    assert.equal(msgs.length, 4);
    assert.equal(msgs[2].role, 'user');
    assert.equal(msgs[2].content, '补充一条');
    assert.equal(msgs[3].role, 'assistant');
    assert.equal(msgs[3].content, '收到补充。');
    assert.equal(msgs[3].streaming, false);
    assert.equal(state.guided.s1, undefined, '接管开新轮后应清空 guided 残留');
  } finally {
    globalThis.fetch = origFetch;
  }
});

test('reset.tool_ids 仅清理本轮半截运行中工具行，不影响已完成工具并重排 toolIndex', async () => {
  const { ctrl, state } = makeHarness();
  const origFetch = globalThis.fetch;
  globalThis.fetch = async () =>
    sseResponse([
      { session: 's1' },
      { seq: 1, tool_call: { id: 'done_1', name: 'read_file', args: '{}' } },
      { seq: 2, tool_result: { id: 'done_1', name: 'read_file', ok: true, preview: 'ok' } },
      { seq: 3, content: '好的半截' },
      { seq: 4, tool_call: { id: 's2_i0', name: 'edit_file', args: '{"path":"a.rs"' } },
      { seq: 5, reset: { content: 2, reasoning: 0, tool_ids: ['s2_i0', 'done_1'] } },
      { seq: 6, tool_call: { id: 's2_i0', name: 'edit_file', args: '{"path":"a.rs"}' } },
      { seq: 7, tool_result: { id: 's2_i0', name: 'edit_file', ok: true, preview: 'edited' } },
      { seq: 8, done: true },
    ]);
  try {
    const ok = await ctrl.deliver('s1', '改文件', [], {});
    assert.equal(ok, true);
    const a1 = state.sessionMsgs.s1.find((m) => m.role === 'assistant');
    assert.ok(a1);
    assert.equal(a1.content, '好的');
    assert.equal(a1.tools.length, 2);
    assert.equal(a1.tools[0].id, 'done_1');
    assert.equal(a1.tools[0].status, 'ok');
    assert.equal(a1.tools[1].id, 's2_i0');
    assert.equal(a1.tools[1].status, 'ok');
    assert.equal(a1.tools[1].args, '{"path":"a.rs"}');
    const toolParts = a1.parts.filter((p) => p.type === 'tool');
    assert.equal(toolParts.length, 2);
    assert.equal(toolParts[0].toolIndex, 0);
    assert.equal(toolParts[1].toolIndex, 1);
  } finally {
    globalThis.fetch = origFetch;
  }
});
