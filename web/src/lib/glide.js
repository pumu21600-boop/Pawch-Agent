/**
 * Svelte action: 为分段切换 / 页签 / 竖排单选容器挂载共享平移蓝细标（.glide-bar）。
 * 配合 ui.css 的 .glide-tabs（横向）或 .glide-tabs-y（竖向）使用，
 * 实现零背景块、切换平滑平移效果。
 */
export function glideIndicator(node, opts = '.active') {
  let sel = '.active';
  let axis = 'x';
  const parseOpts = (o) => {
    if (typeof o === 'string') {
      sel = o;
      axis = 'x';
    } else if (o && typeof o === 'object') {
      sel = o.selector || '.active';
      axis = o.axis === 'y' ? 'y' : 'x';
    }
  };
  parseOpts(opts);

  const bar = document.createElement('span');
  bar.className = 'glide-bar';
  bar.setAttribute('aria-hidden', 'true');
  let ready = false;
  let dragging = false;
  let curPos = 0;

  const getItems = () =>
    Array.from(node.children).filter(
      (el) => el !== bar && el.offsetParent !== null && !el.disabled
    );

  const posForItem = (item) => {
    if (axis === 'y') {
      const barH = bar.offsetHeight || 16;
      return item.offsetTop + (item.offsetHeight - barH) / 2;
    }
    const w = Math.min(28, Math.max(14, Math.round(item.offsetWidth * 0.5)));
    return item.offsetLeft + (item.offsetWidth - w) / 2;
  };

  const sync = () => {
    if (dragging) return;
    const act = node.querySelector(sel);
    if (!act || act.offsetParent === null) {
      bar.style.opacity = '0';
      return;
    }
    if (axis === 'y') {
      const y = posForItem(act);
      curPos = y;
      bar.style.transform = `translateY(${y}px)`;
    } else {
      const w = Math.min(28, Math.max(14, Math.round(act.offsetWidth * 0.5)));
      const x = posForItem(act);
      curPos = x;
      bar.style.width = `${w}px`;
      bar.style.transform = `translateX(${x}px)`;
    }
    bar.style.opacity = '1';
    if (!ready) {
      requestAnimationFrame(() => {
        bar.classList.add('ready');
        ready = true;
      });
    }
  };

  const onPointerDown = (e) => {
    if (e.button !== 0) return;
    const items = getItems();
    if (items.length < 2) return;
    e.preventDefault();
    e.stopPropagation();
    dragging = true;
    bar.classList.add('dragging');
    try { bar.setPointerCapture(e.pointerId); } catch {}
    const startPos = curPos;
    const startClient = axis === 'y' ? e.clientY : e.clientX;
    const positions = items.map(posForItem);
    const minPos = Math.min(...positions);
    const maxPos = Math.max(...positions);

    const onMove = (ev) => {
      const cur = axis === 'y' ? ev.clientY : ev.clientX;
      curPos = Math.min(maxPos, Math.max(minPos, startPos + (cur - startClient)));
      bar.style.transform = axis === 'y' ? `translateY(${curPos}px)` : `translateX(${curPos}px)`;
    };
    const onUp = (ev) => {
      bar.removeEventListener('pointermove', onMove);
      bar.removeEventListener('pointerup', onUp);
      bar.removeEventListener('pointercancel', onUp);
      try { bar.releasePointerCapture(ev.pointerId); } catch {}
      dragging = false;
      bar.classList.remove('dragging');
      const barSize = axis === 'y' ? (bar.offsetHeight || 16) : (bar.offsetWidth || 20);
      const barCenter = curPos + barSize / 2;
      let nearest = null;
      let bestDist = Infinity;
      for (const item of items) {
        const center = axis === 'y'
          ? item.offsetTop + item.offsetHeight / 2
          : item.offsetLeft + item.offsetWidth / 2;
        const dist = Math.abs(center - barCenter);
        if (dist < bestDist) {
          bestDist = dist;
          nearest = item;
        }
      }
      if (nearest && !nearest.matches(sel)) {
        nearest.click();
      }
      requestAnimationFrame(sync);
    };
    bar.addEventListener('pointermove', onMove);
    bar.addEventListener('pointerup', onUp);
    bar.addEventListener('pointercancel', onUp);
  };
  bar.addEventListener('pointerdown', onPointerDown);

  if (getComputedStyle(node).position === 'static') {
    node.style.position = 'relative';
  }
  node.appendChild(bar);
  requestAnimationFrame(sync);

  const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(sync) : null;
  if (ro) ro.observe(node);

  const mo =
    typeof MutationObserver !== 'undefined'
      ? new MutationObserver(() => requestAnimationFrame(sync))
      : null;
  if (mo) mo.observe(node, { attributes: true, subtree: true, attributeFilter: ['class'] });

  return {
    update(next) {
      parseOpts(next);
      requestAnimationFrame(sync);
    },
    destroy() {
      if (ro) ro.disconnect();
      if (mo) mo.disconnect();
      bar.remove();
    },
  };
}
