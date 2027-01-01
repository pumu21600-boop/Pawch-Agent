<script>
  // 时间线面板（2026-12-15 M4 定稿）：统一采用玻璃质感调用树（/api/tasks/tree），
  // 支持多条任务同时展开，主任务 → 工具 Span / 子代理子树一目了然。
  import { onMount } from 'svelte';
  import { apiGet } from '../api';
  import { scrollFade } from '../scrollFade.js';

  export let sessionId = '';
  export let reloadToken = 0;

  let trees = [];
  let loading = true;
  let error = '';
  let expandedTrees = {}; // { [taskId]: boolean }，支持多条同时展开
  let expandedSubs = {}; // { [subId]: boolean }
  let loadSeq = 0;
  let booted = false;
  let lastSid = null;

  function fmtClock(ts) {
    const d = new Date(ts);
    if (isNaN(d)) return ts;
    const hm = d.toLocaleTimeString('zh-CN', { hour12: false });
    return d.toDateString() === new Date().toDateString() ? hm : `${d.getMonth() + 1}-${d.getDate()} ${hm}`;
  }
  function fmtDur(ms) {
    const n = Number(ms) || 0;
    return n >= 1000 ? `${(n / 1000).toFixed(1)}s` : `${n}ms`;
  }
  function fmtTokens(n) {
    if (!n) return '';
    return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
  }
  function barMetrics(node, rootDur) {
    const total = Math.max(Number(rootDur) || 1, 1);
    const left = Math.min(95, Math.max(0, Math.round(((Number(node.offset_ms) || 0) / total) * 100)));
    const width = Math.min(100 - left, Math.max(5, Math.round(((Number(node.duration_ms) || 0) / total) * 100)));
    return `margin-left:${left}%;width:${width}%`;
  }
  function statusTag(status) {
    return {
      completed: '',
      running: '运行中',
      queued: '等待中',
      failed: '失败',
      cancelled: '已取消',
      incomplete: '已中断',
    }[status] || '';
  }
  function toggleTree(id) {
    expandedTrees = { ...expandedTrees, [id]: !expandedTrees[id] };
  }
  function toggleSub(id) {
    expandedSubs = { ...expandedSubs, [id]: !expandedSubs[id] };
  }

  async function load() {
    const my = ++loadSeq;
    loading = true;
    error = '';
    try {
      if (!sessionId) {
        trees = [];
        return;
      }
      const q = new URLSearchParams({ limit: '15', session: sessionId });
      const res = await apiGet('/api/tasks/tree?' + q, { cache: 'no-store' });
      if (my !== loadSeq) return;
      if (res.error) {
        error = res.error;
        trees = [];
      } else {
        trees = res.trees || [];
      }
    } catch (e) {
      if (my === loadSeq) {
        error = String(e.message || e);
        trees = [];
      }
    } finally {
      if (my === loadSeq) loading = false;
    }
  }

  function reloadFor(sid) {
    if (sid !== lastSid) {
      lastSid = sid;
      expandedTrees = {};
      expandedSubs = {};
    }
    load();
  }

  onMount(() => {
    booted = true;
  });
  $: if (booted) reloadFor(sessionId);
  // reloadToken 变化 = 本轮任务收尾 / 切回页签；触发一次重拉
  $: if (booted && reloadToken) load();
</script>

<div class="trace-wrap">
  {#if loading}
    <div class="trace-empty">加载中…</div>
  {:else if error}
    <div class="trace-empty">读取失败: {error}</div>
  {:else if !trees.length}
    <div class="trace-empty">当前对话还没有任务树记录（跑一次对话后这里会出现调用树）</div>
  {:else}
    <div class="trace-list">
      {#each trees as root, ti (root.id)}
        {@const open = !!expandedTrees[root.id]}
        {@const st = statusTag(root.status)}
        {@const subCount = root.children.filter((c) => c.kind === 'subagent').length}
        <div class="task">
          <button class="task-head" class:open on:click={() => toggleTree(root.id)}>
            <span class="task-head-main">
              <span class="idx">#{ti + 1}</span>
              <span class="tree-title" title={root.label}>{root.label}</span>
              {#if st}
                <span class="st-tag" class:err={root.status === 'failed' || root.status === 'incomplete'}>{st}</span>
              {/if}
              <svg class="caret" class:open viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><path d="m9 6 6 6-6 6" /></svg>
            </span>
            <span class="task-head-sub">
              <span class="time">{fmtClock(root.started_at)}</span>
              <span class="meta-dot">·</span>
              <span class="meta">{fmtDur(root.duration_ms)}{#if root.tokens} · {fmtTokens(root.tokens)}{/if}{#if subCount} · {subCount} 子代理{/if}</span>
            </span>
          </button>
          {#if open}
            <div class="tree-body">
              <div class="tree-scroll scroll-fade" use:scrollFade>
              {#if !root.children.length}
                <div class="tree-empty-row">本轮无工具或子代理调用</div>
              {:else}
                <div class="tree-rail">
                {#each root.children as child (child.id)}
                  {@const isSub = child.kind === 'subagent'}
                  {@const subOpen = isSub && (expandedSubs[child.id] ?? (child.status === 'failed' || child.status === 'running'))}
                  {@const cst = statusTag(child.status)}
                  <div class="tree-branch">
                    {#if isSub}
                      <button type="button" class="tree-row clickable" class:err={child.status === 'failed'} on:click={() => toggleSub(child.id)} title={child.error || child.detail || child.label}>
                        <span class="t-node n-sub" class:n-err={child.status === 'failed'} aria-hidden="true"></span>
                        <span class="t-main">
                          <span class="t-top">
                            <span class="t-sub-badge">子代理</span>
                            <span class="t-name">{child.label}</span>
                            {#if cst}<span class="st-tag" class:err={child.status === 'failed'}>{cst}</span>{/if}
                            <span class="t-caret">{subOpen ? '▾' : '▸'}</span>
                            <span class="t-dur">{fmtDur(child.duration_ms)}</span>
                          </span>
                          {#if child.tokens || child.detail}
                            <span class="t-arg">{#if child.tokens}{fmtTokens(child.tokens)}{/if}{#if child.tokens && child.detail} · {/if}{child.detail || ''}</span>
                          {/if}
                          <span class="t-bar" aria-hidden="true"><span class="t-fill f-sub" class:f-err={child.status === 'failed'} style={barMetrics(child, root.duration_ms)}></span></span>
                        </span>
                      </button>
                      {#if subOpen}
                        <div class="tree-kids">
                          {#if !child.children.length}
                            <div class="tree-empty-row">无工具调用</div>
                          {:else}
                            {#each child.children as kid (kid.id)}
                              <div class="tree-row leaf" class:err={kid.status === 'failed'} title={kid.detail || kid.label}>
                                <span class="t-node" class:n-err={kid.status === 'failed'} aria-hidden="true"></span>
                                <span class="t-main">
                                  <span class="t-top">
                                    <span class="t-name">{kid.label}</span>
                                    <span class="t-dur">{fmtDur(kid.duration_ms)}</span>
                                  </span>
                                  {#if kid.detail}
                                    <span class="t-arg">{kid.detail}</span>
                                  {/if}
                                  <span class="t-bar" aria-hidden="true"><span class="t-fill" class:f-err={kid.status === 'failed'} style={barMetrics(kid, root.duration_ms)}></span></span>
                                </span>
                              </div>
                            {/each}
                          {/if}
                        </div>
                      {/if}
                    {:else}
                      <div class="tree-row leaf" class:err={child.status === 'failed'} title={child.detail || child.label}>
                        <span class="t-node" class:n-err={child.status === 'failed'} aria-hidden="true"></span>
                        <span class="t-main">
                          <span class="t-top">
                            <span class="t-name">{child.label}</span>
                            <span class="t-dur">{fmtDur(child.duration_ms)}</span>
                          </span>
                          {#if child.detail}
                            <span class="t-arg">{child.detail}</span>
                          {/if}
                          <span class="t-bar" aria-hidden="true"><span class="t-fill" class:f-err={child.status === 'failed'} style={barMetrics(child, root.duration_ms)}></span></span>
                        </span>
                      </div>
                    {/if}
                  </div>
                {/each}
                </div>
              {/if}
              </div>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .trace-wrap {
    display: flex;
    flex-direction: column;
    flex: none;
    padding: 0;
    font-size: 13px;
  }
  .trace-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    padding: 24px 12px;
  }
  /* 任务列表：一个大框，任务间的羽化分隔线由 ui.css .trace-list > * + *::before 统一绘制 */
  .trace-list {
    border: 1.5px solid var(--g3);
    border-radius: 10px;
    overflow: hidden;
    flex: none;
  }
  .task {
    position: relative;
    flex: none;
  }
  .task-head {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 100%;
    background: transparent;
    border: none;
    color: var(--g7);
    padding: 9px 12px;
    cursor: pointer;
    font-size: 13px;
    text-align: left;
  }
  .task-head-main {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-width: 0;
  }
  .task-head-sub {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    min-width: 0;
    padding-left: 24px;
    font-size: 11.5px;
    line-height: 1.3;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .meta-dot {
    color: var(--g4);
    flex: none;
  }
  .task-head:hover {
    background: transparent;
  }
  .task-head:hover .caret,
  .caret.open {
    color: var(--g7);
  }
  .idx {
    color: var(--g6);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    font-size: 12px;
    min-width: 18px;
    flex: none;
  }
  .task-head.open .idx {
    color: var(--ref-fg);
  }
  .time {
    font-variant-numeric: tabular-nums;
    color: var(--g5);
    flex: none;
  }
  .tree-title {
    color: var(--g8);
    font-size: 12.5px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
    min-width: 0;
  }
  .st-tag {
    font-size: 11px;
    color: var(--tint-yellow-fg);
    flex: none;
  }
  .st-tag.err {
    color: var(--tint-red-fg);
  }
  .meta {
    color: var(--g5);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .caret {
    color: var(--g5);
    transition: transform 0.15s;
    flex: none;
    margin-left: auto;
  }
  .caret.open {
    transform: rotate(90deg);
  }
  /* 展开区：外层保留顶部羽化分隔线，内层 .tree-scroll 固定最大高度并开启上下边缘柔淡遮罩 */
  .tree-body {
    position: relative;
    padding: 0;
    border: none;
  }
  .tree-scroll {
    display: flex;
    flex-direction: column;
    max-height: 448px;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 6px 12px 8px;
    --fade-size: 28px;
  }
  .tree-body::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tree-rail {
    position: relative;
    display: flex;
    flex-direction: column;
  }
  .tree-rail::before {
    content: "";
    position: absolute;
    left: 6px;
    top: 12px;
    bottom: 12px;
    width: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tree-branch {
    position: relative;
    border: none;
  }
  .tree-branch + .tree-branch::before {
    content: "";
    position: absolute;
    top: 0;
    left: 20px;
    right: 2px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tree-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    width: 100%;
    padding: 7px 4px 7px 2px;
    background: transparent;
    border: none;
    color: var(--g7);
    font-size: 12px;
    text-align: left;
    border-radius: 7px;
    min-width: 0;
  }
  .tree-row.clickable {
    cursor: pointer;
    transition: background-color 0.14s ease;
  }
  .tree-row.clickable:hover {
    background: color-mix(in srgb, var(--g5) 7%, transparent);
    color: var(--g9);
  }
  .tree-row.err {
    color: var(--tint-red-fg);
  }
  .tree-kids {
    position: relative;
    margin-left: 20px;
    padding-left: 10px;
    margin-bottom: 4px;
  }
  .tree-kids::before {
    content: "";
    position: absolute;
    left: 0;
    top: 4px;
    bottom: 8px;
    width: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tree-kids .tree-row {
    padding: 6px 4px;
  }
  .t-node {
    position: relative;
    width: 7px;
    height: 7px;
    margin-left: 1px;
    margin-top: 5px;
    border-radius: 50%;
    background: var(--tint-green-fg);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--tint-green-fg) 18%, transparent);
    flex: none;
    z-index: 1;
  }
  .t-node.n-sub {
    width: 8px;
    height: 8px;
    margin-left: 0.5px;
    background: var(--ref-fg);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--ref-fg) 20%, transparent);
  }
  .t-node.n-err {
    background: var(--tint-red-fg);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--tint-red-fg) 20%, transparent);
  }
  .t-caret {
    font-size: 11px;
    color: var(--g5);
    flex: none;
    line-height: 1;
  }
  .t-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .t-top {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .t-sub-badge {
    font-size: 10px;
    padding: 0 6px;
    border-radius: 99px;
    background: transparent;
    color: var(--ref-fg);
    flex: none;
    line-height: 1.65;
  }
  .t-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
    color: var(--g8);
    line-height: 1.35;
  }
  .tree-row.err .t-name {
    color: var(--tint-red-fg);
  }
  .t-arg {
    color: var(--g5);
    font-family: Consolas, "Cascadia Code", monospace;
    font-size: 11px;
    line-height: 1.35;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .t-bar {
    display: block;
    width: 100%;
    height: 3px;
    margin-top: 2px;
    border-radius: 99px;
    background: color-mix(in srgb, var(--g5) 14%, transparent);
    overflow: hidden;
  }
  .t-fill {
    display: block;
    height: 100%;
    border-radius: 99px;
    background: color-mix(in srgb, var(--tint-green-fg) 82%, transparent);
  }
  .t-fill.f-sub {
    background: color-mix(in srgb, var(--ref-fg) 86%, transparent);
  }
  .t-fill.f-err {
    background: color-mix(in srgb, var(--tint-red-fg) 86%, transparent);
  }
  .t-dur {
    font-variant-numeric: tabular-nums;
    color: var(--g5);
    font-size: 11px;
    flex: none;
    text-align: right;
    min-width: 40px;
    margin-left: auto;
  }
  .tree-empty-row {
    color: var(--g5);
    font-size: 11.5px;
    padding: 6px 4px;
  }
</style>
