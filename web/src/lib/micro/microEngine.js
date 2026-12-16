import {
  parseCssColor,
  parsedToHex,
  rgbToHex,
  hexWithAlpha,
  gradientFirstColor,
  rebuildGradient,
  resolveCssVars,
  findBgSource,
  structuralSelector,
  pathOf,
  findByPath,
  makeUid,
  ELEMENT_ALIASES,
  microCss,
  parseInsetRing,
} from '../dom.js';

export const GENERIC_CLASSES = new Set([
  'active', 'on', 'sel', 'expanded', 'open', 'haskey', 'danger', 'primary', 'ghost', 'stop',
  'running', 'fail', 'ok', 'dim', 'err', 'warn', 'crit', 'archived', 'pinned', 'empty', 'more',
  'group-head', 'wp-pick', 'css-injector', 'micro-readonly', 'content', 'user', 'assistant',
  'boxed', 'left', 'right', 'center', 'small', 'large', 'selected', 'checked', 'risk-0', 'risk-1', 'risk-2',
  'md-hr', 'md-img',
  'card', 'row', 'bar', 'empty', 'status', 'list', 'toolbar', 'meta', 'time', 'events',
  'screen', 'legend', 'count', 'crumb', 'stats', 'stat', 'table', 'offset', 'badge',
  'sum', 'pair', 'folded', 'msg', 'spin', 'picker', 'dir', 'file', 'cur', 'sep', 'nm',
  'arw', 'fico', 'dim', 'strong', 'loading', 'booting', 'slice', 'track', 'dc-v', 'dc-k',
  'sk', 'sv', 'mv',
  'trace-wrap', 'trace-head', 'trace-refresh', 'trace-empty', 'trace-note', 'task', 'task-head',
  'idx', 'caret', 'scope', 'stale', 'events', 'ev', 'offset', 'badge', 'sum', 'pair', 'folded',
]);

// 微调面板的十六进制输入：大小写都收，3 位缩写失焦补全
export function normalizeHex(v) {
  let s = String(v || '').trim().toLowerCase();
  if (s.startsWith('#')) s = s.slice(1);
  if (/^[0-9a-f]{3}$/.test(s)) s = s.split('').map((c) => c + c).join('');
  return /^[0-9a-f]{6}$/.test(s) ? '#' + s : '';
}

export function isStableMicroSelector(sel) {
  return !!sel && !/^[a-z]/i.test(sel) && !sel.includes('>');
}

export function microRuleSaveKey(key, state) {
  const baseKey = String(key || '').replace(/ ::hover$/, '');
  return state === 'hover' ? `${baseKey} ::hover` : baseKey;
}

export function collectFrameMicroRules(microTweaks) {
  const frames = {};
  for (const [k, t] of Object.entries(microTweaks || {})) {
    if (!k.startsWith('frame:') || !t) continue;
    const bar = k.indexOf('|');
    if (bar < 0) continue;
    const path = k.slice(6, bar);
    if (!path) continue;
    (frames[path] ||= {})[k] = t;
  }
  return frames;
}

export function clearMicroInline(el) {
  if (!el || !el.style) return;
  for (const k of [
    'color', 'backgroundColor', 'backgroundImage', 'borderRadius',
    'backdropFilter', 'fontSize', 'borderWidth', 'borderColor', 'borderStyle', 'boxShadow',
  ]) {
    el.style[k] = '';
  }
}

export function autoClassTarget(el) {
  const raw = typeof el?.className === 'string' ? el.className : '';
  const all = raw
    .split(/\s+/)
    .filter((c) => c && !/^s-[A-Za-z0-9_-]+$/.test(c) && !/^svelte-[A-Za-z0-9_-]+$/i.test(c));
  const anchors = all.filter((c) => !GENERIC_CLASSES.has(c));
  if (!anchors.length) return null;
  const anchor = anchors.find((c) => c.includes('-')) || anchors[0];
  const qualifiers = all.filter((c) => c !== anchor);
  const esc = (c) => (typeof CSS !== 'undefined' && CSS.escape ? CSS.escape(c) : c);
  return { name: anchor, sel: `.${esc(anchor)}${qualifiers.map((c) => `.${esc(c)}`).join('')}`, el };
}

export function createMicroEngine({
  getState,
  setMicroPanel,
  setMicroTweaks,
  setSettingsMsg,
  toast,
  persistMicroTweaks,
  applyCustomCss,
}) {
  let gxStampObs = null;
  let gxStampRaf = 0;
  const microFramesBound = new Set();

  function stampMicroUids() {
    const { microTweaks } = getState();
    for (const t of Object.values(microTweaks || {})) {
      if (!t || !t.uid || !t.path) continue;
      if (document.querySelector(`[data-mt="${t.uid}"]`)) continue;
      const el = findByPath(t.path);
      if (!el) continue;
      try {
        if (!t.sel || el.matches(t.sel)) el.setAttribute('data-mt', t.uid);
      } catch (e) {}
    }
  }

  function unstampAll() {
    for (const el of document.querySelectorAll('#app [data-mt]')) el.removeAttribute('data-mt');
  }

  function syncGalaxyMicroStamps(on) {
    if (on && !gxStampObs && typeof MutationObserver !== 'undefined') {
      stampMicroUids();
      gxStampObs = new MutationObserver(() => {
        if (gxStampRaf) return;
        gxStampRaf = requestAnimationFrame(() => {
          gxStampRaf = 0;
          stampMicroUids();
        });
      });
      gxStampObs.observe(document.body, { childList: true, subtree: true });
    } else if (!on) {
      gxStampObs?.disconnect();
      gxStampObs = null;
      if (gxStampRaf) {
        cancelAnimationFrame(gxStampRaf);
        gxStampRaf = 0;
      }
    }
  }

  function paintsBg(el) {
    const c = parseCssColor(getComputedStyle(el).backgroundColor);
    if (c && c.a > 0.05) return true;
    const src = findBgSource(el);
    return !!src && src.kind === 'image';
  }

  function findBgHost(el) {
    let cur = el.parentElement;
    while (cur && cur.id !== 'app') {
      if (paintsBg(cur)) {
        for (const a of ELEMENT_ALIASES) {
          try {
            if (cur.matches(a.sel)) return { name: a.name, sel: a.sel, el: cur };
          } catch (e) {}
        }
        const cls = (typeof cur.className === 'string' ? cur.className : '')
          .split(/\s+/)
          .filter((c) => c && !/^s-/.test(c) && !/^svelte-/i.test(c) && !GENERIC_CLASSES.has(c));
        if (cls.length) {
          const anchor = cls.find((c) => c.includes('-')) || cls[0];
          return { name: anchor, sel: `.${CSS.escape(anchor)}`, el: cur };
        }
        return { name: '', sel: structuralSelector(cur), el: cur };
      }
      cur = cur.parentElement;
    }
    return null;
  }

  function openMicroPanel(x, y, name, sel, el, keyOverride) {
    try {
      openMicroPanelInner(x, y, name, sel, el, keyOverride);
    } catch (err) {
      console.error('[micro]', err);
      toast(`微调面板打开失败：${(err && err.message) || err}`);
    }
  }

  function openMicroPanelInner(x, y, name, sel, el, keyOverride) {
    const { microTweaks } = getState();
    const cs = getComputedStyle(el);
    const key = keyOverride || name || sel;
    const saved = microTweaks[key] || (keyOverride ? null : Object.values(microTweaks).find((t) => t && t.sel === sel)) || null;
    const numOf = (v, fallback) => {
      const n = parseFloat(v);
      return Number.isFinite(n) ? n : fallback;
    };
    const blurNow = (() => {
      const m = String(cs.backdropFilter || '').match(/blur\(([\d.]+)px\)/);
      return m ? parseFloat(m[1]) : 0;
    })();
    const bgParsed = parseCssColor(cs.backgroundColor);
    const bgSrc = findBgSource(el);
    let bgNow = rgbToHex(cs.backgroundColor);
    let bgAlphaPct = bgParsed ? Math.round(bgParsed.a * 100) : 0;
    let bgGradient = null;
    if (bgSrc && bgSrc.kind === 'image') {
      const resolved = resolveCssVars(bgSrc.text, (n) => cs.getPropertyValue(n));
      const first = gradientFirstColor(resolved);
      if (first) {
        bgGradient = resolved;
        bgNow = parsedToHex(first);
        bgAlphaPct = Math.round(first.a * 100);
      }
    }
    const savedBgValid = saved && saved.bg != null && (!bgGradient || !!saved.bgImage);
    const liveRing = parseInsetRing(cs.boxShadow);
    const liveBorderW = Math.round(parseFloat(cs.borderTopWidth) || 0);
    const ringEl = saved?.border == null && (saved?.ring != null || (liveBorderW === 0 && !!liveRing));
    const borderNow = saved?.ring != null
      ? Math.round(parseFloat(saved.ring) || 0)
      : ringEl && liveRing
        ? liveRing.width
        : liveBorderW;
    const borderColorNow =
      saved?.ringColor ||
      saved?.borderColor ||
      (ringEl && liveRing ? rgbToHex(liveRing.color) : rgbToHex(cs.borderTopColor)) ||
      '#000000';
    setMicroPanel({
      x: Math.max(8, Math.min(x, window.innerWidth - 300)),
      y: Math.max(8, Math.min(y, window.innerHeight - 340)),
      key,
      name: name || '未登记元素',
      sel,
      el,
      color: saved?.color || rgbToHex(cs.color) || '#000000',
      bg: savedBgValid ? saved.bg : bgNow || '#000000',
      bgTransparent: !savedBgValid && !bgGradient && (!bgParsed || bgParsed.a === 0),
      bgDirty: false,
      colorDirty: false,
      radiusDirty: false,
      blurDirty: false,
      fontSizeDirty: false,
      bgOpacity: savedBgValid && saved.bgOpacity != null ? saved.bgOpacity : bgAlphaPct,
      bgGradient: bgGradient || null,
      radius: numOf(saved?.radius, Math.round(parseFloat(cs.borderTopLeftRadius) || 0)),
      border: numOf(saved?.border, borderNow),
      borderColor: borderColorNow,
      borderDirty: false,
      borderColorDirty: false,
      ringEl,
      ringOthers: ringEl && liveRing ? liveRing.others : [],
      blur: numOf(saved?.blur, blurNow),
      fontSize: numOf(saved?.fontSize, Math.round(parseFloat(cs.fontSize) || 14)),
      bgHost: !paintsBg(el) ? findBgHost(el) : null,
      state: / ::hover$/.test(key) ? 'hover' : 'normal',
      scope: / ::hover$/.test(key)
        ? 'all'
        : saved && saved.uid && el.getAttribute && el.getAttribute('data-mt') === saved.uid
          ? 'only'
          : 'all',
    });
  }

  function onMicroContext(e) {
    const { editMode } = getState();
    if (!editMode) return;
    if (e.target.closest && e.target.closest('.micro-panel')) return;
    e.stopPropagation();
    let target = e.target;
    if (target && target.nodeType !== 1) target = target.parentElement;
    if (target && target.closest) {
      const svgHit = target.closest('svg');
      if (svgHit && svgHit.closest('button')) target = svgHit.closest('button');
      else if (target instanceof SVGElement) target = target.closest('button') || target.parentElement || target;
    }
    if (!target || !target.closest) return;
    const cands = [];
    for (const a of ELEMENT_ALIASES) {
      const el = target.closest(a.sel);
      if (!el) continue;
      let depth = 0;
      let cur = target;
      while (cur && cur !== el) {
        cur = cur.parentElement;
        depth++;
      }
      if (a.pick === 'self' && depth > 0) continue;
      if (typeof a.pick === 'string' && a.pick !== 'self') {
        const inner = target.closest(a.pick);
        if (inner && el.contains(inner)) {
          let d2 = 0;
          let c2 = target;
          while (c2 && c2 !== inner) {
            c2 = c2.parentElement;
            d2++;
          }
          cands.push({ alias: { sel: a.pick, name: `${a.name} · 子项` }, el: inner, depth: d2 });
          continue;
        }
      }
      cands.push({ alias: a, el, depth });
    }
    cands.sort((x, y) => x.depth - y.depth);
    e.preventDefault();
    const auto0 = autoClassTarget(target);
    if (auto0) {
      openMicroPanel(e.clientX, e.clientY, auto0.name, auto0.sel, auto0.el);
      return;
    }
    if (cands.length && cands[0].depth <= 3) {
      const win = cands[0];
      openMicroPanel(e.clientX, e.clientY, win.alias.name, win.alias.sel, win.el);
      return;
    }
    const relaxed = [];
    for (const a of ELEMENT_ALIASES) {
      const el = target.closest(a.sel);
      if (!el) continue;
      let depth = 0;
      let cur = target;
      while (cur && cur !== el) {
        cur = cur.parentElement;
        depth++;
      }
      relaxed.push({ alias: a, el, depth });
    }
    relaxed.sort((x, y) => x.depth - y.depth);
    if (relaxed.length) {
      const win = relaxed[0];
      openMicroPanel(e.clientX, e.clientY, win.alias.name, win.alias.sel, win.el);
      return;
    }
    openMicroPanel(e.clientX, e.clientY, '', structuralSelector(target), target);
  }

  function setMicroState(st) {
    const { microPanel: p } = getState();
    if (!p) return;
    if ((st === 'hover') === (p.state === 'hover')) return;
    clearMicroInline(p.el);
    openMicroPanel(p.x, p.y, p.name, p.sel, p.el, microRuleSaveKey(p.key, st));
  }

  function useBgHost() {
    const { microPanel: p } = getState();
    if (!p || !p.bgHost) return;
    const h = p.bgHost;
    clearMicroInline(p.el);
    openMicroPanel(p.x, p.y, h.name || '上级元素', h.sel, h.el);
  }

  function microPreview(prop, value) {
    const { microPanel } = getState();
    if (!microPanel) return;
    const dirtyKey = {
      bg: 'bgDirty',
      bgOpacity: 'bgDirty',
      color: 'colorDirty',
      radius: 'radiusDirty',
      blur: 'blurDirty',
      fontSize: 'fontSizeDirty',
      border: 'borderDirty',
      borderColor: 'borderColorDirty',
    }[prop];
    const next = {
      ...microPanel,
      [prop]: value,
      ...(dirtyKey ? { [dirtyKey]: true, ...(prop === 'bg' || prop === 'bgOpacity' ? { bgTransparent: false } : {}) } : {}),
    };
    setMicroPanel(next);
    try {
      window.dispatchEvent(new CustomEvent('micro-preview', { detail: { sel: next.sel } }));
    } catch (e) {}
    const el = next.el;
    if (!el || !el.isConnected) return;
    if (prop === 'border') {
      if (next.ringEl) {
        const layers = [...(next.ringOthers || [])];
        if (value > 0) layers.push(`inset 0px 0px 0px ${value}px ${next.borderColor}`);
        el.style.boxShadow = layers.length ? layers.join(', ') : 'none';
        return;
      }
      el.style.borderStyle = 'solid';
      el.style.borderWidth = `${value}px`;
      return;
    }
    if (prop === 'borderColor') {
      if (next.ringEl) {
        const layers = [...(next.ringOthers || [])];
        if (next.border > 0) layers.push(`inset 0px 0px 0px ${next.border}px ${value}`);
        el.style.boxShadow = layers.length ? layers.join(', ') : 'none';
        return;
      }
      el.style.borderStyle = 'solid';
      el.style.borderColor = value;
      return;
    }
    if (prop === 'bg' || prop === 'bgOpacity') {
      if (next.bgGradient) {
        el.style.backgroundImage = rebuildGradient(next.bgGradient, next.bg, next.bgOpacity);
        return;
      }
      if (next.bgTransparent) return;
      el.style.backgroundColor = hexWithAlpha(next.bg, next.bgOpacity);
      return;
    }
    if (prop === 'blur') {
      el.style.backdropFilter = value > 0 ? `blur(${value}px)` : 'none';
      return;
    }
    if (prop === 'color') {
      el.style.color = value;
      return;
    }
    el.style[prop === 'radius' ? 'borderRadius' : 'fontSize'] = `${value}px`;
  }

  function microHexInput(prop, e) {
    const raw = String(e.target.value || '').trim();
    const body = raw.startsWith('#') ? raw.slice(1) : raw;
    if (body.length !== 6) return;
    const v = normalizeHex(raw);
    if (v) microPreview(prop, v);
  }

  function microHexBlur(prop, e) {
    const { microPanel } = getState();
    const v = normalizeHex(e.target.value);
    if (v) {
      microPreview(prop, v);
      e.target.value = v;
    } else if (microPanel) {
      e.target.value = microPanel[prop] || '#000000';
    }
  }

  function applyMicro() {
    const { microPanel: p, microTweaks } = getState();
    if (!p) return;
    const panelEl = document.querySelector('.micro-panel');
    const val = (name) => (panelEl ? panelEl.querySelector(`[data-m="${name}"]`)?.value : undefined);
    const num = (name) => {
      const v = val(name);
      return v == null || v === '' ? undefined : +v;
    };
    const color = val('color') ?? p.color;
    const bg = val('bg') ?? p.bg;
    const bgOpacity = num('bgOpacity') ?? p.bgOpacity;
    const blurN = num('blur') ?? p.blur;
    const radiusN = num('radius') ?? p.radius;
    const fontSizeN = num('fontSize') ?? p.fontSize;
    const isHover = p.state === 'hover';
    const saveKey = microRuleSaveKey(p.key, p.state);
    const prev = microTweaks[saveKey] && typeof microTweaks[saveKey] === 'object' ? microTweaks[saveKey] : {};
    const entry = isHover ? { sel: p.sel + ':hover', name: p.name } : { sel: p.sel, name: p.name };
    if (p.colorDirty) entry.color = color;
    else if (prev.color) entry.color = prev.color;
    if (p.bgTransparent) {
      if (prev.bg) {
        entry.bg = prev.bg;
        if (prev.bgOpacity != null) entry.bgOpacity = prev.bgOpacity;
        if (prev.bgImage) entry.bgImage = prev.bgImage;
      }
    } else if (p.bgDirty) {
      entry.bg = bg;
      entry.bgOpacity = bgOpacity;
      if (p.bgGradient) entry.bgImage = rebuildGradient(p.bgGradient, bg, bgOpacity);
    } else if (prev.bg) {
      entry.bg = prev.bg;
      if (prev.bgOpacity != null) entry.bgOpacity = prev.bgOpacity;
      if (prev.bgImage) entry.bgImage = prev.bgImage;
    }
    if (p.radiusDirty) entry.radius = `${radiusN}px`;
    else if (prev.radius) entry.radius = prev.radius;
    const borderN = num('border') ?? p.border;
    const borderColorV = val('borderColor') ?? p.borderColor;
    if (p.ringEl) {
      if (p.borderDirty) entry.ring = `${borderN}px`;
      else if (prev.ring) entry.ring = prev.ring;
      if (p.borderColorDirty) entry.ringColor = borderColorV;
      else if (prev.ringColor) entry.ringColor = prev.ringColor;
    } else {
      if (p.borderDirty) entry.border = `${borderN}px`;
      else if (prev.border) entry.border = prev.border;
      if (p.borderColorDirty) entry.borderColor = borderColorV;
      else if (prev.borderColor) entry.borderColor = prev.borderColor;
    }
    const bgEffOpaque = p.bgTransparent
      ? false
      : p.bgDirty
        ? (bgOpacity ?? 100) >= 85
        : prev.bg
          ? (prev.bgOpacity ?? 100) >= 85
          : (p.bgOpacity ?? 100) >= 85;
    if (p.blurDirty && !((parseInt(blurN, 10) || 0) > 0 && bgEffOpaque)) entry.blur = blurN;
    else if (prev.blur != null && !(bgEffOpaque && (parseInt(prev.blur, 10) || 0) > 0)) entry.blur = prev.blur;
    if (p.fontSizeDirty) entry.fontSize = `${fontSizeN}px`;
    else if (prev.fontSize) entry.fontSize = prev.fontSize;
    const wantAll = isHover ? true : p.scope === 'all';
    const selStable = isStableMicroSelector(p.sel);
    if (isHover && !selStable) {
      clearMicroInline(p.el);
      setMicroPanel(null);
      toast('这个元素没有稳定类名：悬停态无法可靠匹配，已取消');
      return;
    }
    const useAll = wantAll && selStable;
    if (!isHover && useAll) {
      if (prev.uid) {
        const old = document.querySelector(`[data-mt="${prev.uid}"]`);
        if (old) old.removeAttribute('data-mt');
      }
    } else if (!isHover) {
      const pathNow = pathOf(p.el);
      entry.uid = prev.uid && prev.path === pathNow ? prev.uid : makeUid();
      entry.path = pathNow;
      try {
        p.el.setAttribute('data-mt', entry.uid);
      } catch (e) {}
    }
    clearMicroInline(p.el);
    const cur = { ...microTweaks };
    cur[saveKey] = entry;
    setMicroTweaks(cur);
    persistMicroTweaks();
    applyCustomCss();
    setMicroPanel(null);
    if (!isHover && p.scope === 'all' && !selStable) toast('这个元素没有稳定类名：同类无法可靠命中，已只作用于这一个元素');
  }

  function resetMicro() {
    const { microPanel: p, microTweaks } = getState();
    if (!p) return;
    clearMicroInline(p.el);
    const saveKey = microRuleSaveKey(p.key, p.state);
    const prevUid = microTweaks[saveKey] && microTweaks[saveKey].uid;
    if (prevUid) {
      const stamped = document.querySelector(`[data-mt="${prevUid}"]`);
      if (stamped) stamped.removeAttribute('data-mt');
    }
    const cur = { ...microTweaks };
    delete cur[saveKey];
    setMicroTweaks(cur);
    persistMicroTweaks();
    applyCustomCss();
    setMicroPanel(null);
  }

  function clearAllMicro() {
    setMicroTweaks({});
    persistMicroTweaks();
    unstampAll();
    applyCustomCss();
    setSettingsMsg('已清空全部微调规则');
  }

  function cancelMicro() {
    const { microPanel } = getState();
    if (!microPanel) return;
    clearMicroInline(microPanel.el);
    setMicroPanel(null);
  }

  function frameKeyOf(doc) {
    const fr = [...document.querySelectorAll('iframe')].find((f) => {
      try {
        return f.contentDocument === doc;
      } catch (e) {
        return false;
      }
    });
    if (!fr) return null;
    try {
      return `frame:${new URL(fr.src).pathname}|`;
    } catch (e) {
      return null;
    }
  }

  function onMicroFrameContext(e) {
    const { editMode } = getState();
    if (!editMode) return;
    if (e.target.closest && e.target.closest('.micro-panel')) return;
    const prefix = frameKeyOf(e.target.ownerDocument);
    if (!prefix) return;
    e.preventDefault();
    let target = e.target;
    if (target && target.nodeType !== 1) target = target.parentElement;
    if (target && target.closest) {
      const svgHit = target.closest('svg');
      if (svgHit && svgHit.closest('button')) target = svgHit.closest('button');
      else if (target instanceof SVGElement) target = target.closest('button') || target.parentElement || target;
    }
    if (!target || !target.closest) return;
    for (const a of ELEMENT_ALIASES) {
      const el = target.closest(a.sel);
      if (el) {
        openMicroPanel(e.clientX, e.clientY, a.name, a.sel, el, prefix + a.name);
        return;
      }
    }
    const auto = autoClassTarget(target);
    if (auto) {
      openMicroPanel(e.clientX, e.clientY, auto.name, auto.sel, auto.el, prefix + auto.name);
      return;
    }
    openMicroPanel(e.clientX, e.clientY, '元素', structuralSelector(target), target, `${prefix}元素`);
  }

  function bindMicroFrames() {
    for (const f of document.querySelectorAll('iframe')) {
      let doc = null;
      try {
        doc = f.contentDocument;
      } catch (e) {
        continue;
      }
      if (!doc || microFramesBound.has(doc)) continue;
      try {
        doc.addEventListener('contextmenu', onMicroFrameContext);
        microFramesBound.add(doc);
        let hs = doc.getElementById('pawch-micro-hover');
        if (!hs) {
          hs = doc.createElement('style');
          hs.id = 'pawch-micro-hover';
          hs.textContent = '*:hover { outline: 1px dashed rgba(128,151,196,.55); outline-offset: -1px; }';
          (doc.head || doc.documentElement).appendChild(hs);
        }
      } catch (e) {}
    }
  }

  function applyFrameMicro() {
    const { microTweaks } = getState();
    const frames = collectFrameMicroRules(microTweaks);
    for (const f of document.querySelectorAll('iframe')) {
      let doc = null;
      try {
        doc = f.contentDocument;
      } catch (e) {
        continue;
      }
      if (!doc) continue;
      let path = null;
      try {
        path = new URL(f.src).pathname;
      } catch (e) {}
      const rules = path && frames[path];
      const old = doc.getElementById('pawch-micro-frame');
      if (!rules) {
        if (old) old.remove();
        continue;
      }
      const cssText = microCss(rules, true);
      if (old) old.textContent = cssText;
      else {
        const st = doc.createElement('style');
        st.id = 'pawch-micro-frame';
        st.textContent = cssText;
        (doc.head || doc.documentElement).appendChild(st);
      }
      for (const t of Object.values(rules)) {
        if (t.uid && t.path) {
          try {
            const el = findByPath(t.path, doc.documentElement);
            if (el) el.setAttribute('data-mt', t.uid);
          } catch (e) {}
        }
      }
    }
  }

  return {
    microFramesBound,
    stampMicroUids,
    unstampAll,
    syncGalaxyMicroStamps,
    onMicroContext,
    openMicroPanel,
    setMicroState,
    useBgHost,
    microPreview,
    microHexInput,
    microHexBlur,
    applyMicro,
    resetMicro,
    clearAllMicro,
    cancelMicro,
    bindMicroFrames,
    applyFrameMicro,
  };
}
