<script>
  import { glideIndicator } from '../glide.js';
  import { backdropClose } from '../dom.js';
  import { fileTypeIconSvg } from '../fileIcons.js';

  export let open = false;
  export let ctxTab = 'conv';
  export let ctxQuery = '';
  export let ctxSessionsLoading = false;
  export let ctxSessions = [];
  export let ctxLoading = false;
  export let ctxFiles = [];
  export let ctxMsg = '';
  export let loadCtxSessions = () => {};
  export let pickCtxSession = () => {};
  export let pickCtxFile = () => {};
</script>

{#if open}
  <div class="modal-backdrop" use:backdropClose={() => (open = false)}>
    <div class="modal ctx-modal" on:click|stopPropagation>
      <div class="modal-tabs-bar">
        <div class="ctx-tabs glide-tabs" use:glideIndicator>
          <button class="ctx-tab" class:active={ctxTab === 'conv'} on:click={() => { ctxTab = 'conv'; loadCtxSessions(); }}>对话</button>
          <button class="ctx-tab" class:active={ctxTab === 'files'} on:click={() => (ctxTab = 'files')}>文件</button>
        </div>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={() => (open = false)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="ctx-search-box">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>
        <input class="ctx-search" bind:value={ctxQuery} />
      </div>
      {#if ctxTab === 'conv'}
        <div class="ctx-file-list">
          {#if ctxSessionsLoading}
            <div class="trace-empty">加载中…</div>
          {:else}
            {#each ctxSessions.filter((s) => !ctxQuery || (s.title || '').toLowerCase().includes(ctxQuery.toLowerCase())) as s (s.id)}
              <button class="ctx-file ctx-file-conv" on:click={() => pickCtxSession(s)}>
                <svg class="ctx-row-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 5.5h8.5a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H9l-3.5 2.5V13.5h-1a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2Z"/><path d="M16 9.5h2.5a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H18v2.5L14.5 17H13a2 2 0 0 1-2-2"/></svg>
                <span class="ctx-conv-meta">
                  <span class="ctx-conv-title">{s.title || s.id}</span>
                  <span class="ctx-conv-ts">{(s.updated_at || '').slice(0, 16).replace('T', ' ')}</span>
                </span>
              </button>
            {:else}
              <div class="menu-empty">{ctxQuery ? '没有匹配的对话' : '当前工作区还没有别的对话'}</div>
            {/each}
          {/if}
        </div>
      {:else}
        <div class="ctx-file-list">
          {#if ctxLoading}
            <div class="trace-empty">加载中…</div>
          {:else}
            {#each ctxFiles.filter((f) => !ctxQuery || f.toLowerCase().includes(ctxQuery.toLowerCase())) as f (f)}
              {@const ctxIcon = fileTypeIconSvg(f)}
              <button class="ctx-file ctx-file-item" on:click={() => pickCtxFile(f)}>
                {#if ctxIcon}
                  <span class="ctx-row-ico ctx-ft-ico" aria-hidden="true">{@html ctxIcon}</span>
                {:else}
                  <svg class="ctx-row-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M7 3.5h6.5L18 8v12.5H7z"/><path d="M13.5 3.5V8H18"/></svg>
                {/if}
                <span class="ctx-file-path">{f}</span>
              </button>
            {:else}
              <div class="menu-empty">没有匹配的文件</div>
            {/each}
          {/if}
        </div>
      {/if}
      {#if ctxMsg}<div class="menu-empty">{ctxMsg}</div>{/if}
    </div>
  </div>
{/if}

<style>
  /* 对话行：块级上下两行——标题一行（超长省略），
     时间一行小字。不再用行内 flex（挤压问题反复踩） */
  .ctx-file-conv {
    display: block;
    padding: 7px 10px;
    font-family: inherit;
  }
  .ctx-conv-title {
    display: block;
    width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    line-height: 1.45;
  }
  .ctx-conv-ts {
    display: block;
    margin-top: 1px;
    font-size: 11px;
    line-height: 1.3;
    color: var(--g5);
  }
  .ctx-modal {
    width: min(600px, 92vw);
    height: 70vh;
    display: flex;
    flex-direction: column;
    gap: 10px;
    /* 浅色下弹窗描边要黑，别用近白的 --g3 */
    border-color: #1a1a1a;
  }
  :global([data-theme='dark']) .ctx-modal {
    border-color: var(--g4);
  }
  .ctx-search-box {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 32px;
    padding: 0 9px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 8px;
    color: var(--g5);
  }
  .ctx-search-box:focus-within {
    border-color: var(--g6);
  }
  .ctx-search-box svg {
    width: 14px;
    height: 14px;
    flex: none;
  }
  .ctx-search {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g7);
    font-size: 13px;
    outline: none;
  }
  .ctx-file-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
  }
  .ctx-file {
    display: block;
    width: 100%;
    text-align: left;
    padding: 9px 12px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--g7);
    font-family: Consolas, monospace;
    font-size: 13px;
    line-height: 1.5;
    cursor: pointer;
    flex-shrink: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    position: relative;
  }
  .ctx-file + .ctx-file::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
  }
  .ctx-file-item,
  .ctx-file-conv {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .ctx-row-ico {
    width: 15px;
    height: 15px;
    flex: none;
    color: var(--g5);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .ctx-ft-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .ctx-conv-meta {
    display: block;
    flex: 1;
    min-width: 0;
  }
  .ctx-file-path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ctx-file:hover {
    background: transparent;
    color: var(--g7);
  }
</style>
