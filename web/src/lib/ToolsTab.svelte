<script>
  import { toolIcon } from './chat.js';

  export let tab = '';
  export let builtin = [];
  export let external = [];
  export let onToggle = () => {};

  $: builtinList = builtin || [];
  $: externalList = external || [];
  $: enabledBuiltinCount = builtinList.filter((item) => item.enabled).length;
  $: enabledExternalCount = externalList.filter((item) => item.enabled).length;

  function iconKeyFor(item) {
    if (item.source === 'mcp') return 'mcp';
    if (item.source === 'wasm') return 'wasm';
    const map = {
      read_file: 'read',
      write_file: 'write',
      edit_file: 'edit',
      index: 'search',
      shell: 'terminal',
      task: 'task',
      web_search: 'web_search',
      web_fetch: 'web_fetch',
      todo: 'list',
      ask: 'help',
      memory: 'memory',
      subagent: 'bot',
      browser: 'browser',
      computer: 'screen',
      android: 'android',
      self_status: 'status',
      auto: 'auto',
      manage: 'settings',
    };
    return map[item.name] || 'tool';
  }
</script>

{#if tab === 'tools'}
  <div class="tools-tab">
    <section class="g-sec">
      <div class="g-sec-head">
        <span class="g-sec-title">内置工具</span>
        <span class="g-sec-meta">已启用 {enabledBuiltinCount} / {builtinList.length}</span>
      </div>
      <div class="g-box">
        {#if builtinList.length === 0}
          <div class="tools-empty">暂无内置工具</div>
        {:else}
          {#each builtinList as item (item.name)}
            <div class="g-item tool-row" class:off={!item.enabled}>
              <span class="tool-ico" aria-hidden="true">{@html toolIcon(iconKeyFor(item))}</span>
              <div class="tool-info">
                <div class="tool-head">
                  <span class="tool-title"><span class="tool-id">{item.name}</span><span class="tool-sep">-</span><span class="tool-label">{item.label || item.name}</span></span>
                </div>
                <div class="tool-desc" title={item.description}>{item.brief || item.description}</div>
              </div>
              <button
                class="switch"
                class:on={item.enabled}
                role="switch"
                aria-checked={item.enabled}
                aria-label={`${item.label || item.name}开关`}
                on:click={() => onToggle(item.name, !item.enabled)}
              >
                <span class="knob"></span>
              </button>
            </div>
          {/each}
        {/if}
      </div>
    </section>

    <section class="g-sec">
      <div class="g-sec-head">
        <span class="g-sec-title">外部工具</span>
        <span class="g-sec-meta">已启用 {enabledExternalCount} / {externalList.length}</span>
      </div>
      <div class="g-box">
        {#if externalList.length === 0}
          <div class="tools-empty">暂无外部工具总开关</div>
        {:else}
          {#each externalList as item (item.name)}
            <div class="g-item tool-row" class:off={!item.enabled}>
              <span class="tool-ico" aria-hidden="true">{@html toolIcon(iconKeyFor(item))}</span>
              <div class="tool-info">
                <div class="tool-head">
                  <span class="tool-title"><span class="tool-id">{item.name}</span><span class="tool-sep">-</span><span class="tool-label">{item.label || item.name}</span></span>
                </div>
                <div class="tool-desc" title={item.description}>{item.brief || item.description || '外部扩展工具'}</div>
              </div>
              <button
                class="switch"
                class:on={item.enabled}
                role="switch"
                aria-checked={item.enabled}
                aria-label={`${item.label || item.name}开关`}
                on:click={() => onToggle(item.name, !item.enabled)}
              >
                <span class="knob"></span>
              </button>
            </div>
          {/each}
        {/if}
      </div>
    </section>
  </div>
{/if}

<style>
  .tools-tab {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .g-sec {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .g-sec-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }
  .g-sec-title {
    font-size: 13px;
    color: var(--g6);
    font-weight: 600;
    letter-spacing: 0.02em;
  }
  .g-sec-meta {
    font-size: 11.5px;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .g-box {
    border: 1.5px solid var(--g3);
    border-radius: 10px;
    padding: 0 12px;
    background: transparent;
  }
  .g-item {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 0;
  }
  .g-item + .g-item::before {
    content: '';
    position: absolute;
    top: 0;
    left: 2px;
    right: 2px;
    height: 1px;
    background: var(--divider-fade);
  }
  .tool-row.off .tool-label,
  .tool-row.off .tool-desc,
  .tool-row.off .tool-ico {
    opacity: 0.52;
  }
  .tool-ico {
    flex: none;
    width: 16px;
    height: 16px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--g6);
  }
  .tool-ico :global(svg) {
    width: 15px;
    height: 15px;
  }
  .tool-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .tool-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
  }
  .tool-title {
    font-size: 13px;
    font-weight: 500;
    color: var(--g7);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tool-id {
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
    font-size: 12.5px;
    color: var(--g7);
  }
  .tool-sep {
    color: var(--g5);
    margin: 0 2px;
  }
  .tool-label {
    font-size: 13px;
    font-weight: 500;
    color: var(--g7);
  }
  .tool-desc {
    font-size: 11.5px;
    color: var(--g5);
    line-height: 1.4;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tools-empty {
    padding: 18px 4px;
    text-align: center;
    font-size: 12.5px;
    color: var(--g5);
  }
</style>
