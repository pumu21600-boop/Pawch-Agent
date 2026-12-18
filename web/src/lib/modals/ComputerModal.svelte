<script>
  import { backdropClose } from '../dom.js';
  export let open = false;
  export let computerLog = [];
  export let computerOpenShots = {};
  export let shotPathOf = () => '';
  export let toggleComputerShot = () => {};
  export let closeComputerPanel = () => {};
</script>

{#if open}
  <!-- 操作电脑面板（第 4 轮）：居中小弹窗。动作流水按会话存在前端（computerLog），
       只显示当前会话这一份；截图按条从 /api/workspace/raw 直出 -->
  <div class="modal-backdrop" use:backdropClose={closeComputerPanel}>
    <div class="modal computer-modal" on:click|stopPropagation>
      <div class="modal-tabs-bar">
        <span class="subagent-modal-count">{computerLog.length} 个动作</span>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={closeComputerPanel}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="computer-body">
        <div class="computer-log">
          {#each computerLog as a, i}
            <div class="computer-log-item">
              {#if shotPathOf(a)}
                <!-- 截图条目：默认只留一行字，点开才加载这张图（不常驻） -->
                <button
                  class="computer-log-row shot"
                  on:click={() => toggleComputerShot(i)}
                  title={computerOpenShots[i] ? '收起截图' : '展开看这张截图'}
                >
                  <span class="clr-text">{a}</span>
                  <span class="clr-more">{computerOpenShots[i] ? '收起 ▲' : '看图 ▼'}</span>
                </button>
                {#if computerOpenShots[i]}
                  <img
                    class="computer-shot-img"
                    src={`/api/workspace/raw?path=${encodeURIComponent(shotPathOf(a))}`}
                    alt="操作时的屏幕截图"
                    loading="lazy"
                  />
                {/if}
              {:else}
                <div class="computer-log-row">{a}</div>
              {/if}
            </div>
          {:else}
            <div class="computer-empty">还没有操作动作</div>
          {/each}
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .subagent-modal-count {
    font-size: 12px;
    font-weight: 400;
    color: var(--g5);
  }
  .computer-modal {
    width: min(640px, 92vw);
  }
  .computer-body {
    margin-top: 4px;
    min-height: 240px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .computer-empty {
    color: var(--g5);
    font-size: 12px;
    padding: 24px;
    text-align: center;
    line-height: 1.7;
  }
  .computer-log {
    max-height: 50vh;
    overflow-y: auto;
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
  }
  .computer-log-item {
    display: flex;
    flex-direction: column;
  }
  .computer-log-item + .computer-log-item {
    border-top: 1px solid var(--settings-nav-line);
  }
  .computer-log-row {
    font-size: 13px;
    color: var(--g7);
    font-family: inherit;
    padding: 9px 12px;
    background: transparent;
    border-radius: 0;
    word-break: break-all;
    text-align: left;
    border: none;
    cursor: default;
  }
  /* 截图条目可点（展开/收起） */
  .computer-log-row.shot {
    cursor: pointer;
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .computer-log-row.shot:hover {
    color: var(--g7);
  }
  .clr-text {
    flex: 1;
    min-width: 0;
  }
  .clr-more {
    flex: none;
    color: var(--g6);
    font-size: 10.5px;
    white-space: nowrap;
  }
  .computer-shot-img {
    max-width: 100%;
    max-height: 46vh;
    display: block;
    border: 1px solid var(--g3);
    border-radius: 8px;
    margin: 0 2px 4px;
  }
</style>
