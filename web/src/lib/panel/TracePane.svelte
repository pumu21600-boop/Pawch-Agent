<script>
  // 时间线面板（2026-12-05 从 plugins/trace 的 iframe 页迁成宿主 Svelte 组件）。
  // 数据直接取 /api/trace（宿主同源，不再走 trace.recent 桥）；只显示当前对话。
  import { onMount } from 'svelte';

  export let sessionId = '';
  export let reloadToken = 0;

  let tasks = [];
  let note = '';
  let loading = true;
  let error = '';
  let expandedTs = null; // 展开态按 start_ts 认，不按数组下标（刷新后任务会挤位）
  let loadSeq = 0;
  let booted = false;
  let lastSid = null;

  // 内部 plumbing：会话存储 / 网关握手 / 沙箱 spawn / 检查点跳过这类对「任务发生了什么」
  // 没有信息量的事件，折叠成一行计数；数量照实报。
  const PLUMBING_KINDS = new Set([
    'storage.write',
    'session.saved',
    'gateway.request',
    'gateway.response',
    'gateway.stream_end',
    'gateway.max_tokens_inflated',
    'sandbox.spawn',
    'sandbox.exit',
    'sandbox.tier.resolved',
    'tools.parallel',
    'checkpoint.skipped',
  ]);
  function isPlumbing(ev) {
    return ev.etype === 'state' && PLUMBING_KINDS.has((ev.payload || {}).kind);
  }

  // 事件摘要（一行）
  function summary(ev) {
    const p = ev.payload || {};
    switch (ev.etype) {
      case 'state': return p.kind || JSON.stringify(p).slice(0, 90);
      case 'tool_call': return `${p.name}  ${String(p.arguments || '').slice(0, 90)}`;
      case 'tool_result': return `${p.ok ? '[成功] ' : '[失败] '}${String(p.preview || '').slice(0, 90)}`;
      case 'model_chunk': return p.aggregated ? `${p.count} 个模型流式分片（聚合展示）` : '模型分片';
      case 'thought': return String(p.text || '').slice(0, 90);
      case 'error': return String(p.message || p.error || JSON.stringify(p)).slice(0, 90);
      default: return JSON.stringify(p).slice(0, 90);
    }
  }

  // tool_call → tool_result 配对耗时（毫秒）。先按 id 配（并行工具各带不同 id），
  // id 缺失的老日志回落到按 name FIFO。返回 Map：tool_call 事件下标 → 耗时。
  function pairDurations(events) {
    const out = new Map();
    const byId = new Map();
    const byName = new Map();
    events.forEach((ev, i) => {
      const p = ev.payload || {};
      if (ev.etype === 'tool_call') {
        if (p.id) byId.set(p.id, { i, offset: ev.offset_ms });
        const q = byName.get(p.name) || [];
        q.push({ i, offset: ev.offset_ms });
        byName.set(p.name, q);
      } else if (ev.etype === 'tool_result') {
        let hit = null;
        if (p.id && byId.has(p.id)) {
          hit = byId.get(p.id);
          byId.delete(p.id);
          byName.set(p.name, (byName.get(p.name) || []).filter((c) => c.i !== hit.i));
        } else {
          const q = byName.get(p.name) || [];
          hit = q.length ? q.shift() : null;
        }
        if (hit) out.set(hit.i, ev.offset_ms - hit.offset);
      }
    });
    return out;
  }

  function badge(ev) {
    return { state: 'st', tool_call: 'call', tool_result: ev.payload?.ok === false ? 'fail' : 'res', model_chunk: 'chunk', thought: 'th', error: 'err' }[ev.etype] || 'st';
  }
  function fmtClock(ts) {
    const d = new Date(ts);
    if (isNaN(d)) return ts;
    const hm = d.toLocaleTimeString('zh-CN', { hour12: false });
    return d.toDateString() === new Date().toDateString() ? hm : `${d.getMonth() + 1}-${d.getDate()} ${hm}`;
  }
  function fmtDur(ms) {
    return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`;
  }
  // payload 全量进 title 会灌几十 KB：截到 1KB，尾部标省略（完整见 logs/agent.jsonl）
  function tip(ev) {
    const s = JSON.stringify(ev.payload);
    if (!s) return '';
    return s.length > 1000 ? s.slice(0, 1000) + ' …（已截断，完整见 logs/agent.jsonl）' : s;
  }
  function visible(task) {
    return task.events.map((ev, ei) => ({ ev, ei })).filter((x) => !isPlumbing(x.ev));
  }

  async function load() {
    const my = ++loadSeq;
    loading = true;
    error = '';
    try {
      const q = new URLSearchParams({ limit: '10' });
      if (sessionId) q.set('session', sessionId);
      const r = await fetch('/api/trace?' + q, { cache: 'no-store' }).then((x) => x.json());
      if (my !== loadSeq) return;
      if (r.error) {
        error = r.error;
        tasks = [];
        note = '';
      } else {
        tasks = r.tasks || [];
        note = r.note || '';
      }
    } catch (e) {
      if (my === loadSeq) {
        error = String(e.message || e);
        tasks = [];
        note = '';
      }
    } finally {
      if (my === loadSeq) loading = false;
    }
  }

  function reloadFor(sid) {
    if (sid !== lastSid) {
      lastSid = sid;
      expandedTs = null;
    }
    load();
  }

  onMount(() => {
    booted = true;
  });
  $: if (booted) reloadFor(sessionId);
  // reloadToken 变化 = 本轮任务收尾 / 切回页签；只是借它触发一次重拉
  $: if (booted && reloadToken) load();

  $: scopeText = tasks.length ? `当前对话${tasks[0].session_title ? ' · ' + tasks[0].session_title : ''}` : '';
</script>

<div class="trace-wrap">
  {#if loading}
    <div class="trace-empty">加载中…</div>
  {:else if error}
    <div class="trace-empty">读取失败: {error}</div>
  {:else if !tasks.length}
    <div class="trace-empty">{note || '当前对话还没有任务记录（跑一次对话后这里会出现事件流）'}</div>
  {:else}
    <div class="trace-list">
    {#each tasks as task, ti (task.start_ts)}
      {@const open = expandedTs === task.start_ts}
      {@const vis = visible(task)}
      {@const hidden = task.events.length - vis.length}
      {@const pairs = open ? pairDurations(task.events) : new Map()}
      <div class="task">
        <button class="task-head" class:open on:click={() => (expandedTs = open ? null : task.start_ts)}>
          <span class="idx">#{ti + 1}</span>
          <span class="time">
            {fmtClock(task.start_ts)}
            {#if task.lost_start}
              <span class="stale" title="任务起点事件被日志轮转冲掉了：这个时间是兜底边界的时刻，不是任务真正的开始">起点缺失</span>
            {/if}
          </span>
          <span class="meta">{fmtDur(task.duration_ms)} · {vis.length} 事件{#if hidden} · 折叠 {hidden}{/if}</span>
          <svg class="caret" class:open viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><path d="m9 6 6 6-6 6" /></svg>
        </button>
        {#if open}
          <div class="events">
            {#each vis as { ev, ei } (ei)}
              {@const ms = pairs.get(ei)}
              <div class="ev">
                <span class="offset">{(ev.offset_ms / 1000).toFixed(1)}s</span>
                <span class="badge b-{badge(ev)}">{ev.etype}</span>
                <span class="sum" title={tip(ev)}>{summary(ev)}</span>
                {#if ms !== undefined}<span class="pair">{fmtDur(ms)}</span>{/if}
              </div>
            {/each}
            {#if hidden}
              <div class="folded">另有 {hidden} 条内部事件已折叠（会话存储 / 网关握手 / 沙箱 spawn / 检查点跳过等，logs/agent.jsonl 里有全量）</div>
            {/if}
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
  .trace-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    flex: none;
  }
  .scope {
    color: var(--g5);
    font-size: 12px;
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .trace-refresh {
    padding: 4px 10px;
    border-radius: 7px;
    border: 1px solid var(--g4);
    background: transparent;
    color: var(--g6);
    font-size: 12px;
    cursor: pointer;
    flex: none;
  }
  .trace-refresh:hover {
    color: var(--g7);
    border-color: var(--g5);
  }
  .trace-refresh:disabled {
    opacity: 0.55;
  }
  .trace-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    padding: 24px 12px;
  }
  .trace-note {
    font-size: 12px;
    color: var(--t-yellow-fg);
    background: var(--t-yellow-bg);
    border-radius: 6px;
    padding: 6px 10px;
    margin-bottom: 8px;
    flex: none;
  }
  /* 任务列表：一个大框，任务之间用分隔线（与设置页 .list-box 同口径），
     不再每个任务各带一圈卡片边框 */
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
  .task + .task::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
    pointer-events: none;
  }
  .task-head {
    display: flex;
    align-items: center;
    gap: 10px;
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
    color: var(--t-orange-fg);
    font-weight: 600;
  }
  /* 展开（选中）的那一轮：序号与时间转蓝，与侧栏/其它面板选中态统一 */
  .task-head.open .idx,
  .task-head.open .time {
    color: var(--ref-fg);
  }
  /* 「起点缺失」是状态徽标，跟着变蓝会误读成选中态——保持原黄色 */
  .task-head.open .time .stale {
    color: var(--tint-yellow-fg);
  }
  .time {
    font-variant-numeric: tabular-nums;
    color: var(--g6);
  }
  .time .stale {
    margin-left: 6px;
    padding: 1px 5px;
    border-radius: 4px;
    /* 金色文字，不铺底色（2026-12-09 用户） */
    background: transparent;
    color: var(--tint-yellow-fg);
    font-size: 10.5px;
    font-weight: 600;
  }
  .meta {
    color: var(--g5);
    font-size: 12px;
    flex: 1;
  }
  .caret {
    color: var(--g5);
    transition: transform 0.15s;
    flex: none;
  }
  .caret.open {
    transform: rotate(90deg);
  }
  .events {
    display: flex;
    flex-direction: column;
    margin: 0 12px;
    border-top: 1px solid var(--settings-nav-line);
    padding: 6px 6px 10px 0;
    max-height: 280px;
    overflow-y: auto;
  }
  .ev {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 3px 0;
    border-bottom: 1px dashed var(--g3);
    font-size: 12px;
    color: var(--g6);
  }
  .ev:last-child {
    border-bottom: none;
  }
  .offset {
    color: var(--g5);
    font-variant-numeric: tabular-nums;
    min-width: 52px;
    text-align: right;
    flex: none;
  }
  .badge {
    min-width: 78px;
    text-align: center;
    padding: 0 4px;
    font-size: 11px;
    flex: none;
    /* 事件类型只用文字颜色区分，不铺底色（用户口径：有背景的地方去掉背景） */
    background: transparent;
  }
  /* 多色区分事件类型：状态=蓝、工具调用=绿、工具结果=青、模型分片=紫、思考=橙、失败=红 */
  .b-st {
    color: var(--think-live-fg);
  }
  .b-call {
    color: var(--tint-green-fg);
  }
  .b-res {
    color: var(--tint-cyan-fg);
  }
  .b-fail {
    color: var(--tint-red-fg);
  }
  .b-chunk {
    color: var(--tint-purple-fg);
  }
  .b-th {
    color: var(--tint-orange-fg);
  }
  .b-err {
    color: var(--tint-pink-fg);
  }
  .sum {
    flex: 1;
    word-break: break-all;
  }
  .pair {
    color: var(--t-orange-fg);
    font-variant-numeric: tabular-nums;
    flex: none;
  }
  .folded {
    margin-top: 6px;
    font-size: 12px;
    color: var(--g5);
    border-top: 1px solid var(--g3);
    padding-top: 6px;
  }
</style>
