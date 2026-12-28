<script>
  import { onDestroy } from 'svelte';
  import { apiGet } from '../api.ts';

  export let task = null;
  export let onKill = () => {};

  let logs = '';
  let liveTask = null;
  let loading = false;
  let error = '';
  let loadedId = '';
  let pollTimer = null;
  let cmdExpanded = false;

  $: cur = liveTask && liveTask.id === task?.id ? liveTask : task;
  $: isRunning = cur?.status === 'running';

  function fmtElapsed(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    return `${m}m${s % 60}s`;
  }

  function stopPoll() {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  async function fetchLogs(id, silent = false) {
    if (!id) return;
    if (!silent) loading = true;
    error = '';
    try {
      const r = await apiGet(`/api/bg-tasks/logs?id=${encodeURIComponent(id)}&tail=200`);
      if (id !== loadedId) return;
      if (r?.task) liveTask = r.task;
      logs = r?.logs || '';
      if (r?.task && r.task.status !== 'running') {
        stopPoll();
      }
    } catch (e) {
      if (id !== loadedId) return;
      error = String(e?.message || e || '读取日志失败');
      stopPoll();
    } finally {
      if (!silent && id === loadedId) loading = false;
    }
  }

  $: {
    const id = task?.id || '';
    if (id && id !== loadedId) {
      loadedId = id;
      liveTask = task;
      logs = '';
      stopPoll();
      void fetchLogs(id, false);
      if (task?.status === 'running') {
        pollTimer = setInterval(() => void fetchLogs(id, true), 1500);
      }
    } else if (id && task?.status && task.status !== 'running' && pollTimer) {
      stopPoll();
      void fetchLogs(id, true);
    }
  }

  onDestroy(() => stopPoll());
</script>

<div class="bp-wrap">
  {#if cur}
    <div class="bp-head" class:expanded={cmdExpanded}>
      <button
        type="button"
        class="bp-cmd"
        class:expanded={cmdExpanded}
        title={cmdExpanded ? '点击收起命令' : '点击展开完整命令'}
        on:click={() => (cmdExpanded = !cmdExpanded)}
      >{cur.command}</button>
      <span class="bp-meta">{fmtElapsed(cur.duration_ms)}</span>
      <div class="bp-actions">
        {#if isRunning}
          <button class="bp-btn danger" on:click={() => onKill(cur.id)} title="停止后台任务">停止</button>
        {/if}
      </div>
    </div>
  {/if}

  <div class="bp-body">
    {#if loading && !logs}
      <div class="bp-empty">加载日志中…</div>
    {:else if error && !logs}
      <div class="bp-err">{error}</div>
    {:else if !logs}
      <div class="bp-empty">（暂无输出）</div>
    {:else}
      <pre class="bp-log">{logs}</pre>
    {/if}
  </div>
</div>

<style>
  .bp-wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .bp-head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    min-width: 0;
    position: relative;
  }
  .bp-head.expanded {
    align-items: flex-start;
  }
  .bp-head::after {
    content: '';
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: 0;
    height: 1px;
    background: var(--divider-fade);
  }
  .bp-meta {
    flex: none;
    font-size: 11px;
    color: var(--g5);
    font-family: Consolas, monospace;
    font-variant-numeric: tabular-nums;
  }
  .bp-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
  }
  .bp-btn {
    border-radius: 7px;
    font-size: 11.5px;
    line-height: 1.3;
    padding: 3px 9px;
    cursor: pointer;
    color: var(--g6);
  }
  .bp-btn:hover {
    color: var(--tint-blue-fg);
  }
  .bp-btn.danger:hover {
    color: var(--tint-red-fg);
  }
  .bp-cmd {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: none;
    background: transparent;
    text-align: left;
    font-family: Consolas, monospace;
    font-size: 12px;
    line-height: 1.45;
    color: var(--g7);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }
  .bp-cmd:hover {
    color: var(--g9);
  }
  .bp-cmd.expanded {
    white-space: pre-wrap;
    word-break: break-all;
    max-height: 160px;
    overflow-y: auto;
    user-select: text;
  }
  .bp-body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 10px 12px 20px;
  }
  .bp-log {
    margin: 0;
    font-family: Consolas, monospace;
    font-size: 12px;
    line-height: 1.55;
    color: var(--g8);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .bp-empty,
  .bp-err {
    padding: 24px 12px;
    text-align: center;
    font-size: 12.5px;
    color: var(--g5);
  }
  .bp-err {
    color: var(--tint-red-fg);
  }
</style>
