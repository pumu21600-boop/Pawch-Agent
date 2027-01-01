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
  isDragging?: () => boolean;
  setChatPinned: (v: boolean) => void;
  setJumpBottomVisible: (v: boolean) => void;
  setScrollFreeze: (v: { top: number; key: string; armed: boolean; truncated: boolean } | null) => void;
  setScrollSpacerPx: (v: number) => void;
  setPendingScrollAnchor: (v: ScrollAnchor | null) => void;
  setMsgs: (key: string, arr: unknown[]) => void;
  tick: () => Promise<void>;
}

const JUMP_BOTTOM_STAY_MS = 3000;
// 容忍单条新工具行（~31px）或流式换行导致的瞬时高度增长，避免误判脱离钉底；
// 用户主动上滚仍由 onUserWheel(deltaY < 0) 立即解除钉底。
const PIN_THRESHOLD = 64;

export function createScrollAnchorController(deps: ScrollAnchorDeps) {
  let jumpBottomTimer: ReturnType<typeof setTimeout> | null = null;
  let scrollSettleToken = 0;
  let settlingBottom = false;
  let lastChatScrollTop = 0;
  let lastChatScrollHeight = 0;
  let settleAbortFn: (() => void) | null = null;
  let scrollFreezeAbort: (() => void) | null = null;
  let scrollFreezeToken = 0;
  let streamRo: ResizeObserver | null = null;
  let streamBody: HTMLElement | null = null;
  const streamObserved = new WeakSet<Element>();
  let streamFollowActive = false;

  function abortSettle() {
    if (settleAbortFn) {
      settleAbortFn();
    } else {
      scrollSettleToken++;
      settlingBottom = false;
    }
  }

  function hideJumpBottom() {
    deps.setJumpBottomVisible(false);
    if (jumpBottomTimer) {
      clearTimeout(jumpBottomTimer);
      jumpBottomTimer = null;
    }
  }

  function onUserSlide() {
    if (deps.getState().chatPinned) return;
    deps.setJumpBottomVisible(true);
    if (jumpBottomTimer) clearTimeout(jumpBottomTimer);
    jumpBottomTimer = setTimeout(() => {
      deps.setJumpBottomVisible(false);
      jumpBottomTimer = null;
    }, JUMP_BOTTOM_STAY_MS);
  }

  function inInnerScrollable(target: EventTarget | null): boolean {
    const { chatBody } = deps.getState();
    let el =
      target && typeof target === 'object' && 'parentElement' in target
        ? (target as HTMLElement)
        : null;
    while (el && el !== chatBody) {
      if (el.scrollHeight > el.clientHeight + 2) {
        const oy = typeof getComputedStyle === 'function' ? getComputedStyle(el).overflowY : '';
        if (oy === 'auto' || oy === 'scroll') return true;
      }
      el = el.parentElement;
    }
    return false;
  }

  function onUserWheel(e: WheelEvent) {
    if (e && inInnerScrollable(e.target)) return;
    if (e && e.deltaY < 0) {
      const { chatBody, chatPinned } = deps.getState();
      // 主对话区尚无溢出可滚空间（如新对话刚发第一条）时，向上轻碰滚轮不解除钉底，
      // 避免后续工具/正文撑出滚动条后视图卡在顶部不动。
      if (chatBody && chatBody.scrollHeight > chatBody.clientHeight + 2) {
        abortSettle();
        if (chatPinned) deps.setChatPinned(false);
      }
    }
    onUserSlide();
  }

  function onUserMouseDown(e: MouseEvent) {
    const { chatBody } = deps.getState();
    if (!chatBody || !e) return;
    const rect = chatBody.getBoundingClientRect();
    // 只有拖动右侧滚动条才算滑动操作；点击消息区按钮（如展开工具块）不触发回底条与根重绘
    if (e.clientX >= rect.right - 20) {
      abortSettle();
      onUserSlide();
    }
  }

  function onChatScroll() {
    const { chatBody } = deps.getState();
    if (!chatBody) return;
    const curTop = chatBody.scrollTop;
    const curH = chatBody.scrollHeight;
    // 正在对齐底部（如页面刚加载、content-visibility 撑高）时不因 scrollHeight 增大而误解除钉底
    if (settlingBottom) {
      lastChatScrollTop = curTop;
      lastChatScrollHeight = curH;
      return;
    }
    const atBottom = curTop + chatBody.clientHeight >= curH - PIN_THRESHOLD;
    if (atBottom) {
      deps.setChatPinned(true);
      hideJumpBottom();
    } else if (curH >= lastChatScrollHeight - 1 && curTop < lastChatScrollTop - 2) {
      // 仅当内容未收缩且滚动条真实上移（用户拖滑块/键盘上翻）时才解除钉底；
      // 流式大表格/工具增高，以及过程块收起/截断导致浏览器钳位 scrollTop 均不误解除钉底。
      deps.setChatPinned(false);
    }
    lastChatScrollTop = curTop;
    lastChatScrollHeight = curH;
  }

  function syncScrollTop() {
    const { chatBody } = deps.getState();
    if (chatBody) {
      lastChatScrollTop = chatBody.scrollTop;
      lastChatScrollHeight = chatBody.scrollHeight;
    }
  }

  function pinToBottom() {
    abortSettle();
    deps.setScrollFreeze(null);
    deps.setScrollSpacerPx(0);
    deps.setChatPinned(true);
    hideJumpBottom();
    const { chatBody } = deps.getState();
    if (chatBody) {
      chatBody.scrollTop = chatBody.scrollHeight;
      lastChatScrollTop = chatBody.scrollTop;
      lastChatScrollHeight = chatBody.scrollHeight;
    }
  }

  function onManualExpand(isStreaming: boolean) {
    abortSettle();
    deps.tick().then(() => {
      const { chatBody } = deps.getState();
      if (!chatBody) return;
      if (isStreaming) {
        onChatScroll();
        return;
      }
      // 非流式下用户主动展开历史工具块：不强钉底；若展开后已不在底部则解除钉底以守住当前阅读位
      const atBottom = chatBody.scrollTop + chatBody.clientHeight >= chatBody.scrollHeight - PIN_THRESHOLD;
      if (!atBottom) deps.setChatPinned(false);
      lastChatScrollTop = chatBody.scrollTop;
      lastChatScrollHeight = chatBody.scrollHeight;
    });
  }

  function observeStreamChildren(el: HTMLElement) {
    if (!streamRo) return;
    for (const ch of el.children) {
      if (!streamObserved.has(ch)) {
        streamObserved.add(ch);
        streamRo.observe(ch);
      }
    }
  }

  function stopStreamFollow() {
    streamFollowActive = false;
    if (streamRo) {
      streamRo.disconnect();
      streamRo = null;
    }
    streamBody = null;
  }

  function syncStreamFollow(active: boolean) {
    const { chatBody } = deps.getState();
    if (!active || !chatBody || typeof ResizeObserver === 'undefined') {
      if (streamRo || streamFollowActive) stopStreamFollow();
      return;
    }
    if (streamRo && streamBody === chatBody) {
      streamFollowActive = true;
      observeStreamChildren(chatBody);
      return;
    }
    stopStreamFollow();
    streamFollowActive = true;
    streamBody = chatBody;
    streamRo = new ResizeObserver(() => {
      if (!streamFollowActive) return;
      const st = deps.getState();
      if (!st.chatBody || !st.chatPinned || st.scrollFreeze) return;
      if (deps.isDragging && deps.isDragging()) return;
      const curH = st.chatBody.scrollHeight;
      if (curH > lastChatScrollHeight + 1 || st.chatBody.scrollTop + st.chatBody.clientHeight < curH - 1) {
        st.chatBody.scrollTop = curH;
        lastChatScrollTop = st.chatBody.scrollTop;
        lastChatScrollHeight = curH;
      }
    });
    observeStreamChildren(chatBody);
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

  function hasPendingMedia(el: HTMLElement | null | undefined): boolean {
    if (!el || typeof el.querySelectorAll !== 'function') return false;
    for (const img of el.querySelectorAll('img')) {
      if (!img.complete) return true;
    }
    // 内嵌交互式 HTML 仍在拉取或生成时，继续等它撑开最终高度
    if (typeof el.querySelector === 'function' && el.querySelector('.md-embed-state')) return true;
    return false;
  }

  function applyScrollAnchor(a: ScrollAnchor | null) {
    const { chatBody } = deps.getState();
    if (!chatBody || !a) return;
    if (a.bottom) {
      chatBody.scrollTop = chatBody.scrollHeight;
      lastChatScrollTop = chatBody.scrollTop;
      lastChatScrollHeight = chatBody.scrollHeight;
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
    const hasPendingForAnchor = (el: HTMLElement) => a.bottom && hasPendingMedia(el);
    const isOffBottom = (el: HTMLElement) =>
      a.bottom && el.scrollTop + el.clientHeight < el.scrollHeight - 2;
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
      // 钉底对齐期间：点击滚动条或任何可交互控件（如展开工具调用过程块）立即停止强钉底
      const t = ev.target as HTMLElement | null;
      if (t && t.closest && t.closest('button, a, summary, input, textarea, [role="button"]')) {
        abort();
        return;
      }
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
      if (token === scrollSettleToken) {
        if (a.bottom) syncScrollTop();
        settlingBottom = false;
        settleAbortFn = null;
      }
    };
    const abort = () => {
      if (token === scrollSettleToken) {
        scrollSettleToken++;
        cleanup();
      }
    };
    settleAbortFn = abort;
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
          if (curBody.scrollHeight !== lastH || isOffBottom(curBody)) {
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
      if (curH !== lastH || isOffBottom(curBody)) {
        applyScrollAnchor(a);
        stable = 0;
        lastH = curH;
      } else if (!keep && !hasPendingForAnchor(curBody)) {
        if (++stable >= (ro ? 18 : 10)) {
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
    abortSettle,
    hideJumpBottom,
    onUserSlide,
    onUserWheel,
    onUserMouseDown,
    onChatScroll,
    syncScrollTop,
    pinToBottom,
    onManualExpand,
    syncStreamFollow,
    stopStreamFollow,
    scrollToBottom,
    beginScrollFreeze,
    syncScrollFreeze,
    hasPendingMedia,
    captureScrollAnchor,
    applyScrollAnchor,
    settleScrollAnchor,
    swapMsgsKeepScroll,
  };
}
