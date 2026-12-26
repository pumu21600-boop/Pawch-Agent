<script>
  // 项目文件面板（2026-12-05 从 plugins/board 的 iframe 页迁成宿主 Svelte 组件）。
  // 工作区文件树：文件夹按需展开一层、面包屑可点、单击选中、双击预览、右键复制/插入。
  // 数据直接取 /api/workspace/dir 与 /api/workspace/files（宿主同源，不再走桥）。
  import { onMount } from 'svelte';
  import { apiGet } from '../api';
  import { fileTypeIconSvg } from '../fileIcons.js';
  import { scrollFade } from '../scrollFade.js';

  export let workspace = '';
  export let onPreview = async () => {};
  export let onCopy = async () => {};
  export let onInsert = async () => {};

  let root = ''; // 当前浏览根（工作区相对路径，'' = 工作区根；额外根是绝对路径）
  let expanded = new Set();
  let childCache = new Map(); // 目录 → { dirs, files, extra_roots, truncated } | 'loading'
  let flat = []; // 平铺清单（过滤用）
  let flatSizes = {}; // 相对/绝对路径 → 字节数（由 /api/workspace/files 同步填充）
  let filter = '';
  let selection = '';
  let statusMsg = '';
  let statusErr = false;
  let menu = null; // { x, y, path }
  let booted = false;
  let lastWs = null;
  let loadSeq = 0;

  function absPath(rel) {
    if (/^[a-zA-Z]:[\\/]/.test(String(rel)) || String(rel).startsWith('\\\\')) return rel;
    if (!workspace) return rel;
    const sep = workspace.includes('\\') ? '\\' : '/';
    return workspace.replace(/[\\/]+$/, '') + sep + String(rel).replace(/\//g, sep);
  }
  function nameOf(rel) {
    const i = String(rel).lastIndexOf('/');
    return i < 0 ? rel : String(rel).slice(i + 1);
  }
  function setStatus(msg, isErr = false) {
    statusMsg = msg || '';
    statusErr = !!isErr;
  }

  // —— 面包屑：选中文件时跟着文件走；文件夹段点进浏览根，文件名段点了预览 ——
  function buildCrumbFor(ws, sel, rt) {
    const sep = workspace.includes('\\') ? '\\' : '/';
    const wsNorm = String(workspace || '').replace(/[\\/]+$/, '');
    const wsParts = wsNorm.split(/[\\/]+/).filter(Boolean);
    const isFile = !!sel;
    const focusRaw = String(sel || rt || '');
    const isAbs = /^[a-zA-Z]:[\\/]/.test(focusRaw) || focusRaw.startsWith('\\\\');
    const focusParts = !isAbs && focusRaw ? focusRaw.split('/').filter(Boolean) : [];
    const folderParts = isFile && !isAbs ? focusParts.slice(0, -1) : focusParts;
    const fileName = isFile ? (isAbs ? focusRaw.split(/[\\/]+/).filter(Boolean).pop() : focusParts[focusParts.length - 1]) : '';
    const out = [];
    wsParts.forEach((seg, i) => {
      out.push({
        type: 'ws',
        label: seg,
        value: i,
        title: wsParts.slice(0, i + 1).join(sep),
        cur: i === wsParts.length - 1 && !folderParts.length && !isFile && !isAbs,
      });
    });
    if (isAbs) out.push({ type: 'abs', label: isFile ? fileName : focusRaw, title: focusRaw, cur: true });
    folderParts.forEach((seg, i) => {
      const rel = folderParts.slice(0, i + 1).join('/');
      out.push({ type: 'rel', label: seg, value: rel, cur: !isFile && i === folderParts.length - 1 });
    });
    if (isFile && !isAbs) out.push({ type: 'file', label: fileName, value: sel, cur: true });
    return out;
  }
  function crumbClick(c) {
    if (c.type === 'file') {
      preview(c.value);
      return;
    }
    if (c.type === 'abs') return;
    root = c.type === 'rel' ? c.value || '' : '';
    if (c.type === 'ws') {
      const wsParts = String(workspace || '').replace(/[\\/]+$/, '').split(/[\\/]+/).filter(Boolean);
      if (Number(c.value) !== wsParts.length - 1) {
        setStatus(`「${c.label}」在工作区外，只能浏览工作区内的目录——已回到工作区根`, true);
      } else {
        setStatus('');
      }
    } else {
      setStatus('');
    }
    selection = '';
  }

  // —— 树行：文件夹一行，展开才往下画一层；过滤态用平铺清单 ——
  function buildRowsFor(rt, exp, cache, fq, list) {
    const q = fq.trim().toLowerCase();
    if (q) {
      return list
        .filter((f) => f.toLowerCase().includes(q))
        .map((f) => {
          const i = f.lastIndexOf('/');
          return { kind: 'file', path: f, name: i < 0 ? f : f.slice(i + 1), dirPrefix: i < 0 ? '' : f.slice(0, i + 1), depth: 0, filtered: true };
        });
    }
    const out = [];
    const walk = (rel, depth) => {
      const c = cache.get(rel);
      if (c === 'loading') {
        out.push({ kind: 'loading', path: rel, name: '加载中', depth });
        return;
      }
      if (!c) return;
      if (rel === '') {
        const extras = c.extra_roots || [];
        for (const er of extras) {
          out.push({ kind: 'dir', path: er.path, name: er.name, depth, open: exp.has(er.path), extra: true });
          if (exp.has(er.path)) walk(er.path, depth + 1);
        }
        // 只在「额外文件夹」和当前工作区之间加一条分隔线；普通文件行之间不加
        if (extras.length && ((c.dirs || []).length || (c.files || []).length)) {
          out.push({ kind: 'sep', path: '__extra_sep__', name: '', depth: 0 });
        }
      }
      for (const d of c.dirs || []) {
        const drel = rel ? rel + '/' + d : d;
        out.push({ kind: 'dir', path: drel, name: d, depth, open: exp.has(drel) });
        if (exp.has(drel)) walk(drel, depth + 1);
      }
      for (const f of c.files || []) {
        const frel = rel ? rel + '/' + f : f;
        out.push({ kind: 'file', path: frel, name: f, depth });
      }
    };
    walk(rt, 0);
    return out;
  }
  $: crumbs = buildCrumbFor(workspace, selection, root);
  $: rows = buildRowsFor(root, expanded, childCache, filter, flat);
  $: filtering = !!filter.trim();

  async function listDir(rel) {
    const wsAt = workspace;
    childCache = new Map(childCache).set(rel, 'loading');
    try {
      const r = await apiGet(`/api/workspace/dir?path=${encodeURIComponent(rel)}`, { cache: 'no-store' });
      if (workspace !== wsAt) return; // 期间切了工作区：这份响应作废
      if (r && r.error) {
        childCache = new Map(childCache);
        childCache.delete(rel);
        setStatus('读取目录失败: ' + r.error, true);
      } else {
        childCache = new Map(childCache).set(rel, {
          dirs: (r && r.dirs) || [],
          files: (r && r.files) || [],
          file_sizes: (r && r.file_sizes) || {},
          extra_roots: (r && r.extra_roots) || [],
          truncated: !!(r && r.truncated),
        });
        if (r && r.truncated) setStatus('条目较多，只列了每个类型的前 500 个', true);
      }
    } catch (e) {
      if (workspace !== wsAt) return;
      childCache = new Map(childCache);
      childCache.delete(rel);
      setStatus('读取目录失败: ' + (e.message || e), true);
    }
    childCache = new Map(childCache); // 触发重绘
  }

  function toggleDir(rel) {
    if (expanded.has(rel)) {
      expanded = new Set(expanded);
      expanded.delete(rel);
      return;
    }
    expanded = new Set(expanded).add(rel);
    if (!childCache.has(rel)) listDir(rel);
  }

  function rowClick(row) {
    if (row.kind === 'dir') {
      selection = '';
      toggleDir(row.path);
    } else if (row.kind === 'file') {
      selection = row.path;
    }
  }
  function rowDblClick(row) {
    if (row.kind === 'dir') {
      selection = '';
      root = row.path;
      expanded = new Set(expanded);
      expanded.delete(root);
      setStatus('');
    } else if (row.kind === 'file') {
      preview(row.path);
    }
  }

  async function preview(path) {
    selection = path;
    try {
      await onPreview(path);
      setStatus('');
    } catch (e) {
      setStatus('打开失败: ' + (e.message || e), true);
    }
  }
  async function copy(text, what) {
    try {
      await onCopy(text);
      setStatus('');
    } catch (e) {
      setStatus('复制失败: ' + (e.message || e), true);
    }
  }
  function sizeOfPath(path) {
    if (typeof flatSizes[path] === 'number') return flatSizes[path];
    const i = String(path).lastIndexOf('/');
    const dir = i < 0 ? '' : path.slice(0, i);
    const name = i < 0 ? path : path.slice(i + 1);
    const entry = childCache.get(dir);
    if (entry && typeof entry === 'object' && entry.file_sizes && typeof entry.file_sizes[name] === 'number') {
      return entry.file_sizes[name];
    }
    return undefined;
  }
  async function insert(path) {
    try {
      await onInsert(path, sizeOfPath(path));
    } catch (e) {
      setStatus('插入失败: ' + (e.message || e), true);
    }
  }

  function openMenu(e, path) {
    e.preventDefault();
    e.stopPropagation();
    selection = path;
    const W = 170;
    const H = 210;
    menu = {
      x: Math.max(4, Math.min(e.clientX, window.innerWidth - W - 4)),
      y: Math.max(4, Math.min(e.clientY, window.innerHeight - H - 4)),
      path,
    };
  }
  function menuAct(fn) {
    const path = menu && menu.path;
    menu = null;
    if (path) fn(path);
  }

  async function loadAll() {
    const my = ++loadSeq;
    setStatus('');
    expanded = new Set();
    childCache = new Map();
    root = '';
    selection = '';
    menu = null;
    apiGet('/api/workspace/files', { cache: 'no-store' })
      .then((r) => {
        if (my === loadSeq) {
          flat = (r && r.files) || [];
          flatSizes = (r && r.sizes) || {};
        }
      })
      .catch(() => {});
    listDir('');
  }
  function syncWorkspace(ws) {
    if (!booted || ws === lastWs) return;
    lastWs = ws;
    loadAll();
  }
  onMount(() => {
    booted = true;
  });
  $: if (booted) syncWorkspace(workspace);
</script>

<div class="board-wrap">
  <!-- 路径行：面包屑 + 刷新（刷新贴最右，2026-12-09 用户指定） -->
  <div class="crumb-row">
    <div class="crumb">
      {#each crumbs as c, i (i)}
        {#if i > 0}<span class="sep">›</span>{/if}
        {#if c.type === 'abs'}
          <span class="cur" title={c.title}>{c.label}</span>
        {:else}
          <button class={c.cur ? 'cur' : ''} title={c.title || ''} on:click={() => crumbClick(c)}>{c.label}</button>
        {/if}
      {/each}
    </div>
  </div>
  <div class="toolbar">
    <div class="search">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
      <input bind:value={filter} aria-label="过滤文件路径" />
    </div>
  </div>
  <div class="list">
    <div class="list-scroll scroll-fade" use:scrollFade>
    {#if !childCache.has(root) && !filtering}
      <div class="empty">加载中…</div>
    {:else if !rows.length}
      <div class="empty">{filtering ? '没有匹配的文件' : '这个文件夹是空的'}</div>
    {:else}
      {#each rows as row (row.kind + ':' + row.path)}
        {#if row.kind === 'sep'}
          <div class="root-sep"></div>
        {:else if row.kind === 'loading'}
          <div class="row loading">
            <span class="guides" style="width:{row.depth * 14}px"></span>
            <svg class="arw" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg>
            <span class="nm dim">加载中</span>
          </div>
        {:else if row.kind === 'dir'}
          <button
            class="row dir"
            class:open={row.open}
            title={row.path}
            on:click={() => rowClick(row)}
            on:dblclick={() => rowDblClick(row)}
          >
            <span class="guides" style="width:{row.depth * 14}px"></span>
            <svg class="arw" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg>
            <svg class="fico folder" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 6.5h6l2 2h9v10h-17z" /></svg>
            <span class="nm">{row.name}</span>
            {#if row.extra}<span class="dim">（额外文件夹）</span>{/if}
          </button>
        {:else}
          {@const fIcon = fileTypeIconSvg(row.path)}
          <button
            class="row file"
            class:sel={row.path === selection}
            title={absPath(row.path)}
            on:click={() => rowClick(row)}
            on:dblclick={() => rowDblClick(row)}
            on:contextmenu={(e) => openMenu(e, row.path)}
          >
            <span class="guides" style="width:{row.depth * 14}px"></span>
            <span class="arw-spacer"></span>
            {#if fIcon}
              <span class="fico fico-ft" aria-hidden="true">{@html fIcon}</span>
            {:else}
              <svg class="fico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M7 3.5h6.5L18 8v12.5H7z" /><path d="M13.5 3.5V8H18" /></svg>
            {/if}
            <span class="nm">{#if row.filtered}<span class="dim">{row.dirPrefix}</span>{/if}{row.name}</span>
          </button>
        {/if}
      {/each}
    {/if}
    </div>
  </div>
  {#if statusMsg}
    <div class="status" class:err={statusErr}>{statusMsg}</div>
  {/if}
</div>

{#if menu}
  <div class="menu-back" role="presentation" on:click={() => (menu = null)}></div>
  <div class="menu" style="left:{menu.x}px; top:{menu.y}px" role="menu">
    <button on:click={() => menuAct((p) => preview(p))}>在新标签页预览</button>
    <div class="sep"></div>
    <button on:click={() => menuAct((p) => copy(p, '相对路径'))}>复制相对路径</button>
    <button on:click={() => menuAct((p) => copy(absPath(p), '绝对路径'))}>复制绝对路径</button>
    <div class="sep"></div>
    <button on:click={() => menuAct((p) => insert(p))}>插入到输入框</button>
  </div>
{/if}

<style>
  .board-wrap {
    display: flex;
    flex-direction: column;
    flex: 1 0 auto;
    height: 100%;
    min-height: 0;
    box-sizing: border-box;
    padding-bottom: 10px;
    font-size: 13px;
  }
  .board-refresh {
    width: 24px;
    height: 24px;
    flex: none;
    display: grid;
    place-items: center;
    padding: 0;
    border-radius: 6px;
    border: 0;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .board-refresh svg {
    width: 14px;
    height: 14px;
  }
  .board-refresh:hover {
    color: var(--g7);
  }
  .crumb-row {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
    padding: 2px 0 8px;
  }
  .crumb {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 2px;
    padding: 0;
    flex: 1;
    min-width: 0;
    font-size: 13px;
  }
  .crumb > :first-child {
    padding-left: 0;
  }
  .crumb button {
    border: none;
    background: transparent;
    padding: 1px 4px;
    border-radius: 5px;
    color: var(--g5);
    font-size: 13px;
    white-space: normal;
    word-break: break-all;
    text-align: left;
    cursor: pointer;
  }
  .crumb button:hover {
    color: var(--g7);
    background: transparent;
  }
  .crumb button.cur {
    color: var(--g7);
    font-weight: 600;
  }
  .crumb .cur {
    color: var(--g7);
    font-weight: 600;
    white-space: normal;
    word-break: break-all;
  }
  .crumb .sep {
    color: var(--g4);
    flex: none;
  }
  .toolbar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 0;
    flex: none;
  }
  .search {
    flex: 1;
    min-width: 0;
    height: 30px;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 9px;
    border: 1px solid var(--g4);
    border-radius: 7px;
    color: var(--g5);
  }
  .search:focus-within {
    border-color: var(--g5);
  }
  .search svg {
    width: 13px;
    height: 13px;
    flex: none;
  }
  .search input {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g6);
    font-size: 12px;
    outline: none;
  }
  .list {
    flex: 0 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    margin-top: 8px;
    padding: 0;
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
  }
  .list-scroll {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 4px 0;
    --fade-size: 28px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    box-sizing: border-box;
    /* 行高固定，缩进竖线才能跨整行连成实线（上下 padding 会在行间留缝→看着像虚线） */
    height: 32px;
    padding: 0 12px;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--g6);
    font-size: 13px;
    text-align: left;
    cursor: default;
    user-select: none;
    white-space: nowrap;
  }
  .row:hover {
    background: transparent;
  }
  .row:hover .arw,
  .row:hover .fico {
    color: var(--g7);
  }
  .row.sel .fico {
    color: var(--ref-fg);
  }
  .row.sel {
    background: transparent;
  }
  .row.file.sel .nm {
    color: var(--ref-fg);
    font-weight: 600;
  }
  /* 缩进竖向引导线：文件行之间不画横线，层级靠缩进 + 细竖线表达 */
  .guides {
    flex: none;
    align-self: stretch;
    background: repeating-linear-gradient(90deg, transparent 0 13px, var(--g2) 13px 14px);
  }
  .arw-spacer {
    width: 12px;
    flex: none;
  }
  /* 只在顶层「额外文件夹」和当前工作区之间加分隔线 */
  .root-sep {
    height: 1px;
    margin: 5px 12px;
    background: var(--settings-nav-line);
  }
  .row .arw {
    flex: none;
    width: 12px;
    height: 12px;
    color: var(--g5);
    transition: transform 0.12s;
  }
  .row.open .arw {
    transform: rotate(90deg);
    color: var(--g7);
  }
  .row .fico {
    flex: none;
    width: 14px;
    height: 14px;
    color: var(--g5);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .row .fico-ft :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  /* 文件夹图标：展开时跟随箭头一起提亮 */
  .row.open .fico {
    color: var(--g7);
  }
  .row .nm {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row.dir .nm {
    color: var(--g7);
  }
  .row.file .nm {
    color: var(--g7);
  }
  .row .dim {
    color: var(--g5);
  }
  .row.loading .nm::after {
    content: ' …';
    color: var(--g5);
  }
  .status {
    flex: none;
    min-height: 24px;
    padding: 4px 12px;
    font-size: 12px;
    color: var(--tint-green-fg);
    /* 2026-12-06 用户：面板底部不要留边界线 */
    border-top: none;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .status.err {
    color: var(--tint-red-fg);
  }
  .empty {
    padding: 24px 12px;
    text-align: center;
    color: var(--g5);
    font-size: 12px;
  }
  .menu-back {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: transparent;
  }
  .menu {
    position: fixed;
    z-index: 61;
    min-width: 132px;
    background: var(--glass-float);
    border: 1px solid var(--g3);
    border-radius: 8px;
    padding: 4px;
    box-shadow: 0 10px 30px var(--overlay);
    display: flex;
    flex-direction: column;
  }
  .menu button {
    display: block;
    width: 100%;
    text-align: left;
    border: none;
    background: transparent;
    padding: 6px 9px;
    border-radius: 5px;
    font-size: 12.5px;
    font-family: inherit;
    color: var(--g7);
    cursor: pointer;
  }
  .menu button:hover {
    background: transparent;
    color: var(--g7);
  }
  .menu .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--g3);
  }
</style>
