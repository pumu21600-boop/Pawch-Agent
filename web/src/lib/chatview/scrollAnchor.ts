// 聊天视口滚动锚定、钉底跟随、滑动唤出回底按钮与截断期高度冻结控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

export interface ScrollAnchorItem {
  id: string | null;
  offset: number;
}

export interface ScrollAnchor {
  bottom: boolean;
  ids: ScrollAnchorItem[];
}

export interface ScrollAnchorState {
  chatBody: HTMLElement | null;
  chatPinned: boolean;
  scrollFreeze: { top: number; key: string; armed: boolean; truncated: boolean } | null;
  scrollSpacerPx: number;
}

export interface ScrollAnchorDeps {
  getState: () => ScrollAnchorState;
  curKey: () => string;
  setChatPinned: (v: boolean) => void;
  setJumpBottomVisible: (v: boolean) => void;
  setScrollFreeze: (v: { top: number; key: string; armed: boolean; truncated: boolean } | null) => void;
  setScrollSpacerPx: (v: number) => void;
  setPendingScrollAnchor: (v: ScrollAnchor | null) => void;
  setMsgs: (key: string, arr: unknown[]) => void;
  tick: () => Promise<void>;
}

const JUMP_BOTTOM_STAY_MS = 3000;

export function createScrollAnchorController(deps: ScrollAnchorDeps) {
  let jumpBottomTimer: ReturnType<typeof setTimeout> | null = null;
  let scrollSettleToken = 0;
  let settlingBottom = false;
  let scrollFreezeAbort: (() => void) | null = null;
  let scrollFreezeToken = 0;

  function hideJumpBottom() {
    deps.setJumpBottomVisible(false);
    if (jumpBottomTimer) {
      clearTimeout(jumpBottomTimer);
      jumpBottomTimer = null;
    }
  }

  function onUserSlide() {
    deps.setJumpBottomVisible(true);
    if (jumpBottomTimer) clearTimeout(jumpBottomTimer);
    jumpBottomTimer = setTimeout(() => {
      deps.setJumpBottomVisible(false);
      jumpBottomTimer = null;
    }, JUMP_BOTTOM_STAY_MS);
  }

  function onChatScroll() {
    const { chatBody } = deps.getState();
    if (!chatBody) return;
    // 正在对齐底部（如页面刚加载、content-visibility 撑高）时不因 scrollHeight 增大而误解除钉底
    if (settlingBottom) return;
    const pinned = chatBody.scrollTop + chatBody.clientHeight >= chatBody.scrollHeight - 60;
    deps.setChatPinned(pinned);
    if (pinned) hideJumpBottom();
  }

  function scrollToBottom() {
    const { chatBody } = deps.getState();
    if (!chatBody) return;
    deps.setChatPinned(true);
    chatBody.scrollTo({ top: chatBody.scrollHeight, behavior: 'smooth' });
  }

  function beginScrollFreeze(key: string) {
    const { chatPinned, chatBody } = deps.getState();
    if (chatPinned || !chatBody) return;
    const fToken = ++scrollFreezeToken;
    deps.setScrollFreeze({ top: chatBody.scrollTop, key, armed: true, truncated: false });
    if (scrollFreezeAbort) {
      chatBody.removeEventListener('wheel', scrollFreezeAbort, true);
      chatBody.removeEventListener('touchstart', scrollFreezeAbort, true);
      chatBody.removeEventListener('mousedown', scrollFreezeAbort, true);
    }
    const abortFn = () => {
      chatBody.removeEventListener('wheel', abortFn, true);
      chatBody.removeEventListener('touchstart', abortFn, true);
      chatBody.removeEventListener('mousedown', abortFn, true);
      if (fToken !== scrollFreezeToken) return;
      deps.setScrollFreeze(null);
      deps.setScrollSpacerPx(0);
    };
    scrollFreezeAbort = abortFn;
    chatBody.addEventListener('wheel', abortFn, { once: true, capture: true });
    chatBody.addEventListener('touchstart', abortFn, { once: true, capture: true });
    chatBody.addEventListener('mousedown', abortFn, { once: true, capture: true });
  }

  function syncScrollFreeze() {
    const { scrollFreeze, scrollSpacerPx, chatBody } = deps.getState();
    if (!scrollFreeze || !scrollFreeze.armed || !chatBody || scrollFreeze.key !== deps.curKey()) return;
    const natural = chatBody.scrollHeight - scrollSpacerPx;
    const need = Math.max(0, scrollFreeze.top + chatBody.clientHeight - natural);
    if (need !== scrollSpacerPx) deps.setScrollSpacerPx(need);
    if (need === 0) {
      if (scrollFreeze.truncated) {
        chatBody.scrollTop = scrollFreeze.top;
        deps.setScrollFreeze(null);
      }
      return;
    }
    if (Math.abs(chatBody.scrollTop - scrollFreeze.top) > 0.5) {
      chatBody.scrollTop = scrollFreeze.top;
    }
  }

  function captureScrollAnchor(): ScrollAnchor {
    const { chatBody } = deps.getState();
    if (!chatBody) return { bottom: false, ids: [] };
    const top = chatBody.getBoundingClientRect().top;
    const ids: ScrollAnchorItem[] = [];
    for (const el of chatBody.querySelectorAll('[data-mid]')) {
      const r = el.getBoundingClientRect();
      if (r.bottom > top + 1) {
        ids.push({ id: el.getAttribute('data-mid'), offset: r.top - top });
        if (ids.length >= 3) break;
      }
    }
    return { bottom: false, ids };
  }

  function findMsgEl(id: string | null) {
    const { chatBody } = deps.getState();
    if (!chatBody || !id) return null;
    const esc = window.CSS && CSS.escape ? CSS.escape(id) : String(id).replace(/["\\]/g, '\\$&');
    return chatBody.querySelector(`[data-mid="${esc}"]`);
  }

  function applyScrollAnchor(a: ScrollAnchor | null) {
    const { chatBody } = deps.getState();
    if (!chatBody || !a) return;
    if (a.bottom) {
      chatBody.scrollTop = chatBody.scrollHeight;
      return;
    }
    const top = chatBody.getBoundingClientRect().top;
    for (const it of a.ids) {
      const el = findMsgEl(it.id);
      if (!el) continue;
      const delta = el.getBoundingClientRect().top - top - it.offset;
      if (Math.abs(delta) > 0.5) chatBody.scrollTop += delta;
      return;
    }
  }

  function settleScrollAnchor(a: ScrollAnchor, key: string, maxMs = 800, keep = false) {
    const token = ++scrollSettleToken;
    const start = performance.now();
    let lastH = -1;
    let stable = 0;
    settlingBottom = a.bottom;
    let ro: ResizeObserver | null = null;
    const observed = new WeakSet<Element>();
    const boundBody = deps.getState().chatBody;
    const observeChildren = (el: HTMLElement) => {
      if (!ro) return;
      for (const ch of el.children) {
        if (!observed.has(ch)) {
          observed.add(ch);
          ro.observe(ch);
        }
      }
    };
    const hasPendingImages = (el: HTMLElement) => {
      if (!a.bottom) return false;
      for (const img of el.querySelectorAll('img')) {
        if (!img.complete) return true;
      }
      return false;
    };
    const onMediaLoad = () => {
      const curBody = deps.getState().chatBody;
      if (token !== scrollSettleToken || key !== deps.curKey() || !curBody) {
        cleanup();
        return;
      }
      if (a.bottom && curBody.scrollHeight !== lastH) {
        applyScrollAnchor(a);
        lastH = curBody.scrollHeight;
        stable = 0;
      }
    };
    const onMouseDown = (ev: MouseEvent) => {
      if (!a.bottom || !boundBody) {
        abort();
        return;
      }
      // 钉底对齐期间只认滚动条区域按下（聚焦窗口/点选文字不误打断首次落底）
      const rect = boundBody.getBoundingClientRect();
      if (ev.clientX >= rect.right - 20) abort();
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (
        ev.key === 'PageUp' ||
        ev.key === 'PageDown' ||
        ev.key === 'ArrowUp' ||
        ev.key === 'ArrowDown' ||
        ev.key === 'Home' ||
        ev.key === 'End' ||
        ev.key === ' '
      ) {
        const t = ev.target as HTMLElement | null;
        if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return;
        abort();
      }
    };
    const cleanup = () => {
      if (boundBody) {
        boundBody.removeEventListener('wheel', abort, true);
        boundBody.removeEventListener('touchstart', abort, true);
        boundBody.removeEventListener('mousedown', onMouseDown, true);
        boundBody.removeEventListener('load', onMediaLoad, true);
      }
      window.removeEventListener('keydown', onKeyDown, true);
      if (ro) {
        ro.disconnect();
        ro = null;
      }
      if (token === scrollSettleToken) settlingBottom = false;
    };
    const abort = () => {
      if (token === scrollSettleToken) {
        scrollSettleToken++;
        cleanup();
      }
    };
    if (boundBody) {
      boundBody.addEventListener('wheel', abort, { once: true, capture: true });
      boundBody.addEventListener('touchstart', abort, { once: true, capture: true });
      boundBody.addEventListener('mousedown', onMouseDown, { capture: true });
      boundBody.addEventListener('load', onMediaLoad, true);
      window.addEventListener('keydown', onKeyDown, { capture: true });
      if (typeof ResizeObserver !== 'undefined') {
        ro = new ResizeObserver(() => {
          const curBody = deps.getState().chatBody;
          if (token !== scrollSettleToken || key !== deps.curKey() || !curBody) {
            cleanup();
            return;
          }
          if (curBody.scrollHeight !== lastH) {
            applyScrollAnchor(a);
            lastH = curBody.scrollHeight;
            stable = 0;
          }
        });
        observeChildren(boundBody);
      }
    }
    const step = () => {
      const curBody = deps.getState().chatBody;
      if (token !== scrollSettleToken || key !== deps.curKey() || !curBody) {
        cleanup();
        return;
      }
      observeChildren(curBody);
      const curH = curBody.scrollHeight;
      if (curH !== lastH) {
        applyScrollAnchor(a);
        stable = 0;
        lastH = curH;
      } else if (!keep && !hasPendingImages(curBody)) {
        if (++stable >= (ro ? 72 : 12)) {
          cleanup();
          return;
        }
      }
      if (performance.now() - start < maxMs) {
        requestAnimationFrame(step);
      } else {
        cleanup();
      }
    };
    requestAnimationFrame(step);
  }

  async function swapMsgsKeepScroll(key: string, arr: unknown[]) {
    const { chatBody, chatPinned } = deps.getState();
    if (key !== deps.curKey() || !chatBody) {
      deps.setMsgs(key, arr);
      return;
    }
    const anchor = chatPinned ? { bottom: true, ids: [] } : captureScrollAnchor();
    deps.setPendingScrollAnchor(anchor);
    deps.setMsgs(key, arr);
    await deps.tick();
    applyScrollAnchor(anchor);
    settleScrollAnchor(anchor, key);
  }

  return {
    hideJumpBottom,
    onUserSlide,
    onChatScroll,
    scrollToBottom,
    beginScrollFreeze,
    syncScrollFreeze,
    captureScrollAnchor,
    applyScrollAnchor,
    settleScrollAnchor,
    swapMsgsKeepScroll,
  };
}
