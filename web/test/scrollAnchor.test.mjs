import test from 'node:test';
import assert from 'node:assert/strict';
import { createScrollAnchorController } from '../src/lib/chatview/scrollAnchor.ts';

function makeHarness({ clientHeight = 800, scrollHeight = 800, scrollTop = 0, chatPinned = true } = {}) {
  let _scrollTop = scrollTop;
  let _scrollHeight = scrollHeight;
  let _clientHeight = clientHeight;
  const chatBody = {
    get clientHeight() { return _clientHeight; },
    set clientHeight(v) { _clientHeight = v; },
    get scrollHeight() { return _scrollHeight; },
    set scrollHeight(v) {
      _scrollHeight = v;
      const maxTop = Math.max(0, _scrollHeight - _clientHeight);
      if (_scrollTop > maxTop) _scrollTop = maxTop;
    },
    get scrollTop() { return _scrollTop; },
    set scrollTop(v) {
      const maxTop = Math.max(0, _scrollHeight - _clientHeight);
      _scrollTop = Math.max(0, Math.min(maxTop, v));
    },
    children: [],
    parentElement: null,
    getBoundingClientRect: () => ({ top: 0, right: 1000, bottom: _clientHeight, left: 0 }),
    addEventListener: () => {},
    removeEventListener: () => {},
    querySelectorAll: () => [],
    scrollTo: ({ top }) => {
      chatBody.scrollTop = top;
    },
  };
  const state = {
    chatBody,
    chatPinned,
    jumpBottomVisible: false,
    scrollFreeze: null,
    scrollSpacerPx: 0,
    pendingScrollAnchor: null,
  };
  const ctrl = createScrollAnchorController({
    getState: () => ({
      chatBody: state.chatBody,
      chatPinned: state.chatPinned,
      scrollFreeze: state.scrollFreeze,
      scrollSpacerPx: state.scrollSpacerPx,
    }),
    curKey: () => 's1',
    setChatPinned: (v) => { state.chatPinned = v; },
    setJumpBottomVisible: (v) => { state.jumpBottomVisible = v; },
    setScrollFreeze: (v) => { state.scrollFreeze = v; },
    setScrollSpacerPx: (v) => { state.scrollSpacerPx = v; },
    setPendingScrollAnchor: (v) => { state.pendingScrollAnchor = v; },
    setMsgs: () => {},
    tick: async () => {},
  });
  return { state, chatBody, ctrl };
}

test('onUserWheel up does not unpin when chatBody has no overflow yet', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 800, scrollTop: 0, chatPinned: true });
  ctrl.onUserWheel({ deltaY: -120, target: chatBody });
  assert.equal(state.chatPinned, true);
});

test('onUserWheel up unpins immediately when chatBody overflows', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1400, scrollTop: 600, chatPinned: true });
  ctrl.onUserWheel({ deltaY: -120, target: chatBody });
  assert.equal(state.chatPinned, false);
  assert.equal(state.jumpBottomVisible, true);
});

test('onUserWheel up inside inner scrollable does not unpin outer chatBody', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1400, scrollTop: 600, chatPinned: true });
  const prevGcs = globalThis.getComputedStyle;
  globalThis.getComputedStyle = () => ({ overflowY: 'auto' });
  try {
    const inner = { scrollHeight: 700, clientHeight: 400, parentElement: chatBody };
    ctrl.onUserWheel({ deltaY: -120, target: inner });
    assert.equal(state.chatPinned, true);
  } finally {
    globalThis.getComputedStyle = prevGcs;
  }
});

test('onChatScroll stays pinned when streaming grows scrollHeight by > 64px', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1200, scrollTop: 400, chatPinned: true });
  ctrl.syncScrollTop();
  chatBody.scrollHeight = 1600; // big markdown table arrives before scrollTop updates
  ctrl.onChatScroll();
  assert.equal(state.chatPinned, true);
});

test('onChatScroll stays pinned when process collapse shrinks scrollHeight and clamps scrollTop', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1800, scrollTop: 1000, chatPinned: true });
  ctrl.syncScrollTop();
  // Simulate process block collapsing while content below makes curTop momentarily not atBottom
  chatBody.scrollHeight = 1300; // clamps scrollTop to 500
  chatBody.scrollHeight = 1500; // still < lastChatScrollHeight (1800), curTop=500 < lastChatScrollTop(1000)
  ctrl.onChatScroll();
  assert.equal(state.chatPinned, true);
});

test('onChatScroll unpins when user drags scrollbar upward without layout shrink', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1800, scrollTop: 1000, chatPinned: true });
  ctrl.syncScrollTop();
  chatBody.scrollTop = 400;
  ctrl.onChatScroll();
  assert.equal(state.chatPinned, false);
});

test('pinToBottom clears scrollFreeze/spacer, pins, and jumps to bottom', () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1600, scrollTop: 0, chatPinned: false });
  state.scrollFreeze = { top: 0, key: 's1', armed: true, truncated: true };
  state.scrollSpacerPx = 800;
  ctrl.pinToBottom();
  assert.equal(state.chatPinned, true);
  assert.equal(state.scrollFreeze, null);
  assert.equal(state.scrollSpacerPx, 0);
  assert.equal(chatBody.scrollTop, 800);
});

test('onManualExpand keeps viewport put and unpins when idle expansion pushes bottom offscreen', async () => {
  const { state, chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1200, scrollTop: 400, chatPinned: true });
  ctrl.syncScrollTop();
  chatBody.scrollHeight = 1680; // expanded tool block in completed turn
  ctrl.onManualExpand(false);
  await Promise.resolve();
  assert.equal(state.chatPinned, false);
  assert.equal(chatBody.scrollTop, 400);
});

test('hasPendingMedia detects incomplete images and pending embeds', () => {
  const { chatBody, ctrl } = makeHarness();
  let imgs = [{ complete: true }];
  let embed = null;
  chatBody.querySelectorAll = (sel) => (sel === 'img' ? imgs : []);
  chatBody.querySelector = (sel) => (sel === '.md-embed-state' ? embed : null);

  assert.equal(ctrl.hasPendingMedia(chatBody), false);

  imgs = [{ complete: false }];
  assert.equal(ctrl.hasPendingMedia(chatBody), true);

  imgs = [{ complete: true }];
  embed = {};
  assert.equal(ctrl.hasPendingMedia(chatBody), true);
});

test('settleScrollAnchor follows late screenshot load after stream ends', () => {
  const listeners = new Map();
  const prevWindow = globalThis.window;
  const prevRaf = globalThis.requestAnimationFrame;
  globalThis.window = {
    addEventListener: () => {},
    removeEventListener: () => {},
  };
  globalThis.requestAnimationFrame = () => 0;
  try {
    const { chatBody, ctrl } = makeHarness({ clientHeight: 800, scrollHeight: 1200, scrollTop: 400, chatPinned: true });
    chatBody.addEventListener = (type, fn) => { listeners.set(type, fn); };
    chatBody.removeEventListener = (type) => { listeners.delete(type); };
    chatBody.querySelectorAll = (sel) => (sel === 'img' ? [{ complete: false }] : []);
    chatBody.querySelector = () => null;

    ctrl.settleScrollAnchor({ bottom: true, ids: [] }, 's1', 2500, false);

    // Screenshot finishes loading 200ms after stream ends, growing scrollHeight by 420px
    chatBody.scrollHeight = 1620;
    const onLoad = listeners.get('load');
    assert.equal(typeof onLoad, 'function');
    onLoad();

    assert.equal(chatBody.scrollTop, 820);
  } finally {
    globalThis.window = prevWindow;
    globalThis.requestAnimationFrame = prevRaf;
  }
});
