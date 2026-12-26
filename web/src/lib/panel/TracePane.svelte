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
            <span class="idx">#{ti + 1}</span>
            <span class="time">{fmtClock(root.started_at)}</span>
            <span class="tree-title" title={root.label}>{root.label}</span>
            {#if st}
              <span class="st-tag" class:err={root.status === 'failed' || root.status === 'incomplete'}>{st}</span>
            {/if}
            <span class="meta">
              {fmtDur(root.duration_ms)}{#if root.tokens} · {fmtTokens(root.tokens)}{/if}{#if subCount} · {subCount} 子代理{/if}
            </span>
            <svg class="caret" class:open viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><path d="m9 6 6 6-6 6" /></svg>
          </button>
          {#if open}
            <div class="tree-body">
              <div class="tree-scroll scroll-fade" use:scrollFade>
              {#if !root.children.length}
                <div class="tree-empty-row">本轮无工具或子代理调用</div>
              {:else}
                {#each root.children as child (child.id)}
                  {@const isSub = child.kind === 'subagent'}
                  {@const subOpen = isSub && (expandedSubs[child.id] ?? (child.status === 'failed' || child.status === 'running'))}
                  {@const cst = statusTag(child.status)}
                  <div class="tree-branch">
                    {#if isSub}
                      <button type="button" class="tree-row clickable" class:err={child.status === 'failed'} on:click={() => toggleSub(child.id)} title={child.error || child.detail || child.label}>
                        <span class="t-caret">{subOpen ? '▾' : '▸'}</span>
                        <span class="t-kind k-sub">子代理</span>
                        <span class="t-name">{child.label}</span>
                        {#if cst}<span class="st-tag" class:err={child.status === 'failed'}>{cst}</span>{/if}
                        <span class="t-bar"><span class="t-fill f-sub" class:f-err={child.status === 'failed'} style={barMetrics(child, root.duration_ms)}></span></span>
                        <span class="t-dur">{fmtDur(child.duration_ms)}</span>
                        {#if child.tokens}<span class="t-tok">{fmtTokens(child.tokens)}</span>{/if}
                      </button>
                      {#if subOpen}
                        <div class="tree-kids">
                          {#if !child.children.length}
                            <div class="tree-empty-row">无工具调用</div>
                          {:else}
                            {#each child.children as kid (kid.id)}
                              <div class="tree-row" class:err={kid.status === 'failed'} title={kid.detail || kid.label}>
                                <span class="t-caret">·</span>
                                <span class="t-kind" class:k-err={kid.status === 'failed'} class:k-tool={kid.status !== 'failed'}>工具</span>
                                <span class="t-name">{kid.label}{#if kid.detail}<span class="t-arg"> {kid.detail}</span>{/if}</span>
                                <span class="t-bar"><span class="t-fill" class:f-err={kid.status === 'failed'} style={barMetrics(kid, root.duration_ms)}></span></span>
                                <span class="t-dur">{fmtDur(kid.duration_ms)}</span>
                              </div>
                            {/each}
                          {/if}
                        </div>
                      {/if}
                    {:else}
                      <div class="tree-row" class:err={child.status === 'failed'} title={child.detail || child.label}>
                        <span class="t-caret">·</span>
                        <span class="t-kind" class:k-err={child.status === 'failed'} class:k-tool={child.status !== 'failed'}>工具</span>
                        <span class="t-name">{child.label}{#if child.detail}<span class="t-arg"> {child.detail}</span>{/if}</span>
                        <span class="t-bar"><span class="t-fill" class:f-err={child.status === 'failed'} style={barMetrics(child, root.duration_ms)}></span></span>
                        <span class="t-dur">{fmtDur(child.duration_ms)}</span>
                      </div>
                    {/if}
                  </div>
                {/each}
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
    align-items: center;
    gap: 8px;
    width: 100%;
    background: transparent;
    border: none;
    color: var(--g7);
    padding: 8px 12px;
    cursor: pointer;
    font-size: 13px;
    text-align: left;
  }
  .task-head:hover {
    background: transparent;
  }
  .task-head:hover .caret,
  .caret.open {
    color: var(--g7);
  }
  .idx {
    color: var(--g7);
    font-weight: 600;
    flex: none;
  }
  .task-head.open .idx,
  .task-head.open .time {
    color: var(--ref-fg);
  }
  .time {
    font-variant-numeric: tabular-nums;
    color: var(--g6);
    flex: none;
  }
  .tree-title {
    color: var(--g7);
    font-size: 12.5px;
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
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    flex: none;
    margin-left: auto;
  }
  .caret {
    color: var(--g5);
    transition: transform 0.15s;
    flex: none;
  }
  .caret.open {
    transform: rotate(90deg);
  }
  /* 展开区：外层保留顶部羽化分隔线，内层 .tree-scroll 固定最大高度（对齐产物 280px）并开启上下边缘柔淡遮罩 */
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
  .tree-branch {
    position: relative;
    border: none;
  }
  .tree-branch + .tree-branch::before {
    content: "";
    position: absolute;
    top: 0;
    left: 10px;
    right: 10px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tree-row {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 5px 4px;
    background: transparent;
    border: none;
    color: var(--g6);
    font-size: 12px;
    text-align: left;
    border-radius: 6px;
  }
  .tree-row.clickable {
    cursor: pointer;
  }
  .tree-row.clickable:hover {
    color: var(--g8);
  }
  .tree-row.err {
    color: var(--tint-red-fg);
  }
  .tree-kids {
    position: relative;
    padding-left: 16px;
    margin-bottom: 2px;
  }
  .tree-kids::before {
    content: "";
    position: absolute;
    left: 7px;
    top: 2px;
    bottom: 6px;
    width: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .t-caret {
    width: 12px;
    text-align: center;
    color: var(--g5);
    flex: none;
  }
  .t-kind {
    font-size: 11px;
    padding: 0 5px;
    border-radius: 4px;
    border: 1px solid var(--g3);
    background: transparent;
    color: var(--g6);
    flex: none;
    line-height: 1.5;
  }
  .t-kind.k-sub {
    color: var(--ref-fg);
    border-color: color-mix(in srgb, var(--ref-fg) 40%, transparent);
  }
  .t-kind.k-tool {
    color: var(--tint-green-fg);
    border-color: color-mix(in srgb, var(--tint-green-fg) 35%, transparent);
  }
  .t-kind.k-err {
    color: var(--tint-red-fg);
    border-color: color-mix(in srgb, var(--tint-red-fg) 45%, transparent);
  }
  .t-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .t-arg {
    color: var(--g5);
    font-size: 11.5px;
  }
  .t-bar {
    width: 56px;
    height: 4px;
    border-radius: 99px;
    border: 1px solid var(--g3);
    background: transparent;
    overflow: hidden;
    flex: none;
  }
  .t-fill {
    display: block;
    height: 100%;
    border-radius: 99px;
    background: var(--tint-green-fg);
    opacity: 0.8;
  }
  .t-fill.f-sub {
    background: var(--ref-fg);
  }
  .t-fill.f-err {
    background: var(--tint-red-fg);
  }
  .t-dur,
  .t-tok {
    font-variant-numeric: tabular-nums;
    color: var(--g5);
    font-size: 11.5px;
    flex: none;
    text-align: right;
  }
  .t-dur {
    min-width: 38px;
  }
  .tree-empty-row {
    color: var(--g5);
    font-size: 11.5px;
    padding: 6px 4px;
  }
</style>
