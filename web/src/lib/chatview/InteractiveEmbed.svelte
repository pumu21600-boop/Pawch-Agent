<script>
  import { createEventDispatcher, onDestroy, onMount } from 'svelte';
  import { highlightText } from '../md.js';

  export let kind = 'inline'; // 'inline' | 'file'
  export let code = '';
  export let src = '';
  export let path = '';
  export let title = '';
  export let lang = 'widget';
  export let closed = true;

  const dispatch = createEventDispatcher();
  const MAX_FILE_BYTES = 4 * 1024 * 1024; // 4MB 上限，防超大文件拖死渲染
  const DEFAULT_MAX_H = 560;
  const EXPANDED_MAX_H = 1200;
  const FULLPAGE_DEFAULT_H = 480;
  const FULLPAGE_EXPANDED_H = 800;
  const MIN_H = 48;

  const embedId = `pw-embed-${Math.random().toString(36).slice(2, 10)}`;

  let iframeEl = null;
  let viewMode = 'preview'; // 'preview' | 'source'
  let expanded = false;
  let reloadTick = 0;
  let frameHeight = 160;
  let copied = false;
  let copyTimer = 0;

  // 轻量持久化：按内容指纹/文件路径记住用户的「预览/源码」「展开/收起」及上次测量高度，
  // 避免重启或 reload 后状态丢失、也避免高度从 160px 跳变导致对话区滚动条往上抖一格。
  const PREFS_KEY = 'pawch.embedPrefs.v1';
  let activePrefKey = '';
  let prefHydratedKey = '';

  function hashStr(s) {
    let h = 2166136261;
    const str = String(s || '');
    for (let i = 0; i < str.length; i++) {
      h ^= str.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return (h >>> 0).toString(36);
  }

  function readAllPrefs() {
    try {
      const raw = localStorage.getItem(PREFS_KEY);
      if (!raw) return {};
      const parsed = JSON.parse(raw);
      return parsed && typeof parsed === 'object' ? parsed : {};
    } catch {
      return {};
    }
  }

  function savePref(patch) {
    if (!activePrefKey) return;
    try {
      const all = readAllPrefs();
      all[activePrefKey] = { ...(all[activePrefKey] || {}), ...patch, t: Date.now() };
      const keys = Object.keys(all);
      if (keys.length > 80) {
        keys
          .sort((a, b) => (all[a]?.t || 0) - (all[b]?.t || 0))
          .slice(0, keys.length - 80)
          .forEach((k) => delete all[k]);
      }
      localStorage.setItem(PREFS_KEY, JSON.stringify(all));
    } catch {
      // ignore quota/private mode errors
    }
  }

  $: activePrefKey =
    kind === 'file' && path
      ? `f:${path}`
      : code
        ? `i:${code.length}:${hashStr(code.slice(0, 2000))}`
        : '';

  $: if (activePrefKey && activePrefKey !== prefHydratedKey) {
    prefHydratedKey = activePrefKey;
    const p = readAllPrefs()[activePrefKey];
    if (p) {
      if (p.viewMode === 'source' || p.viewMode === 'preview') viewMode = p.viewMode;
      if (typeof p.expanded === 'boolean') expanded = p.expanded;
      if (Number.isFinite(p.height) && p.height >= MIN_H && p.height <= EXPANDED_MAX_H) {
        frameHeight = Math.ceil(p.height);
      }
    }
  }

  function setViewMode(next) {
    viewMode = next;
    savePref({ viewMode: next });
  }

  function toggleExpanded() {
    expanded = !expanded;
    savePref({ expanded });
  }

  // 文件模式加载状态
  let fileCode = '';
  let fileLoading = false;
  let fileError = '';
  let loadedSrc = '';

  function isFullpageHtml(raw) {
    const s = String(raw || '');
    if (!s) return false;
    return /\b(?:100vh|100dvh|h-screen|min-h-screen)\b|height\s*:\s*100%|position\s*:\s*fixed/i.test(s);
  }

  $: effectiveCode = kind === 'file' ? fileCode : code;
  $: isFullpage = isFullpageHtml(effectiveCode);
  $: displayTitle = title || (kind === 'file' && path ? path.split(/[\\/]/).pop() : '交互界面');
  $: maxH = expanded ? EXPANDED_MAX_H : DEFAULT_MAX_H;
  $: clampedHeight = isFullpage
    ? (expanded ? FULLPAGE_EXPANDED_H : FULLPAGE_DEFAULT_H)
    : Math.max(MIN_H, Math.min(maxH, frameHeight));

  async function loadFileHtml(url) {
    if (!url || kind !== 'file') return;
    if (loadedSrc === url && fileCode && !fileError) return;
    loadedSrc = url;
    fileLoading = true;
    fileError = '';
    try {
      const resp = await fetch(url, { credentials: 'same-origin' });
      if (!resp.ok) {
        throw new Error(`HTTP ${resp.status}`);
      }
      const lenHeader = Number(resp.headers.get('content-length') || 0);
      if (lenHeader > MAX_FILE_BYTES) {
        throw new Error('文件超过 4MB，请在右侧预览打开');
      }
      const text = await resp.text();
      if (text.length > MAX_FILE_BYTES) {
        throw new Error('文件超过 4MB，请在右侧预览打开');
      }
      if (loadedSrc === url) {
        fileCode = text;
      }
    } catch (e) {
      if (loadedSrc === url) {
        fileError = e?.message || '加载失败';
        fileCode = '';
      }
    } finally {
      if (loadedSrc === url) {
        fileLoading = false;
      }
    }
  }

  $: if (kind === 'file' && closed && src) {
    loadFileHtml(src);
  }

  function readHostTheme() {
    if (typeof document === 'undefined') {
      return { theme: 'dark', vars: {} };
    }
    const root = document.documentElement;
    const theme = root.getAttribute('data-theme') === 'light' ? 'light' : 'dark';
    const cs = getComputedStyle(root);
    const get = (name, fallback) => (cs.getPropertyValue(name) || '').trim() || fallback;
    const g0 = get('--g0', theme === 'light' ? '#f7f7f7' : '#1d1d1d');
    const g1 = get('--g1', theme === 'light' ? '#ffffff' : '#1b1b1b');
    const g2 = get('--g2', theme === 'light' ? '#f2f2f2' : '#262626');
    const g3 = get('--g3', theme === 'light' ? '#e6e6e6' : '#333333');
    const g4 = get('--g4', theme === 'light' ? '#d9d9d9' : '#454545');
    const g5 = get('--g5', theme === 'light' ? '#878787' : '#8a8a8a');
    const g6 = get('--g6', theme === 'light' ? '#565656' : '#b8b8b8');
    const g7 = get('--g7', theme === 'light' ? '#1a1a1a' : '#f3f3f3');
    const accent = get('--think-accent', theme === 'light' ? '#4a72c4' : '#7aa6ff');
    const ok = get('--tint-green-fg', theme === 'light' ? '#1e7a3f' : '#8fe3ae');
    const warn = get('--tint-yellow-fg', theme === 'light' ? '#8a6d1a' : '#facc15');
    const err = get('--tint-red-fg', theme === 'light' ? '#b3261e' : '#ff9b9b');
    const purple = get('--tint-purple-fg', theme === 'light' ? '#6d3fc0' : '#c4a7f0');
    const cyan = get('--tint-cyan-fg', theme === 'light' ? '#0e7490' : '#22d3ee');
    return {
      theme,
      vars: {
        '--background': g0,
        '--content': g1,
        '--card': g2,
        '--card-border': g3,
        '--border': g4,
        '--foreground': g7,
        '--muted-foreground': g5,
        '--placeholder': g5,
        '--code-foreground': g6,
        '--primary': accent,
        '--primary-foreground': theme === 'light' ? '#ffffff' : '#0f172a',
        '--secondary': g2,
        '--secondary-foreground': g7,
        '--accent': accent,
        '--link': accent,
        '--success': ok,
        '--warning': warn,
        '--error': err,
        '--chart-1': accent,
        '--chart-2': ok,
        '--chart-3': warn,
        '--chart-4': purple,
        '--chart-5': cyan,
        '--chart-6': err,
        '--g0': g0,
        '--g1': g1,
        '--g2': g2,
        '--g3': g3,
        '--g4': g4,
        '--g5': g5,
        '--g6': g6,
        '--g7': g7,
        '--think-accent': accent,
      },
    };
  }

  function themeVarsCss(vars) {
    return Object.entries(vars)
      .map(([k, v]) => `${k}:${v};`)
      .join('');
  }

  function buildSrcdoc(rawHtml) {
    const { theme, vars } = readHostTheme();
    const varsCss = themeVarsCss(vars);
    const cdnOrigins =
      'https://cdn.jsdelivr.net https://unpkg.com https://cdnjs.cloudflare.com https://esm.sh';
    const csp =
      `default-src 'none'; ` +
      `script-src 'unsafe-inline' ${cdnOrigins}; ` +
      `style-src 'unsafe-inline' ${cdnOrigins}; ` +
      `img-src data: blob: https:; ` +
      `font-src data: https:; ` +
      `media-src data: blob: https:; ` +
      `connect-src 'none';`;
    const bodyPad = isFullpageHtml(rawHtml) ? '0' : '12px 14px';
    const headTopInject =
      `<meta charset="utf-8">` +
      `<meta name="viewport" content="width=device-width,initial-scale=1">` +
      `<meta http-equiv="Content-Security-Policy" content="${csp}">` +
      `<style id="pawch-embed-base">` +
      `:root{color-scheme:${theme};${varsCss}}` +
      `*{box-sizing:border-box;}` +
      `html,body{margin:0;padding:0;background:transparent;color:var(--foreground);` +
      `font:13.5px/1.55 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;}` +
      `body{padding:${bodyPad};overflow-x:auto;}` +
      `button,input,select,textarea{font:inherit;color:inherit;}` +
      `</style>`;
    // 桥接脚本放在 </head> 前/<body> 末尾：避免出现在 <script type="importmap"> 之前
    // 导致部分 WebView2/Chromium 内核忽略 importmap。
    const bridgeScript =
      `<script>(function(){` +
      `var ID=${JSON.stringify(embedId)};` +
      `var lastH=0,timer=0;` +
      `function measure(){` +
      `var b=document.body,e=document.documentElement;` +
      `if(!b)return 0;` +
      `var r=b.getBoundingClientRect();` +
      `return Math.ceil(Math.max(b.scrollHeight,r.height,e?e.scrollHeight:0));` +
      `}` +
      `function send(){` +
      `timer=0;var h=measure();` +
      `if(h>0&&Math.abs(h-lastH)>=2){lastH=h;` +
      `try{parent.postMessage({type:'pawch-embed-resize',id:ID,height:h},'*');}catch(_){}` +
      `}}` +
      `function sched(){if(!timer)timer=setTimeout(send,30);}` +
      `window.addEventListener('DOMContentLoaded',function(){` +
      `sched();` +
      `if(window.ResizeObserver){var ro=new ResizeObserver(sched);ro.observe(document.body);}` +
      `if(window.MutationObserver){var mo=new MutationObserver(sched);mo.observe(document.body,{childList:true,subtree:true,attributes:true});}` +
      `});` +
      `window.addEventListener('load',function(){sched();setTimeout(send,120);});` +
      `window.addEventListener('message',function(ev){` +
      `var d=ev.data;if(!d||d.type!=='pawch-theme'||d.id!==ID)return;` +
      `var r=document.documentElement;` +
      `r.classList.toggle('light',d.theme==='light');` +
      `r.classList.toggle('dark',d.theme!=='light');` +
      `r.style.colorScheme=d.theme;` +
      `if(d.vars){Object.keys(d.vars).forEach(function(k){r.style.setProperty(k,d.vars[k]);});}` +
      `try{window.dispatchEvent(new Event('themechange'));}catch(_){}` +
      `sched();` +
      `});` +
      `})();<\/script>`;

    const content = String(rawHtml || '');
    if (/<head[\s>]/i.test(content)) {
      let out = content
        .replace(/<html(\b[^>]*)>/i, (_, attrs) => {
          if (/class=/i.test(attrs)) return `<html${attrs}>`;
          return `<html class="${theme}"${attrs}>`;
        })
        .replace(/<head(\b[^>]*)>/i, (m) => `${m}${headTopInject}`);
      if (/<\/body>/i.test(out)) {
        out = out.replace(/<\/body>/i, `${bridgeScript}</body>`);
      } else {
        out = `${out}${bridgeScript}`;
      }
      return out;
    }
    if (/<html[\s>]/i.test(content)) {
      const out = content.replace(/<html(\b[^>]*)>/i, (m) => `${m}<head>${headTopInject}</head>`);
      return /<\/body>/i.test(out) ? out.replace(/<\/body>/i, `${bridgeScript}</body>`) : `${out}${bridgeScript}`;
    }
    return `<!DOCTYPE html><html class="${theme}"><head>${headTopInject}</head><body>${content}${bridgeScript}</body></html>`;
  }

  $: srcdoc = closed && effectiveCode ? buildSrcdoc(effectiveCode) : '';

  function pushThemeToFrame() {
    if (!iframeEl || !iframeEl.contentWindow) return;
    const { theme, vars } = readHostTheme();
    try {
      iframeEl.contentWindow.postMessage({ type: 'pawch-theme', id: embedId, theme, vars }, '*');
    } catch {
      // ignore detached iframe
    }
  }

  function onMessage(ev) {
    if (isFullpage) return;
    if (!iframeEl || ev.source !== iframeEl.contentWindow) return;
    const d = ev.data;
    if (!d || d.type !== 'pawch-embed-resize' || d.id !== embedId) return;
    const h = Number(d.height);
    if (!Number.isFinite(h) || h <= 0) return;
    const next = Math.max(MIN_H, Math.min(EXPANDED_MAX_H, Math.ceil(h)));
    if (Math.abs(next - frameHeight) >= 2) {
      frameHeight = next;
      savePref({ height: next });
    }
  }

  let themeObserver = null;
  onMount(() => {
    window.addEventListener('message', onMessage);
    if (typeof MutationObserver !== 'undefined') {
      themeObserver = new MutationObserver(() => pushThemeToFrame());
      themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ['data-theme', 'class', 'style'],
      });
    }
  });

  onDestroy(() => {
    if (typeof window !== 'undefined') {
      window.removeEventListener('message', onMessage);
    }
    if (themeObserver) themeObserver.disconnect();
    if (copyTimer) clearTimeout(copyTimer);
  });

  async function copySource() {
    const txt = effectiveCode || '';
    if (!txt) return;
    let ok = false;
    try {
      await navigator.clipboard.writeText(txt);
      ok = true;
    } catch {
      try {
        const ta = document.createElement('textarea');
        ta.value = txt;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        ok = document.execCommand('copy');
        ta.remove();
      } catch {
        ok = false;
      }
    }
    copied = ok;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => (copied = false), 1400);
  }

  function reloadFrame() {
    if (kind === 'file' && src) {
      loadedSrc = '';
      loadFileHtml(src);
    }
    reloadTick += 1;
  }
</script>

<div class="md-embed" class:is-streaming={!closed} on:click|stopPropagation>
  <div class="md-embed-head">
    <div class="md-embed-title-wrap">
      <svg class="md-embed-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <rect x="3" y="4" width="18" height="16" rx="2.5"></rect>
        <path d="M3 9h18"></path>
        <path d="m9 14 2 2-2 2"></path>
        <path d="M13 18h3"></path>
      </svg>
      <span class="md-embed-title" title={displayTitle}>{displayTitle}</span>
      {#if !closed}
        <span class="md-embed-badge">生成中…</span>
      {/if}
    </div>
    <div class="md-embed-actions">
      {#if closed && effectiveCode}
        <button
          class="md-embed-btn"
          class:active={viewMode === 'preview'}
          type="button"
          on:click={() => setViewMode('preview')}
        >预览</button>
        <button
          class="md-embed-btn"
          class:active={viewMode === 'source'}
          type="button"
          on:click={() => setViewMode('source')}
        >源码</button>
        {#if viewMode === 'preview'}
          <button
            class="md-embed-btn"
            type="button"
            title="重新运行"
            on:click={reloadFrame}
          >刷新</button>
          <button
            class="md-embed-btn"
            type="button"
            title={expanded ? '收起高度' : '展开高度'}
            on:click={toggleExpanded}
          >{expanded ? '收起' : '展开'}</button>
        {/if}
        {#if kind === 'file' && path}
          <button
            class="md-embed-btn"
            type="button"
            title="在右侧预览打开"
            on:click={() => dispatch('openpreview', path)}
          >打开</button>
        {/if}
        <button
          class="md-embed-btn"
          type="button"
          title="复制源码"
          on:click={copySource}
        >{copied ? '已复制' : '复制'}</button>
      {/if}
    </div>
  </div>

  {#if !closed}
    <div class="md-embed-state">
      <span class="md-embed-spinner" aria-hidden="true"></span>
      <span>正在生成交互界面…</span>
    </div>
  {:else if fileLoading}
    <div class="md-embed-state">
      <span class="md-embed-spinner" aria-hidden="true"></span>
      <span>加载中…</span>
    </div>
  {:else if fileError}
    <div class="md-embed-state md-embed-err">加载失败：{fileError}</div>
  {:else if viewMode === 'source'}
    <pre class="md-pre md-embed-src"><code>{@html highlightText(effectiveCode, 'html')}</code></pre>
  {:else if srcdoc}
    <div class="md-embed-body">
      {#key reloadTick}
        <iframe
          bind:this={iframeEl}
          class="md-embed-frame"
          title={displayTitle}
          sandbox="allow-scripts"
          referrerpolicy="no-referrer"
          {srcdoc}
          style="height:{clampedHeight}px"
          on:load={pushThemeToFrame}
        ></iframe>
      {/key}
    </div>
  {/if}
</div>

<style>
  .md-embed {
    margin: 10px 0;
    border-radius: 10px;
    overflow: hidden;
    background: transparent;
    width: 100%;
    max-width: 100%;
    box-sizing: border-box;
  }

  .md-embed-head {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 32px;
    padding: 4px 10px;
    background: transparent;
  }

  .md-embed-head::after {
    content: '';
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 0;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }

  .md-embed-title-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    flex: 1 1 auto;
  }

  .md-embed-ico {
    width: 13px;
    height: 13px;
    flex: none;
    color: var(--think-accent);
    opacity: 0.9;
  }

  .md-embed-title {
    font-size: 12px;
    font-weight: 500;
    color: var(--g6);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .md-embed-badge {
    font-size: 11px;
    color: var(--think-accent);
    flex: none;
  }

  .md-embed-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
  }

  .md-embed-btn {
    border: 0;
    background: transparent;
    color: var(--g5);
    font-size: 11.5px;
    line-height: 1;
    padding: 4px 6px;
    border-radius: 5px;
    cursor: pointer;
    transition: color 0.12s ease;
  }

  .md-embed-btn:hover {
    color: var(--g7);
    background: transparent;
  }

  .md-embed-btn:active,
  .md-embed-btn:focus,
  .md-embed-btn:focus-visible {
    background: transparent;
    outline: none;
  }

  .md-embed-btn.active {
    color: var(--think-accent);
    background: transparent;
  }

  .md-embed-body {
    width: 100%;
    overflow: hidden;
    background: transparent;
  }

  .md-embed-frame {
    display: block;
    width: 100%;
    border: 0;
    background: transparent;
    transition: height 0.12s ease;
  }

  .md-embed-state {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 16px 14px;
    font-size: 12.5px;
    color: var(--g5);
  }

  .md-embed-err {
    color: var(--tint-red-fg);
  }

  .md-embed-spinner {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 1.5px solid var(--g4);
    border-top-color: var(--think-accent);
    animation: pawch-embed-spin 0.8s linear infinite;
    flex: none;
  }

  @keyframes pawch-embed-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .md-embed-src {
    margin: 0;
    padding: 10px 12px;
    max-height: 420px;
    overflow-y: auto;
    overflow-x: hidden;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    word-break: break-word;
    font-size: 12px;
    line-height: 1.5;
    background: transparent;
    width: 100%;
    box-sizing: border-box;
  }

  .md-embed-src code {
    white-space: inherit;
    overflow-wrap: inherit;
    word-break: inherit;
  }
</style>
