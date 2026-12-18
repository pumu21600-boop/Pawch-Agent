<script>
  import { backdropClose } from '../dom.js';
  export let open = false;
  export let rows = [];
  export let subagentStatusText = (s) => s || '';
  export let fmtSubagentTime = () => '';
  export let openSubagentTab = () => {};
  export let cancelSubagent = () => {};
  export let dismissSubagentDispatch = () => {};
</script>

{#if open}
  <!-- 子代理回看面板：居中小弹窗（与插件制作器同款形态，不落侧边栏）。
       行内信息 = 实时事件（本页）+ GET /api/subagents 历史（跑完的/刷新前的） -->
  <div class="modal-backdrop" use:backdropClose={() => (open = false)}>
    <div class="modal subagent-modal" on:click|stopPropagation>
      <div class="modal-tabs-bar">
        <span class="subagent-modal-count">{rows.length} 次派发</span>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={() => (open = false)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="subagent-list">
        {#if !rows.length}
          <div class="subagent-empty">
            本会话还没有派发过子代理。模型遇到可并行的独立调研、多方案对比、批量同类小任务时会自动派发——
            子代理跑在独立会话里，最终结论作为工具结果回到主对话，成本记在本任务上。
          </div>
        {/if}
        {#each rows as d (d.dispatch)}
          <div class="subagent-item">
            <div class="subagent-item-head">
              {#if d.status === 'done'}
                <span class="subagent-dot done" title="已完成" aria-label="已完成"></span>
              {:else if d.status === 'running' || d.status === 'queued'}
                <span class="subagent-dot running" title={subagentStatusText(d.status)} aria-label={subagentStatusText(d.status)}></span>
              {:else}
                <span class="subagent-dot error" title={subagentStatusText(d.status)} aria-label={subagentStatusText(d.status)}></span>
              {/if}
              <span class="subagent-label">{d.label}</span>
              {#if d.model}<span class="subagent-model" title={d.model}>{d.model}</span>{/if}
              {#if d.started_at}<span class="subagent-time">{fmtSubagentTime(d.started_at)}</span>{/if}
            </div>
            <div class="subagent-item-actions">
              {#if d.status === 'queued' || d.status === 'running'}
                <button class="subagent-item-open" on:click={() => { open = false; openSubagentTab(d); }}>打开</button>
                <button class="subagent-item-cancel" on:click={() => cancelSubagent(d.dispatch)}>中断</button>
              {:else}
                <button class="subagent-item-open" on:click={() => { open = false; openSubagentTab(d); }}>打开</button>
                <button class="subagent-item-cancel" on:click={() => dismissSubagentDispatch(d.dispatch)}>忽略</button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  .subagent-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--g7);
  }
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
</style>
