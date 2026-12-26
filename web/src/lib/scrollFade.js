// 固定最大高度可滚动视口的上下边缘柔淡遮罩 action（与工具调用 .process-body 同口径）：
// 内容未超出时自然高度、无遮罩；超出时按实际滚动位置动态维护 data-fade-top / data-fade-bottom。
export function scrollFade(node, opts = {}) {
  let disabled = !!(opts && opts.disabled);
  const threshold = typeof opts?.threshold === 'number' ? opts.threshold : 4;
  let rafId = 0;

  const clear = () => {
    node.removeAttribute('data-fade-top');
    node.removeAttribute('data-fade-bottom');
  };

  const sync = () => {
    rafId = 0;
    if (disabled) {
      clear();
      return;
    }
    const topFade = node.scrollTop > threshold;
    const botFade = node.scrollHeight - node.scrollTop - node.clientHeight > threshold;
    if (topFade) node.setAttribute('data-fade-top', '');
    else node.removeAttribute('data-fade-top');
    if (botFade) node.setAttribute('data-fade-bottom', '');
    else node.removeAttribute('data-fade-bottom');
  };

  const scheduleSync = () => {
    if (rafId) return;
    rafId = requestAnimationFrame(sync);
  };

  const onScroll = () => sync();
  const mo = typeof MutationObserver !== 'undefined' ? new MutationObserver(scheduleSync) : null;
  const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(scheduleSync) : null;

  node.addEventListener('scroll', onScroll, { passive: true });
  if (mo) mo.observe(node, { childList: true, characterData: true, subtree: true });
  if (ro) ro.observe(node);
  scheduleSync();

  return {
    update(nextOpts = {}) {
      disabled = !!(nextOpts && nextOpts.disabled);
      scheduleSync();
    },
    destroy() {
      if (rafId) cancelAnimationFrame(rafId);
      node.removeEventListener('scroll', onScroll);
      if (mo) mo.disconnect();
      if (ro) ro.disconnect();
      clear();
    },
  };
}
