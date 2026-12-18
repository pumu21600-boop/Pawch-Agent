<script>
  import { glideIndicator } from '../glide.js';
  import { backdropClose } from '../dom.js';

  export let statsModal = null;
  export let statsTab = 'source';
  export let fmtTokUnit = (n) => (n == null ? '—' : String(n));
  export let fmtMs = (ms) => (ms == null ? '—' : `${ms}ms`);
</script>

{#if statsModal}
  <!-- 输出数据（2026-10-26）：这条回复从哪来、多快、多少 token -->
  <div class="modal-backdrop" use:backdropClose={() => (statsModal = null)}>
    <div class="modal stats-modal" on:click|stopPropagation>
      <div class="modal-tabs-bar">
        <div class="ctx-tabs glide-tabs" use:glideIndicator>
          <button class="ctx-tab" class:active={statsTab === 'source'} on:click={() => (statsTab = 'source')}>模型与来源</button>
          <button class="ctx-tab" class:active={statsTab === 'tokens'} on:click={() => (statsTab = 'tokens')}>Token 用量</button>
          <button class="ctx-tab" class:active={statsTab === 'other'} on:click={() => (statsTab = 'other')}>其他</button>
        </div>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={() => (statsModal = null)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="stats-body">
        {#if statsTab === 'source'}
          <div class="stats-box">
            <div class="stats-row"><span class="stats-k">模型</span><span class="stats-v">{statsModal.stats?.model || '—'}</span></div>
            <div class="stats-row"><span class="stats-k">来源配置</span><span class="stats-v">{statsModal.stats?.config || '—'}</span></div>
            <div class="stats-row"><span class="stats-k">供应商</span><span class="stats-v">{statsModal.stats?.provider_id || '—'}</span></div>
          </div>
        {:else if statsTab === 'tokens'}
          <div class="stats-box">
            <div class="stats-row"><span class="stats-k">输入</span><span class="stats-v">{fmtTokUnit(statsModal.stats?.prompt_tokens)}</span></div>
            <div class="stats-row"><span class="stats-k">输出</span><span class="stats-v">{fmtTokUnit(statsModal.stats?.completion_tokens)}</span></div>
            <div class="stats-row"><span class="stats-k">缓存输入</span><span class="stats-v">{fmtTokUnit(statsModal.stats?.cached_tokens)}</span></div>
          </div>
        {:else}
          <div class="stats-box">
            <div class="stats-row"><span class="stats-k">首 token 延迟</span><span class="stats-v">{fmtMs(statsModal.stats?.ttft_ms)}</span></div>
            <div class="stats-row"><span class="stats-k">输出耗时</span><span class="stats-v" title="首包到达 → 本次输出结束（含思考与工具参数）">{fmtMs(statsModal.stats?.decode_ms)}</span></div>
            <div class="stats-row"><span class="stats-k">输出速度</span><span class="stats-v" title="输出 tokens ÷ 输出耗时（同一口径，含思考与工具参数）">{statsModal.stats?.completion_tokens && statsModal.stats?.decode_ms ? (statsModal.stats.completion_tokens / (statsModal.stats.decode_ms / 1000)).toFixed(1) + ' tps' : '—'}</span></div>
            <div class="stats-row"><span class="stats-k">缓存命中率</span><span class="stats-v">{statsModal.stats?.prompt_tokens > 0 && statsModal.stats?.cached_tokens != null ? ((statsModal.stats.cached_tokens / statsModal.stats.prompt_tokens) * 100).toFixed(1) + '%' : '—'}</span></div>
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .stats-modal {
    width: min(460px, 92vw);
  }
  .stats-body {
    display: flex;
    flex-direction: column;
    gap: 15px;
    padding: 2px 0 0;
  }
  .stats-sec {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .stats-sec-title {
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .stats-box {
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    overflow: hidden;
  }
  .stats-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    padding: 9px 12px;
    position: relative;
  }
  .stats-row + .stats-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
  }
  .stats-k {
    flex: none;
    font-size: 13px;
    color: var(--g7);
  }
  .stats-v {
    min-width: 0;
    text-align: right;
    font-size: 13px;
    font-weight: 600;
    color: var(--g7);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
</style>
