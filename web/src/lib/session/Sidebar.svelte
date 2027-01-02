<script>
  import { createEventDispatcher, onMount, afterUpdate } from 'svelte';
  import { relShort } from '../format.js';
  import { scrollFade } from '../scrollFade.js';

  // —— 会话侧栏（阶段 D 从 App.svelte 平移）——
  // 状态口径：会话/项目数据流与派生链（displayRows/flatSessions 等）留根
  // （UI_OPS open_session 读 flatSessions；expandedFlags 根上四处写：启动归一/
  // startNewSession/applyWorkspace/切工作区反应），这里只收渲染行的交互态：
  // 宽度拖拽与搜索框开合组件私有；三个菜单开合与管理态经 bind 双向（根上的
  // closeMenusOnOutside 及 workspaceProjectsController.ts 的 enterManage/batchDelete 要读要写）；动作一律事件上行，
  // 载荷在 e.detail（Svelte 组件事件直挂收 CustomEvent，父层必须取 detail）。
  const dispatch = createEventDispatcher();
  let reloadBtn;
  // 点了「重新加载界面」立即导航，动画由新页面接着转（URL 带 ?r=）
  onMount(() => {
    if (!new URLSearchParams(location.search).has('r')) return;
    const svg = reloadBtn?.querySelector('svg');
    if (!svg) return;
    svg.classList.add('refresh-spin');
    setTimeout(() => svg.classList.remove('refresh-spin'), 700);
  });

  export let collapsed = false; // 根上的 sidebarCollapsed（reportUiState/UI_OPS/主区让位都要读）
  export let resizing = false; // 拖拽中标记（根 afterUpdate 拖拽期跳过滚动锚定，避免每帧 reflow）
  export let searchQuery = '';
  export let sidebarView = 'workspace'; // 按工作区 | 单列表
  export let expandedFlags = {}; // path → 展开？（根拥有，这里只读）
  export let showAllFlags = {}; // path → 展开全部会话（默认每项目先显 5 条）
  export let sideMenuOpen = false; // 工具条合并菜单（两个视图 + 会话管理）
  export let sessMenuId = null; // 打开了操作菜单的会话 id
  export let projMenuPath = null; // 打开了操作菜单的项目 path
  export let manageMode = false;
  export let checkedIds = [];
  export let displayRows = []; // 渲染行序列（根上派生：项目行/会话行/展开其余/空态）
  export let searchQ = '';
  export let manageTotal = 0;
  export let runningIds = new Set();
  export let currentSessionId = null;
  export let galaxy = true; // features.galaxy：记忆库入口开合
  export let settingsOpen = false; // 设置面板是否打开（打开时设置按钮高亮）

  // 侧栏宽度边界：2026-12-01 真机量得 16px/650 的「Pawch Agent」宽 100.4px，
  // 240 时品牌名只剩 92px（logo 30 + 两个 28px 图标 + 间距占完），会被截成
  // "Pawch Ag..."。最窄提到 256（名字可用 108px），logo 与全名完整显示。
  const SIDEBAR_MIN = 256;
  const SIDEBAR_MAX = 720;
  // 2026-12-04 用户：重开/安装默认最窄；旧存档（含默认 280）清一次
  if (!localStorage.getItem('sidebarWMinReset20261204')) {
    localStorage.removeItem('sidebarW');
    localStorage.setItem('sidebarWMinReset20261204', '1');
  }
  // 初始宽度 = 最窄（右缘拖拽可调，256–720）；旧 localStorage 里的窄值也要夹回
  let sidebarW = Math.min(
    SIDEBAR_MAX,
    Math.max(SIDEBAR_MIN, Number(localStorage.getItem('sidebarW')) || SIDEBAR_MIN),
  );
  let searchOpen = false;
  // 浮层操作菜单（会话/项目 `...`）脱离 overflow-y: auto 滚动容器渲染，避免被限高列表截断
  let floatMenuStyle = '';
  function calcFloatMenuStyle(el, estHeight = 148) {
    if (!el) return '';
    const rect = el.getBoundingClientRect();
    const gap = 4;
    const right = Math.max(8, Math.round(window.innerWidth - rect.right));
    if (rect.bottom + gap + estHeight > window.innerHeight - 12 && rect.top > estHeight + 12) {
      const bottom = Math.max(8, Math.round(window.innerHeight - rect.top + gap));
      return `position:fixed;right:${right}px;bottom:${bottom}px;top:auto;`;
    }
    const top = Math.max(8, Math.round(rect.bottom + gap));
    return `position:fixed;right:${right}px;top:${top}px;bottom:auto;`;
  }
  function openSessMenu(e, id) {
    if (sessMenuId === id) {
      sessMenuId = null;
      return;
    }
    projMenuPath = null;
    floatMenuStyle = calcFloatMenuStyle(e.currentTarget, 148);
    sessMenuId = id;
  }
  function openProjMenu(e, path) {
    if (projMenuPath === path) {
      projMenuPath = null;
      return;
    }
    sessMenuId = null;
    floatMenuStyle = calcFloatMenuStyle(e.currentTarget, 148);
    projMenuPath = path;
  }
  function closeFloatMenusOnScroll() {
    if (sessMenuId) sessMenuId = null;
    if (projMenuPath) projMenuPath = null;
  }
  $: activeSessMenu = sessMenuId
    ? displayRows.find((r) => r.type === 'conv' && r.s?.id === sessMenuId)?.s || null
    : null;
  $: activeProjMenu = projMenuPath
    ? displayRows.find((r) => r.type === 'proj' && r.path === projMenuPath) || null
    : null;
  // 工作区区块收起（2026-12-06 用户）：收起后不显示项目/会话列表，只留「工作区」标题行；
  // 状态存本地，重开侧栏保持。
  const WORK_COLLAPSED_KEY = 'sidebarWorkspaceCollapsed';
  let workCollapsed = localStorage.getItem(WORK_COLLAPSED_KEY) === '1';
  function setWorkCollapsed(v) {
    workCollapsed = !!v;
    localStorage.setItem(WORK_COLLAPSED_KEY, workCollapsed ? '1' : '0');
    if (workCollapsed) {
      searchOpen = false;
      searchQuery = '';
      sideMenuOpen = false;
      sessMenuId = null;
      projMenuPath = null;
    }
  }
  function toggleWorkCollapsed() {
    setWorkCollapsed(!workCollapsed);
  }

  function toggleSearch() {
    if (workCollapsed) setWorkCollapsed(false); // 收起状态下点搜索先展开，否则输入框看不见
    searchOpen = !searchOpen;
    if (!searchOpen) searchQuery = '';
  }

  // 工作区项目拖拽排序（Pointer Events：移动 > 5px 才起拖，单击照常展开/收起）
  let dragProj = '';
  let dragProjName = '';
  let dragGhostX = 0;
  let dragGhostY = 0;
  let dropProj = '';
  let dropPos = 'before';
  let justDraggedProj = false;

  function onProjPointerDown(e, path, name) {
    if (e.button !== 0 || searchQ || manageMode) return;
    if (path === '__ungrouped__' || path === '__legacy__') return;
    if (e.target && e.target.closest('.row-btn, .proj-toggle, .side-menu')) return;
    const rowEl = e.currentTarget;
    const startX = e.clientX;
    const startY = e.clientY;
    const pointerId = e.pointerId;
    let dragging = false;

    const move = (ev) => {
      if (ev.pointerId !== pointerId) return;
      if ((ev.buttons & 1) === 0) {
        finish(true);
        return;
      }
      if (!dragging) {
        if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < 5) return;
        dragging = true;
        dragProj = path;
        dragProjName = name || path;
        document.body.style.userSelect = 'none';
        document.body.style.cursor = 'grabbing';
        try { rowEl.setPointerCapture(pointerId); } catch {}
      }
      dragGhostX = ev.clientX;
      dragGhostY = ev.clientY;
      if (!sideScrollEl) return;
      const projEls = [...sideScrollEl.querySelectorAll('.proj[data-proj]')];
      let hitPath = '';
      let hitPos = 'before';
      for (const el of projEls) {
        const p = el.getAttribute('data-proj') || '';
        if (!p || p === '__ungrouped__' || p === '__legacy__') continue;
        const r = el.getBoundingClientRect();
        if (ev.clientY >= r.top && ev.clientY <= r.bottom) {
          hitPath = p;
          hitPos = ev.clientY < r.top + r.height / 2 ? 'before' : 'after';
          break;
        }
      }
      if (!hitPath && projEls.length) {
        const real = projEls.filter((el) => {
          const p = el.getAttribute('data-proj') || '';
          return p && p !== '__ungrouped__' && p !== '__legacy__';
        });
        if (real.length) {
          const first = real[0].getBoundingClientRect();
          const last = real[real.length - 1].getBoundingClientRect();
          if (ev.clientY < first.top) {
            hitPath = real[0].getAttribute('data-proj') || '';
            hitPos = 'before';
          } else if (ev.clientY > last.bottom) {
            hitPath = real[real.length - 1].getAttribute('data-proj') || '';
            hitPos = 'after';
          }
        }
      }
      if (hitPath && hitPath !== path) {
        dropProj = hitPath;
        dropPos = hitPos;
      } else {
        dropProj = '';
      }
    };

    const finish = (cancelled) => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      window.removeEventListener('blur', onBlur);
      try {
        if (rowEl.hasPointerCapture?.(pointerId)) rowEl.releasePointerCapture(pointerId);
      } catch {}
      if (dragging) {
        document.body.style.userSelect = '';
        document.body.style.cursor = '';
        if (!cancelled && dropProj && dropProj !== path) {
          dispatch('reorder-projects', { from: path, to: dropProj, pos: dropPos });
        }
        justDraggedProj = true;
        setTimeout(() => { justDraggedProj = false; }, 60);
      }
      dragProj = '';
      dragProjName = '';
      dropProj = '';
    };
    const onUp = (ev) => {
      if (ev.pointerId !== pointerId) return;
      finish(false);
    };
    const onCancel = (ev) => {
      if (ev.pointerId !== pointerId) return;
      finish(true);
    };
    const onBlur = () => finish(true);

    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
    window.addEventListener('blur', onBlur);
  }

  function handleProjClick(path) {
    if (justDraggedProj) return;
    dispatch('toggle-project', path);
  }

  // 侧栏右缘拖拽调宽：按住手柄移动鼠标，松手持久化（256–720）。
  // 指针事件 + setPointerCapture：捕获后所有 pointermove/pointerup/pointercancel
  // 都路由到手柄元素——光标挪到 iframe 上、窗口外、别的元素上都不会丢事件。
  // 早两版用 window 级 mousemove/mouseup 监听，真机（Tauri WebView2）实测两类
  // 症状：拖到某处像被卡住要来回蹭、松手后侧栏还跟着没按住的鼠标跑（mouseup 丢了）。
  // 宽度在手柄里**直接**应用：Chromium 对 mousemove/pointermove 按帧合并（规范动作），
  // 125Hz+ 鼠标也是一帧一次写入；不做 rAF 中转——rAF 在壳里可能被节流，中转一下
  // 反而表现成「侧栏冻住不跟手」（同一批真机反馈）。
  function startResize(e) {
    if (e.button !== 0) return; // 只认左键（触摸/笔的 button 也是 0，一并支持）
    e.preventDefault();
    resizing = true;
    const handle = e.currentTarget;
    try {
      handle.setPointerCapture(e.pointerId);
    } catch (err) {
      /* 捕获失败（极端环境）下退回 DOM 冒泡也能拖，不阻断 */
    }
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
    const move = (ev) => {
      sidebarW = Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, Math.round(ev.clientX)));
    };
    const up = () => {
      resizing = false;
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      localStorage.setItem('sidebarW', String(sidebarW));
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }
  // 重新加载界面：点了直接导航（不等人看动画）
  function reloadUi() {
    location.href = location.pathname + '?r=' + Date.now();
  }

  let sideScrollEl;
  let convGliderY = 0;
  let convGliderShow = false;
  let convGliderReady = false;
  let convGliderDragging = false;
  let convGliderPendingEl = null;
  let convGliderPendingTimer = null;
  function clearPendingConvGlider() {
    convGliderPendingEl = null;
    if (convGliderPendingTimer) {
      clearTimeout(convGliderPendingTimer);
      convGliderPendingTimer = null;
    }
  }
  $: groupedSections = (() => {
    if (sidebarView !== 'workspace') {
      const convs = displayRows.filter((r) => r.type === 'conv');
      const extras = displayRows.filter((r) => r.type !== 'conv');
      return [{ key: '__flat__', proj: null, convs, more: null, extras }];
    }
    const out = [];
    for (const row of displayRows) {
      if (row.type === 'proj') {
        out.push({ key: row.path, proj: row, convs: [], more: null, extras: [] });
      } else if (row.type === 'conv' && out.length && out[out.length - 1].proj) {
        out[out.length - 1].convs.push(row);
      } else if (row.type === 'more' && out.length && out[out.length - 1].proj) {
        out[out.length - 1].more = row;
      } else {
        out.push({ key: `__extra_${out.length}`, proj: null, convs: [], more: null, extras: [row] });
      }
    }
    return out;
  })();

  function rowTopInScroll(el) {
    if (!sideScrollEl || !el) return 0;
    const scRect = sideScrollEl.getBoundingClientRect();
    const elRect = el.getBoundingClientRect();
    return elRect.top - scRect.top + sideScrollEl.scrollTop;
  }

  function isRowVisibleInCap(el) {
    const cap = el?.closest?.('.proj-convs.capped');
    if (!cap) return true;
    const capRect = cap.getBoundingClientRect();
    const elRect = el.getBoundingClientRect();
    return elRect.bottom > capRect.top + 4 && elRect.top < capRect.bottom - 4;
  }

  function syncConvGlider() {
    if (!sideScrollEl || workCollapsed || manageMode || sidebarView !== 'workspace') {
      convGliderShow = false;
      convGliderReady = false;
      clearPendingConvGlider();
      return;
    }
    const act = sideScrollEl.querySelector('.conv.active:not(.managing)');
    if (convGliderPendingEl) {
      if (act === convGliderPendingEl || !convGliderPendingEl.isConnected) {
        clearPendingConvGlider();
      } else if (isRowVisibleInCap(convGliderPendingEl)) {
        convGliderY = rowTopInScroll(convGliderPendingEl) + (convGliderPendingEl.offsetHeight - 14) / 2;
        convGliderShow = true;
        return;
      } else {
        convGliderShow = false;
        return;
      }
    }
    if (!act || !isRowVisibleInCap(act)) {
      convGliderShow = false;
      return;
    }
    convGliderY = rowTopInScroll(act) + (act.offsetHeight - 14) / 2;
    convGliderShow = true;
    if (!convGliderReady) requestAnimationFrame(() => (convGliderReady = true));
  }
  function onConvGliderDown(e) {
    if (e.button !== 0 || !sideScrollEl) return;
    const rows = Array.from(sideScrollEl.querySelectorAll('.conv:not(.managing)')).filter(isRowVisibleInCap);
    if (rows.length < 2) return;
    e.preventDefault();
    e.stopPropagation();
    clearPendingConvGlider();
    convGliderDragging = true;
    const target = e.currentTarget;
    try { target.setPointerCapture(e.pointerId); } catch {}
    const startY = convGliderY;
    const startClientY = e.clientY;
    const ys = rows.map((el) => rowTopInScroll(el) + (el.offsetHeight - 14) / 2);
    const minY = Math.min(...ys);
    const maxY = Math.max(...ys);

    const onMove = (ev) => {
      convGliderY = Math.min(maxY, Math.max(minY, startY + (ev.clientY - startClientY)));
    };
    const onUp = (ev) => {
      target.removeEventListener('pointermove', onMove);
      target.removeEventListener('pointerup', onUp);
      target.removeEventListener('pointercancel', onUp);
      try { target.releasePointerCapture(ev.pointerId); } catch {}
      convGliderDragging = false;
      const barCenter = convGliderY + 7;
      let nearest = null;
      let bestDist = Infinity;
      for (const el of rows) {
        const dist = Math.abs(rowTopInScroll(el) + el.offsetHeight / 2 - barCenter);
        if (dist < bestDist) {
          bestDist = dist;
          nearest = el;
        }
      }
      if (nearest && !nearest.classList.contains('active')) {
        convGliderPendingEl = nearest;
        convGliderPendingTimer = setTimeout(() => {
          convGliderPendingEl = null;
          convGliderPendingTimer = null;
          syncConvGlider();
        }, 500);
        convGliderY = rowTopInScroll(nearest) + (nearest.offsetHeight - 14) / 2;
        nearest.click();
      } else {
        syncConvGlider();
      }
    };
    target.addEventListener('pointermove', onMove);
    target.addEventListener('pointerup', onUp);
    target.addEventListener('pointercancel', onUp);
  }
  afterUpdate(() => {
    if (convGliderDragging) return;
    syncConvGlider();
  });
</script>

<aside class="sidebar" class:collapsed={collapsed} class:resizing={resizing} style="width:{sidebarW}px">
  <div class="side-head">
    <div class="brand-row">
      <span class="brand-mark" aria-hidden="true"><img src="/pawch-icon.svg" alt="" /></span>
      <span class="brand-name">Pawch Agent</span>
      <button class="icon-btn" class:on={true} title="收起侧栏" on:click={() => dispatch('collapse')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4.5" width="18" height="15" rx="3.2"/><line x1="9.8" y1="4.5" x2="9.8" y2="19.5"/></svg>
      </button>
      <!-- 重新加载界面（铁律 1 配套，2026-10-31）：前端换新构建后点一下丢旧代码。
           带时间戳强制拉最新入口（assets 带 hash，不受缓存影响）。 -->
      <button class="icon-btn" title="重新加载界面（前端更新后点这个）" bind:this={reloadBtn} on:click={reloadUi}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 1 0-2.3 6"/><path d="M20 5v6h-6"/></svg>
      </button>
    </div>

    <button class="new-chat" on:click={() => dispatch('newchat')}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M12 8v8M8 12h8" stroke-linecap="round"/></svg>
      新对话
    </button>

    <div class="section-row bar-menu">
      <div class="section-left">
        <button
          class="ws-toggle"
          title={workCollapsed ? '展开工作区' : '收起工作区'}
          aria-label={workCollapsed ? '展开工作区' : '收起工作区'}
          aria-expanded={!workCollapsed}
          on:click={toggleWorkCollapsed}
        >
          <svg class="ws-caret" class:open={!workCollapsed} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg>
        </button>
        <span class="section-label">工作区</span>
      </div>
      <span class="section-tools">
        <button class="icon-btn" class:on={searchOpen} title="搜索会话" on:click={toggleSearch}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><line x1="21" y1="21" x2="16.3" y2="16.3"/></svg>
        </button>
        <button class="icon-btn" class:on={sideMenuOpen || manageMode} title="视图与会话管理" on:click={() => (sideMenuOpen = !sideMenuOpen)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="4" y1="7.5" x2="20" y2="7.5"/><circle cx="9.5" cy="7.5" r="2.2"/><line x1="4" y1="16.5" x2="20" y2="16.5"/><circle cx="14.5" cy="16.5" r="2.2"/></svg>
        </button>
        <button class="icon-btn" title="添加项目" on:click={() => dispatch('add-project')}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11.2v5.8a2 2 0 0 1-2 2H5.5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h3.2l1.8 2H18a2 2 0 0 1 2 2v.2"/><line x1="17" y1="2.5" x2="17" y2="8"/><line x1="14.2" y1="5.2" x2="19.8" y2="5.2"/></svg>
        </button>
      </span>
      {#if sideMenuOpen}
        <div class="side-menu view-menu">
          <button on:click={() => dispatch('pick-view', 'workspace')}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M20 19.5a1.8 1.8 0 0 0 1.8-1.8V8.3a1.8 1.8 0 0 0-1.8-1.8h-7.4a1.8 1.8 0 0 1-1.5-.8l-.8-1.2a1.8 1.8 0 0 0-1.5-.8H4a1.8 1.8 0 0 0-1.8 1.8v12.2A1.8 1.8 0 0 0 4 19.5Z"/></svg>
            <span>按工作区分组</span>
            {#if sidebarView === 'workspace'}<svg class="sel-check" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>{/if}
          </button>
          <button on:click={() => dispatch('pick-view', 'list')}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><line x1="4" y1="6.5" x2="20" y2="6.5"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="17.5" x2="20" y2="17.5"/></svg>
            <span>单列表</span>
            {#if sidebarView === 'list'}<svg class="sel-check" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>{/if}
          </button>
          <div class="menu-sep"></div>
          <button on:click={() => { if (workCollapsed) setWorkCollapsed(false); dispatch('enter-manage'); }}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="4" width="7" height="7" rx="1.5"/><path d="m5.2 7.6 1.4 1.4 2.4-2.6"/><rect x="13.5" y="4" width="7" height="7" rx="1.5"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.5"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.5"/></svg>
            <span>会话管理</span>
          </button>
        </div>
      {/if}
    </div>

    {#if searchOpen && !workCollapsed}
      <input class="side-search" bind:value={searchQuery} placeholder="搜索会话" />
    {/if}

    {#if manageMode && !workCollapsed}
      <div class="manage-bar">
        <span class="m-count">已选 {checkedIds.length} / {manageTotal}</span>
        <button class="m-btn" on:click={() => dispatch('select-all')}>全选</button>
        <button class="m-btn danger" disabled={!checkedIds.length} on:click={() => dispatch('batch-delete')}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
          删除
        </button>
        <button class="m-btn primary" on:click={() => dispatch('exit-manage')}>完成</button>
      </div>
    {/if}
  </div>

  <div class="side-scroll" class:grouped={sidebarView === 'workspace' && !manageMode} bind:this={sideScrollEl} on:scroll={closeFloatMenusOnScroll}>
    <span
      class="conv-glider"
      class:ready={convGliderReady}
      class:dragging={convGliderDragging}
      style="transform: translateY({convGliderY}px); opacity: {convGliderShow ? 1 : 0}"
      on:pointerdown={onConvGliderDown}
      aria-hidden="true"
    ></span>
    <!-- host 插件的侧栏入口（install.js 通过 ctx.addSidebarRow 往这里插） -->
    <div class="plugin-side-rows" id="pawch-plugin-rows"></div>
    {#if !workCollapsed}
    {#each groupedSections as sec (sec.key)}
      {#if sec.proj}
        {@const row = sec.proj}
        <div
          class="proj"
          data-proj={row.path}
          class:expanded={!!searchQ || !!expandedFlags[row.path]}
          class:active={row.active}
          class:dragging-proj={dragProj === row.path}
          class:drop-before={dropProj === row.path && dropPos === 'before'}
          class:drop-after={dropProj === row.path && dropPos === 'after'}
          role="button"
          tabindex="0"
          title={row.path === '__ungrouped__' ? '无工作区记录的历史会话' : row.path === '__legacy__' ? '以前同名文件夹留下的旧会话（文件夹删掉重建后归到这里）' : `${row.path}（点击展开/收起，拖拽可调整顺序）`}
          on:pointerdown={(e) => onProjPointerDown(e, row.path, row.name)}
          on:click={() => handleProjClick(row.path)}
          on:keydown={(e) => e.key === 'Enter' && dispatch('toggle-project', row.path)}
        >
          <!-- 展开/收起：独立按钮，任何项目都能点开看会话（点行本身仍是切换项目） -->
          <button
            class="proj-toggle"
            title={!!searchQ || !!expandedFlags[row.path] ? '收起会话列表' : '展开会话列表'}
            on:click|stopPropagation={() => dispatch('toggle-project', row.path)}
          >
            <svg class="proj-caret" class:open={!!searchQ || !!expandedFlags[row.path]} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6"/></svg>
          </button>
          <span class="proj-name">{row.name}</span>
          {#if row.running}<span class="conv-spin" title="这个项目里有会话正在跑" aria-label="有会话正在运行"></span>{/if}
          {#if row.path === '__legacy__'}
            <span class="proj-side">
              <button class="row-btn" title="清空这些历史会话" on:click|stopPropagation={() => dispatch('clear-legacy')}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6.5h18"/><path d="M8 6.5V4.8A1.3 1.3 0 0 1 9.3 3.5h5.4A1.3 1.3 0 0 1 16 4.8v1.7"/><path d="M5.5 6.5 6.4 19a2 2 0 0 0 2 1.9h7.2a2 2 0 0 0 2-1.9l.9-12.5"/></svg>
              </button>
            </span>
          {:else if row.path !== '__ungrouped__'}
            <span class="proj-side">
              <button class="row-btn" class:on={projMenuPath === row.path} title="项目操作" on:click|stopPropagation={(e) => openProjMenu(e, row.path)}>
                <svg viewBox="0 0 24 24" fill="currentColor"><circle cx="5.5" cy="12" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="18.5" cy="12" r="1.5"/></svg>
              </button>
              <button class="row-btn" title="在项目内新建会话" on:click|stopPropagation={() => dispatch('new-session-in-project', { path: row.path, active: row.active })}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>
              </button>
            </span>
          {/if}
        </div>
      {/if}
      {#if sec.convs.length}
        <div
          class="proj-convs"
          class:capped={!!sec.proj}
          use:scrollFade
          on:scroll={() => { syncConvGlider(); closeFloatMenusOnScroll(); }}
        >
          {#each sec.convs as row (row.s.id)}
            {@const s = row.s}
            <div
          class="conv"
          data-sid={s.id}
          class:active={s.id === currentSessionId}
          class:managing={manageMode}
          role="button"
          tabindex="0"
          on:click={() => (manageMode ? dispatch('toggle-check', s.id) : dispatch('open-session', s.id))}
          on:keydown={(e) => e.key === 'Enter' && (manageMode ? dispatch('toggle-check', s.id) : dispatch('open-session', s.id))}
        >
          {#if manageMode}
            <span class="conv-check" class:on={checkedIds.includes(s.id)}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg></span>
          {/if}
          {#if runningIds.has(s.id)}
            <!-- 运行中：不管本页有没有这条会话的流（切走的/别的窗口起的）都转圈 -->
            <span class="conv-spin" title="正在运行" aria-label="正在运行"></span>
          {/if}
          <span class="conv-title" title={s.title}>{s.title}</span>
          {#if !manageMode && s.pinned}
            <!-- 置顶标记：标准图钉，放标题右侧（放最左会把标题整体挤开） -->
            <svg class="conv-pin" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-label="已置顶"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></svg>
          {/if}
          {#if !manageMode}
            <button class="conv-more" title="会话操作" on:click|stopPropagation={(e) => openSessMenu(e, s.id)}>
              <svg viewBox="0 0 24 24" fill="currentColor"><circle cx="5.5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18.5" cy="12" r="1.6"/></svg>
            </button>
          {/if}
          <span class="conv-time">{relShort(s.updated_at)}</span>
          </div>
          {/each}
        </div>
      {/if}
      {#each sec.extras as row}
        {#if row.type === 'empty'}
          <div class="side-empty">{searchQ ? '没有匹配的会话' : '暂无会话，点上方「新对话」开始'}</div>
        {/if}
      {/each}
    {/each}
    {/if}
  </div>

  {#if activeSessMenu}
    <div class="side-menu sess-menu" style={floatMenuStyle}>
      <button on:click|stopPropagation={() => dispatch('toggle-pin', activeSessMenu)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></svg>
        {activeSessMenu.pinned ? '取消置顶' : '置顶'}
      </button>
      <button on:click|stopPropagation={() => { sessMenuId = null; dispatch('rename-session', activeSessMenu); }}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M16.8 3.7a2.1 2.1 0 0 1 3 3L7.3 19.2 3 20.3l1.1-4.3Z"/><path d="M13.5 20h7"/></svg>
        重命名
      </button>
      <button class="danger" on:click|stopPropagation={() => dispatch('delete-session', activeSessMenu)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
        删除会话
      </button>
    </div>
  {/if}
  {#if activeProjMenu}
    <div class="side-menu proj-menu" style={floatMenuStyle}>
      <button on:click|stopPropagation={() => { projMenuPath = null; dispatch('rename-project', { path: activeProjMenu.path, name: activeProjMenu.name }); }}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M16.8 3.7a2.1 2.1 0 0 1 3 3L7.3 19.2 3 20.3l1.1-4.3Z"/><path d="M13.5 20h7"/></svg>
        重命名项目
      </button>
      {#if activeProjMenu.active}
        <!-- 多文件夹项目（2026-11-04）：只有当前项目能改文件夹（端点按当前工作区生效） -->
        <button on:click|stopPropagation={() => { projMenuPath = null; dispatch('open-folders'); }}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4l1.9 2.2h8.2c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7Z"/><path d="M3.5 10.5h17"/></svg>
          项目文件夹
        </button>
      {/if}
      <button class="danger" on:click|stopPropagation={() => dispatch('remove-project', { path: activeProjMenu.path, name: activeProjMenu.name })}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6.5h18"/><path d="M8 6.5V4.8A1.3 1.3 0 0 1 9.3 3.5h5.4A1.3 1.3 0 0 1 16 4.8v1.7"/><path d="M5.5 6.5 6.4 19a2 2 0 0 0 2 1.9h7.2a2 2 0 0 0 2-1.9l.9-12.5"/></svg>
        删除项目
      </button>
    </div>
  {/if}

  <div class="side-foot">
    {#if galaxy}
    <button class="foot-btn galaxy-btn" on:click={() => dispatch('open-galaxy')} title="记忆库：以星云看每一次会话，支持语义搜索">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="1.6" fill="currentColor" stroke="none"/><ellipse cx="12" cy="12" rx="9.2" ry="3.6" transform="rotate(-24 12 12)"/><circle cx="19.4" cy="8.6" r="1.1" fill="currentColor" stroke="none"/><circle cx="5.2" cy="15.2" r="0.9" fill="currentColor" stroke="none"/></svg>
      记忆库
    </button>
    {/if}
    <button class="foot-btn galaxy-btn" class:active={settingsOpen} on:click={() => dispatch('open-settings')}>
      <svg class="settings-gear" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .34 1.88l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06A1.7 1.7 0 0 0 15 19.4a1.7 1.7 0 0 0-1 1.55V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 9 19.4a1.7 1.7 0 0 0-1.88.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.6 15a1.7 1.7 0 0 0-1.55-1H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.34-1.88l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.6h.09A1.7 1.7 0 0 0 10 3.05V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1 1.55 1.7 1.7 0 0 0 1.88-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.4 9v.09a1.7 1.7 0 0 0 1.55 1H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1.01z"/></svg>
      设置
    </button>
  </div>
  <div class="resize-handle" on:pointerdown={startResize}></div>
  {#if dragProj}
    <div class="proj-drag-ghost" style="left:{dragGhostX + 12}px; top:{dragGhostY - 14}px">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><path d="m9 6 6 6-6 6"/></svg>
      <span>{dragProjName}</span>
    </div>
  {/if}
</aside>

<style>
  /* 壁纸模式下侧栏不铺底：整窗共用一张壁纸（与对话区一致），只留一道浅分隔线。
     背景不再在这里写——否则会盖掉 .sidebar 的声明，微调改背景也「看起来没变化」。 */
  :global(body.has-wallpaper) .sidebar {
    border-right-color: color-mix(in srgb, var(--g4) 30%, transparent);
  }
  .sidebar {
    width: 280px;
    box-sizing: border-box; /*  修复：宽=sidebarW 语义对齐（渲染宽不再多出 padding+border 25px，拖拽手柄贴手指） */
    flex: none;
    /* 2026-12-07 用户：左侧边栏改全透明，壁纸/页面底色直接透出 */
    background: transparent;
    border-right: 1px solid var(--g3);
    display: flex;
    flex-direction: column;
    padding: 14px 12px 10px;
    position: relative;
  }
  .sidebar.resizing {
    border-right-color: var(--g3);
  }
  .resize-handle {
    position: absolute;
    top: 0;
    bottom: 0;
    right: -3px;
    width: 6px;
    cursor: col-resize;
    z-index: 20;
    /* 指针拖拽：禁掉触摸的滚动/缩放手势，pointermove 才会连续到手柄 */
    touch-action: none;
  }
  .resize-handle:hover {
    background: transparent;
  }
  .sidebar.collapsed {
    display: none;
  }
  .side-head {
    flex: none;
  }
  .brand-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 4px 14px;
  }
  .brand-mark {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    /* 2026-11-01：图标换成无背景线稿，不再压阴影（透明底上阴影是一圈方框） */
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    flex: none;
  }
  .brand-mark img {
    width: 100%;
    height: 100%;
    display: block;
  }
  .brand-name {
    flex: 1;
    font-size: 16px;
    font-weight: 650;
    color: var(--g7);
    letter-spacing: 0.2px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .icon-btn {
    /* 28px 是历史上侧栏图标钮的实际渲染尺寸：过去 App 里输入栏那份同名定义排在
       侧栏之后，宽/高/圆角一直由它说了算（钉死规则只盖了边框），用户看惯的就是它。
       拆出组件后按当时生效值定稿，不再复现跨段覆盖 */
    width: 28px;
    height: 28px;
    border-radius: 7px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    color: var(--g6);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
    flex: none;
  }
  .icon-btn:hover {
    /* 悬停只提亮文字不出底色（历史生效口径） */
    background: transparent;
    color: var(--g7);
  }
  .icon-btn.on {
    /* 开关型图标钮（侧栏收起钮/搜索/管理等）选中=橙色高亮无底色（2026-11-12 统一口径） */
    background: var(--sel-bg);
    color: var(--sel-fg);
  }
  .icon-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .icon-btn svg {
    width: 20px;
    height: 20px;
  }
  .new-chat {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    width: 100%;
    height: 40px;
    border-radius: 10px;
    /* 2026-12-09：全站统一 C4 通透液态玻璃（零模糊无实底） */
    border: 1px solid rgba(0, 0, 0, 0.26);
    border-top-color: rgba(0, 0, 0, 0.22);
    border-bottom-color: rgba(0, 0, 0, 0.32);
    background-color: transparent;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.56) 0%, rgba(255, 255, 255, 0.24) 52%, rgba(0, 0, 0, 0.025) 100%);
    color: var(--g7);
    font-size: 13.5px;
    font-weight: 560;
    cursor: pointer;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.88),
      inset 0 -1px 0 rgba(0, 0, 0, 0.06),
      0 2px 7px -2px rgba(0, 0, 0, 0.12);
    will-change: transform;
    transform: translateZ(0);
    transition: border-color 0.32s cubic-bezier(0.16, 1, 0.3, 1), box-shadow 0.34s cubic-bezier(0.16, 1, 0.3, 1), color 0.28s ease, transform 0.28s cubic-bezier(0.16, 1, 0.3, 1);
  }
  .new-chat::before {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    pointer-events: none;
    opacity: 0;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.28) 0%, rgba(74, 114, 196, 0.03) 60%, transparent 100%);
    transition: opacity 0.38s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .new-chat::after {
    content: "";
    position: absolute;
    inset: 1px 10% auto 10%;
    height: 1px;
    border-radius: 99px;
    pointer-events: none;
    opacity: 0.72;
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.9), transparent);
    transition: opacity 0.38s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .new-chat:hover:not(:disabled) {
    transform: scale(1.015);
    border-color: rgba(0, 0, 0, 0.40);
    background-color: transparent;
    color: #000000;
    box-shadow:
      inset 0 1px 0 #ffffff,
      inset 0 -1px 0 rgba(0, 0, 0, 0.08),
      0 4px 12px -3px rgba(0, 0, 0, 0.16);
  }
  .new-chat:hover:not(:disabled)::before,
  .new-chat:hover:not(:disabled)::after {
    opacity: 1;
  }
  .new-chat:active:not(:disabled) {
    transform: scale(0.988);
    transition-duration: 0.24s;
    box-shadow: inset 0 1px 3px rgba(0, 0, 0, 0.14);
  }
  :global([data-theme='dark']) .new-chat {
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-top-color: rgba(255, 255, 255, 0.26);
    border-bottom-color: rgba(255, 255, 255, 0.14);
    color: var(--g7);
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.055) 0%, rgba(255, 255, 255, 0.025) 50%, rgba(140, 180, 255, 0.03) 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.18),
      inset 0 -1px 0 rgba(255, 255, 255, 0.08),
      0 2px 8px -2px rgba(0, 0, 0, 0.36);
  }
  :global([data-theme='dark']) .new-chat::before {
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.07) 0%, rgba(130, 180, 255, 0.035) 55%, rgba(130, 180, 255, 0.05) 100%);
  }
  :global([data-theme='dark']) .new-chat::after {
    background: linear-gradient(90deg, transparent, rgba(220, 236, 255, 0.55), transparent);
  }
  :global([data-theme='dark']) .new-chat:hover:not(:disabled) {
    border-color: rgba(185, 214, 255, 0.38);
    color: #ffffff;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.28),
      inset 0 -1px 0 rgba(160, 200, 255, 0.14),
      0 4px 12px -3px rgba(0, 0, 0, 0.44);
  }
  .new-chat:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .new-chat svg {
    width: 19px;
    height: 19px;
  }
  .section-row {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 4px 6px;
  }
  .section-left {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 0;
  }
  /* 工作区标题左侧的收起/展开箭头（不占三钮那一排） */
  .ws-toggle {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
    flex: none;
  }
  .ws-toggle:hover {
    /* 只提亮，不铺底色（2026-12-06 用户） */
    color: var(--g7);
  }
  .ws-caret {
    width: 12px;
    height: 12px;
    transition: transform 0.12s;
  }
  .ws-caret.open {
    transform: rotate(90deg);
  }
  .section-label {
    color: var(--g5);
    font-size: 14px;
    padding-left: 4px;
  }
  .section-tools {
    display: flex;
    gap: 3px;
  }
  .section-tools .icon-btn {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    color: var(--g5);
  }
  .section-tools .icon-btn:hover {
    color: var(--g7);
  }
  .section-tools .icon-btn.on {
    /* 工作区行三钮（搜索/管理）：开=橙色高亮无底色（2026-11-12 用户拍板） */
    color: var(--sel-fg);
  }
  /* 侧栏这排钮（搜索/管理/添加项目）与顶部两钮（收起侧栏/重新加载）的排内口径：
     ① 常态/悬停一律不描边；② 选中态按全局口径铺 --sel-bg（高亮模式=透明，底色模式=浅底）；
     ③ 悬停不许刷掉选中底（历史上靠更高特异性压住同名 hover 的 transparent，留作保险） */
  .section-tools .icon-btn,
  .section-tools .icon-btn:hover,
  .side-head .icon-btn,
  .side-head .icon-btn:hover {
    border: none;
  }
  .section-tools .icon-btn.on,
  .section-tools .icon-btn.on:hover,
  .side-head .icon-btn.on,
  .side-head .icon-btn.on:hover {
    border: none;
    background: var(--sel-bg);
    color: var(--sel-fg);
  }
  .section-tools .icon-btn svg {
    width: 18px;
    height: 18px;
  }
  .side-search {
    margin: 2px 2px 8px;
    width: calc(100% - 4px);
    box-sizing: border-box;
    background: transparent;
    border: 1.5px solid var(--g3);
    border-radius: 10px;
    color: var(--g7);
    font-size: 14px;
    padding: 9px 12px;
    outline: none;
  }
  .side-search:focus {
    border-color: var(--g6);
  }
  .manage-bar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 0 8px;
    flex-wrap: wrap;
  }
  .m-count {
    color: var(--g5);
    font-size: 12.5px;
    margin-right: auto;
    padding-left: 2px;
  }
  .m-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: transparent;
    border: 1px solid var(--g2);
    color: var(--g6);
    font-size: 12.5px;
    border-radius: 8px;
    padding: 4px 8px;
    cursor: pointer;
  }
  .m-btn svg {
    width: 12px;
    height: 12px;
    flex: none;
  }
  .m-btn:hover:not(:disabled) {
    background: transparent;
  }
  .m-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .m-btn.danger {
    color: var(--err, #e5697a);
    border-color: color-mix(in srgb, var(--err, #e5697a) 38%, transparent);
  }
  .m-btn.danger:hover:not(:disabled) {
    background: transparent;
  }
  .m-btn:global(.primary) {
    background: transparent;
    border-color: var(--g3);
    color: var(--g7);
    font-weight: 620;
  }
  .side-scroll {
    position: relative;
    flex: 1;
    overflow-y: auto;
    margin: 0 -4px;
    padding: 0 4px;
    scrollbar-width: none;
    -ms-overflow-style: none;
  }
  .side-scroll::-webkit-scrollbar {
    display: none;
  }
  /* 项目会话列表直接限高滚动（8 行≈288px），隐藏右侧原生滚动条 */
  .proj-convs {
    position: relative;
    background: transparent;
  }
  .proj-convs.capped {
    max-height: 288px;
    overflow-y: auto;
    overflow-x: hidden;
    scrollbar-width: none;
    -ms-overflow-style: none;
  }
  .proj-convs.capped::-webkit-scrollbar {
    display: none;
  }
  .conv-glider {
    position: absolute;
    left: 19px;
    top: 0;
    width: 3px;
    height: 14px;
    border-radius: 99px;
    pointer-events: auto;
    cursor: grab;
    touch-action: none;
    z-index: 2;
    background: linear-gradient(180deg, #8ab0f5 0%, #5680d4 52%, #4269ba 100%);
    box-shadow: 0 1px 6px rgba(74, 114, 196, 0.32);
  }
  .conv-glider::after {
    content: "";
    position: absolute;
    inset: -6px -8px;
  }
  .conv-glider.dragging {
    cursor: grabbing;
    transition: none !important;
  }
  .conv-glider.ready {
    transition: transform 0.28s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.16s ease;
  }
  :global([data-theme='dark']) .conv-glider {
    left: 19.25px;
    width: 2.5px;
    background: #96beff;
    box-shadow: 0 0 8px rgba(122, 166, 255, 0.85);
  }
  .proj {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 8px;
    margin-top: 2px;
    border-radius: 8px;
    cursor: pointer;
    color: var(--g6);
    font-size: 13.5px;
    font-weight: 560;
    transition: color 0.15s ease;
    /* 2026-11-12 用户拍板：项目/会话条目一律不加底色描边（hover/展开/选中都是） */
  }
  .proj:hover,
  .proj.expanded {
    color: var(--g7);
  }
  .proj.dragging-proj {
    opacity: 0.38;
  }
  .proj.drop-before,
  .proj.drop-after {
    color: var(--g7);
  }
  .proj.drop-before::before,
  .proj.drop-after::after {
    content: '';
    position: absolute;
    left: 4px;
    right: 4px;
    height: 3px;
    border-radius: 999px;
    background: var(--brand-text);
    box-shadow: 0 0 8px color-mix(in srgb, var(--brand-text) 75%, transparent);
    pointer-events: none;
    z-index: 5;
  }
  .proj.drop-before::before {
    top: -2px;
  }
  .proj.drop-after::after {
    bottom: -2px;
  }
  .proj-drag-ghost {
    position: fixed;
    z-index: 120;
    pointer-events: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px;
    background: transparent;
    border: none;
    color: var(--g7);
    font-size: 13.5px;
    font-weight: 560;
    max-width: 240px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* 展开/收起的独立热区（在项目行内部，点它不切项目） */
  .proj-toggle {
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--g5);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    flex: none;
    border-radius: 5px;
    transition: color 0.15s ease;
  }
  .proj-toggle:hover {
    color: var(--g7);
  }
  .proj-toggle svg {
    width: 13px;
    height: 13px;
    transition: transform 0.18s ease;
  }
  .proj-caret.open {
    transform: rotate(90deg);
  }
  .proj-name {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .proj.active {
    background: var(--sel-bg);
  }
  .proj.active .proj-name {
    color: var(--sel-fg);
    font-weight: 600;
  }
  .proj-side {
    display: flex;
    align-items: center;
    gap: 2px;
    opacity: 0;
    transition: opacity 0.15s ease;
  }
  .proj:hover .proj-side,
  .proj.expanded .proj-side {
    opacity: 0.78;
  }
  .proj .proj-side:hover {
    opacity: 1;
  }
  .row-btn {
    width: 28px;
    height: 28px;
    border-radius: 8px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
    flex: none;
  }
  .row-btn:hover {
    background: transparent;
    color: var(--g7);
  }
  .row-btn.on {
    /* 底色模式要跟着铺底（2026-11-12）；高亮模式 --sel-bg 是透明 */
    background: var(--sel-bg);
    color: var(--sel-fg);
  }
  .row-btn svg {
    width: 17px;
    height: 17px;
  }
  .conv {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 10px 0 32px;
    border-radius: 8px;
    cursor: pointer;
    color: var(--g6);
    font-size: 13.5px;
    transition: color 0.15s ease;
  }
  .conv:hover {
    color: var(--g7);
  }
  /* 按工作区分组时：左侧画一根垂直光学引导线，把项目与下属会话连成树状层级（零背景块） */
  .side-scroll.grouped .conv:not(.managing)::before {
    content: "";
    position: absolute;
    left: 16px;
    top: 0;
    bottom: 0;
    width: 1px;
    background: rgba(0, 0, 0, 0.14);
    pointer-events: none;
  }
  :global([data-theme='dark']) .side-scroll.grouped .conv:not(.managing)::before {
    background: rgba(255, 255, 255, 0.10);
  }
  /* 选中态：蓝字加粗（零背景块），蓝细标由共享 .conv-glider 平移指示 */
  .conv.active {
    color: #1d4ed8;
    background: var(--sel-bg);
    font-weight: 560;
  }
  :global([data-theme='dark']) .conv.active {
    color: #8cb6ff;
  }
  /* 多选态勾选框贴到列表左缘，不再跟着会话缩进 */
  .conv.managing {
    padding-left: 10px;
  }
  /* 运行中：会话行/项目行前的小转圈（本页的流即时，服务端在跑的靠 3 秒轮询补） */
  .conv-spin {
    flex: none;
    width: 11px;
    height: 11px;
    border-radius: 50%;
    border: 1.5px solid var(--g4);
    border-top-color: var(--g7);
    animation: conv-spin 0.8s linear infinite;
  }
  @keyframes conv-spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .conv-spin {
      animation-duration: 2s;
    }
  }
  .conv-pin {
    width: 15px;
    height: 15px;
    color: var(--g5);
    flex: none;
  }
  .conv-check {
    position: relative;
    width: 16px;
    height: 16px;
    border: 1.5px solid var(--g4);
    border-radius: 4.5px;
    flex: none;
  }
  .conv-check svg {
    position: absolute;
    inset: 1px;
    width: calc(100% - 2px);
    height: calc(100% - 2px);
    color: var(--g1);
    opacity: 0;
  }
  .conv-check.on {
    background: transparent;
    border-color: var(--g5);
  }
  .conv-check.on svg {
    color: var(--g7);
    opacity: 1;
  }
  .conv-title {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .conv-more {
    display: none;
    width: 26px;
    height: 26px;
    border-radius: 7px;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
    flex: none;
  }
  .conv-more:hover {
    background: transparent;
    color: var(--g7);
  }
  .conv-more svg {
    width: 16px;
    height: 16px;
  }
  .conv:hover .conv-more {
    display: flex;
  }
  .conv:hover .conv-time {
    display: none;
  }
  .conv-time {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--g5);
    flex: none;
  }
  .expand-more {
    position: relative;
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--g5);
    font-size: 12.5px;
    padding: 7px 10px 8px 32px;
    cursor: pointer;
    border-radius: 8px;
  }
  .side-scroll.grouped .expand-more::before {
    content: "";
    position: absolute;
    left: 16px;
    top: 0;
    bottom: 8px;
    width: 1px;
    background: rgba(0, 0, 0, 0.14);
    pointer-events: none;
  }
  :global([data-theme='dark']) .side-scroll.grouped .expand-more::before {
    background: rgba(255, 255, 255, 0.10);
  }
  .expand-more:hover {
    color: var(--g6);
    background: transparent;
  }
  .side-empty {
    color: var(--g4);
    font-size: 14px;
    padding: 18px 12px;
  }
  .side-menu {
    position: absolute;
    z-index: 120;
    min-width: 172px;
    background: var(--glass-float);
    border: 1px solid var(--g3);
    border-radius: 14px;
    padding: 6px;
    box-shadow: 0 12px 32px var(--overlay);
  }
  .sess-menu,
  .proj-menu {
    position: fixed;
  }
  .view-menu {
    top: calc(100% + 2px);
    right: 0;
  }
  .menu-sep {
    height: 1px;
    /* 4px 2px 是历史生效值（旧 App 里工作区切换那份同名定义排在后面盖掉了 5px 8px） */
    margin: 4px 2px;
    background: var(--g2);
  }
  .side-menu button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    background: none;
    border: none;
    color: var(--g7);
    font-size: 14px;
    padding: 10px 12px;
    border-radius: 9px;
    cursor: pointer;
    text-align: left;
    white-space: nowrap;
  }
  .side-menu button:hover {
    /* 2026-12-06 用户：悬停/选中一律不铺底色 */
    background: transparent;
  }
  .side-menu button.danger,
  .side-menu button.danger svg {
    color: var(--tint-red-fg);
  }
  .side-menu button.danger:hover {
    background: transparent;
    color: var(--tint-red-fg);
  }
  .side-menu button svg {
    width: 17px;
    height: 17px;
    color: var(--g6);
    flex: none;
  }
  .side-menu .sel-check {
    margin-left: auto;
    color: var(--g7);
  }
  .side-foot {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding-top: 8px;
  }
  .foot-btn {
    flex: 1;
    background: transparent;
    /* 2026-12-03 用户要求边框明显：g2 在深浅两套里都几乎和底同色，提到 g4 */
    border: 1px solid var(--g4);
    color: var(--g5);
    font-size: 13px;
    border-radius: 10px;
    padding: 8px 0;
    cursor: pointer;
  }
  .foot-btn:hover {
    color: var(--g6);
    background: transparent;
  }
  /* 设置面板打开时：无背景、文字高亮（2026-12-03 用户口径） */
  .foot-btn.active,
  .foot-btn.active:hover {
    background: transparent;
    color: var(--brand-text);
    font-weight: 650;
    border-color: var(--g6);
  }
  .galaxy-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
  }
  .galaxy-btn svg {
    width: 15px;
    height: 15px;
  }
  /* 齿轮线框比记忆库的球体显大，缩半档对齐视觉大小 */
  .galaxy-btn .settings-gear {
    width: 13px;
    height: 13px;
  }
</style>
