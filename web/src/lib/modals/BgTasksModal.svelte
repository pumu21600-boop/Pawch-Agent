<script>
  // 后台任务详情弹窗（复用 SubagentModal 玻璃浮层与呼吸圆点；点「日志」在右侧边栏打开实时查看）。
  import { backdropClose } from '../dom.js';

  export let open = false;
  export let tasks = [];
  export let onKill = () => {};
  export let onDismiss = () => {};
  export let onOpenTab = () => {};

  function fmtElapsed(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    return `${m}m${s % 60}s`;
  }

  function statusText(st) {
    if (st === 'running') return '运行中';
    if (st === 'exited') return '已完成';
    if (st === 'killed') return '已停止';
    if (st === 'timed_out') return '已超时';
    if (st === 'failed') return '失败';
    return st || '';
  }
</script>

{#if open}
  <div class="modal-backdrop" use:backdropClose={() => (open = false)}>
    <div class="modal subagent-modal" on:click|stopPropagation>
      <div class="modal-tabs-bar">
        <span class="subagent-modal-count">{tasks.length} 个后台任务</span>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={() => (open = false)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="subagent-list">
        {#if !tasks.length}
          <div class="subagent-empty">
            当前会话没有后台任务。编译、打包、全量测试或常驻服务转入后台后，会在这里显示实时状态与日志；非常驻任务结束后会自动唤醒对话继续收尾。
          </div>
        {/if}
        {#each tasks as t (t.id)}
          <div class="subagent-item">
            <div class="subagent-item-head">
              {#if t.status === 'exited'}
                <span class="subagent-dot done" title={statusText(t.status)} aria-label={statusText(t.status)}></span>
              {:else if t.status === 'running'}
                <span class="subagent-dot running" title={statusText(t.status)} aria-label={statusText(t.status)}></span>
              {:else}
                <span class="subagent-dot error" title={statusText(t.status)} aria-label={statusText(t.status)}></span>
              {/if}
              <span class="subagent-label" title={t.command}>{t.label || t.command}</span>
              <span class="subagent-model">{t.id}</span>
              {#if t.is_daemon}<span class="bg-tag">常驻</span>{/if}
              <span class="subagent-time">{fmtElapsed(t.duration_ms)}</span>
            </div>
            <div class="subagent-item-actions">
              <button class="subagent-item-open" on:click={() => { open = false; onOpenTab(t); }}>日志</button>
              {#if t.status === 'running'}
                <button class="subagent-item-cancel" on:click={() => onKill(t.id)}>中断</button>
              {:else}
                <button class="subagent-item-cancel" on:click={() => onDismiss(t.id)}>忽略</button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  .subagent-modal {
    width: min(560px, 92vw);
  }
  .subagent-modal-count {
    font-size: 12px;
    font-weight: 400;
    color: var(--g5);
  }
  .subagent-list {
    max-height: 55vh;
    overflow-y: auto;
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
  }
  .subagent-empty {
    color: var(--g5);
    font-size: 12px;
    line-height: 1.7;
    padding: 16px 12px;
    text-align: center;
  }
  .subagent-item {
    padding: 8px 12px;
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: 8px;
    position: relative;
  }
  .subagent-item + .subagent-item::before {
    content: '';
    position: absolute;
    top: 0;
    left: 10px;
    right: 10px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .subagent-item-head {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    font-size: 13px;
  }
  .subagent-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--g7);
  }
  .subagent-model {
    flex: 0 1 auto;
    min-width: 0;
    font-size: 11px;
    color: var(--g5);
    font-family: Consolas, monospace;
    max-width: 170px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .subagent-time {
    flex: none;
    font-size: 11px;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .subagent-item-actions {
    flex: none;
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .subagent-dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    animation: subagent-breathe 1.8s ease-in-out infinite;
  }
  .subagent-dot.done {
    background: var(--tint-green-fg);
    box-shadow: 0 0 6px var(--tint-green-fg);
  }
  .subagent-dot.running {
    background: var(--think-live-fg);
    box-shadow: 0 0 6px var(--think-live-fg);
  }
  .subagent-dot.error {
    background: var(--tint-red-fg);
    box-shadow: 0 0 6px var(--tint-red-fg);
  }
  @keyframes subagent-breathe {
    0%, 100% {
      opacity: 0.45;
      transform: scale(0.86);
    }
    50% {
      opacity: 1;
      transform: scale(1.1);
    }
  }
  .subagent-item-cancel,
  .subagent-item-open {
    border-radius: 7px;
    font-size: 11.5px;
    line-height: 1.3;
    padding: 4px 10px;
    cursor: pointer;
    color: var(--g6);
  }
  .subagent-item-cancel:hover {
    color: var(--tint-red-fg);
    border-color: var(--tint-red-fg);
  }
  .subagent-item-open:hover {
    color: var(--tint-blue-fg);
    border-color: var(--tint-blue-fg);
  }
  .bg-tag {
    flex: none;
    font-size: 10.5px;
    padding: 0 5px;
    border-radius: 4px;
    border: 1px solid var(--g3);
    color: var(--g5);
    background: transparent;
  }
</style>
