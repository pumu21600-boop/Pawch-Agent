<script>
  // 输入栏上方「附件 chips + 引用对话 chips + 已引导行」（2026-11-15 阶段 B，自 App.svelte 逐字平移）。
  // 附件数据（pendingAttachments/pendingConvs）与预览/移除落点留根，这里只渲染 + 上行事件。
  // .att-ico 样式现由 ComposerBar.svelte / ComposerChips.svelte / ui.css 维护；fmtBytes 走 lib/format.js。
  import { createEventDispatcher } from 'svelte';
  import { fmtBytes } from '../format.js';
  import { fileTypeIconSvg } from '../fileIcons.js';
  import { isBgTaskWakeMsg } from '../chat.js';
  const dispatch = createEventDispatcher();

  export let pendingAttachments = [];
  export let pendingConvs = [];
  export let pendingFiles = []; // 文件引用 chip（2026-12-11：不再往输入框插 @路径）
  export let pendingAbilities = []; // 能力引用 chip（skill 闪电 / MCP 插头）
  export let guidedList = []; // 当前会话的已引导行（根上按 guided[curKey()] 传）

  // 2026-12-11：会话/文件/能力都挂在 chip 上（图标 + 名称），输入框里不再出现 @ / 前缀。
  // 2026-12-26：附件/引用文件/引用对话（含引用回答）/能力统一合并进同一行容器，不再按类型强制分行。
  $: chipConvs = pendingConvs;
  $: visibleGuidedList = guidedList.filter((g) => !isBgTaskWakeMsg(g?.text));
  $: hasChips = pendingAttachments.length > 0 || pendingFiles.length > 0 || chipConvs.length > 0 || pendingAbilities.length > 0;
</script>

        {#if hasChips}
          <div class="composer-attachments">
            {#each pendingAttachments as att, idx}
              <div
                class="att-chip"
                title={`${att.name} (${fmtBytes(att.size)}) · 点击预览`}
                role="button"
                tabindex="0"
                on:click={() => dispatch('preview', att)}
                on:keydown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    dispatch('preview', att);
                  }
                }}
              >
                {#if att.mime.startsWith('image/')}
                  <img class="att-thumb" src={att.data} alt={att.name} />
                {:else}
                  {@const attIcon = fileTypeIconSvg(att.name)}
                  {#if attIcon}
                    <span class="att-ico att-ft-ico" aria-hidden="true">{@html attIcon}</span>
                  {:else if att.mime.startsWith('video/')}
                    <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="5.5" width="18" height="13" rx="2.5"/><path d="M3 9.5h18M7.5 5.5v4M16.5 5.5v4"/></svg>
                  {:else if att.mime.startsWith('audio/')}
                    <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="7.5" cy="17.5" r="2.5"/><circle cx="17.5" cy="15.5" r="2.5"/><path d="M10 17.5V6l10-2.5V15.5"/></svg>
                  {:else}
                    <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m8 12.5 6.5-6.5a2.8 2.8 0 0 1 4 4L9 19.5a4.5 4.5 0 0 1-6.4-6.4l8.5-8.5"/></svg>
                  {/if}
                {/if}
                <span class="att-name">{att.name}</span>
                <span class="att-size">{fmtBytes(att.size)}</span>
                <button class="att-del" on:click|stopPropagation={() => dispatch('rmatt', idx)} title="移除" aria-label="移除"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
              </div>
            {/each}
            {#each pendingFiles as f (f.path)}
              {@const fIcon = fileTypeIconSvg(f.path)}
              <div
                class="att-chip"
                title={typeof f.size === 'number' ? `${f.path} (${fmtBytes(f.size)}) · 点击预览` : `引用文件：${f.path} · 点击预览`}
                role="button"
                tabindex="0"
                on:click={() => dispatch('previewfile', f.path)}
                on:keydown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    dispatch('previewfile', f.path);
                  }
                }}
              >
                {#if fIcon}
                  <span class="att-ico att-ft-ico" aria-hidden="true">{@html fIcon}</span>
                {:else}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M7 3.5h6.5L18 8v12.5H7z"/><path d="M13.5 3.5V8H18"/></svg>
                {/if}
                <span class="att-name">{f.path.split(/[\\/]/).pop()}</span>
                {#if typeof f.size === 'number'}
                  <span class="att-size">{fmtBytes(f.size)}</span>
                {/if}
                <button class="att-del" on:click|stopPropagation={() => dispatch('rmfile', f.path)} title="移除" aria-label="移除"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
              </div>
            {/each}
            {#each chipConvs as cv}
              <!-- kind='quote' = 引用某条回答（与引用对话同一套 chip/发送拼块） -->
              <div
                class="att-chip conv-chip"
                title={cv.kind === 'quote'
                  ? `引用回答：${cv.title}（发送时拼进消息正文）`
                  : `引用对话：${cv.title}（发送时拼进消息正文${cv.omitted ? '，只保留最近部分' : ''}）`}
              >
                {#if cv.kind === 'quote'}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="currentColor"><path d="M6.5 5.5C4.6 5.5 3 7.1 3 9c0 1.9 1.6 3.5 3.5 3.5.3 0 .6 0 .9-.1-.6 1.9-2 3.3-3.9 3.9l.6 1.8c3.4-1.1 5.6-4 5.6-7.6V9c0-1.9-1.6-3.5-3.5-3.5Z"/><path d="M17.5 5.5C15.6 5.5 14 7.1 14 9s1.6 3.5 3.5 3.5c.3 0 .6 0 .9-.1-.6 1.9-2 3.3-3.9 3.9l.6 1.8c3.4-1.1 5.6-4 5.6-7.6V9c0-1.9-1.6-3.5-3.5-3.5Z"/></svg>
                  <span class="att-name">回答 · {cv.title}</span>
                {:else}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 5.5h8.5a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H9l-3.5 2.5V13.5h-1a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2Z"/><path d="M16 9.5h2.5a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H18v2.5L14.5 17H13a2 2 0 0 1-2-2"/></svg>
                  <span class="att-name">{cv.title}</span>
                {/if}
                <button class="att-del" on:click={() => dispatch('rmconv', cv.id)} title="移除" aria-label="移除"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
              </div>
            {/each}
            {#each pendingAbilities as a (a.ref)}
              <div class="att-chip" title={a.ref}>
                {#if a.kind === 'plugin' && a.icon}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{@html a.icon}</svg>
                {:else if a.kind === 'plugin' || (a.ref && a.ref.startsWith('/wasm__'))}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/></svg>
                {:else if a.kind === 'mcp'}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 21.5v-4.5"/><path d="M9 8V3M15 8V3"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/></svg>
                {:else}
                  <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/><path d="M10 2v7l2.5-1.8L15 9V2"/></svg>
                {/if}
                <span class="att-name">{a.name}</span>
                <button class="att-del" on:click={() => dispatch('rmability', a.ref)} title="移除" aria-label="移除"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
              </div>
            {/each}
          </div>
        {/if}
        {#if visibleGuidedList.length > 0}
          <!-- 已引导标记（2026-10-22）：静默提示,不占对话气泡位;本轮结束自动消失 -->
          <div class="guided-row">
            {#each visibleGuidedList as g, gi}
              <span class="guided-chip" title={`不打断当前操作,跑完这步就并入:${g.text}`}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 2 11 13"/><path d="M22 2 15 22l-4-9-9-4Z"/></svg>
                已引导 · {g.text.length > 40 ? g.text.slice(0, 40) + '…' : g.text}
                <button
                  class="guided-x"
                  title="移除这条提示"
                  aria-label="移除这条提示"
                  on:click={() => dispatch('rmguided', gi)}
                ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
              </span>
            {/each}
          </div>
        {/if}

<style>
  .att-del svg {
    width: 13px;
    height: 13px;
    display: block;
  }
  /* 「已引导」静默提示（输入区上方，本轮结束消失） */
  .guided-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding: 2px 2px 6px;
  }
  .guided-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    padding: 3px 10px;
    border-radius: 10px;
    font-size: 12px;
    color: var(--ref-fg);
    background: transparent;
    border: 1px solid var(--ref-fg);
  }
  .guided-chip > svg {
    width: 12px;
    height: 12px;
    flex: none;
  }
  .guided-x {
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: inherit;
    opacity: 0.55;
    cursor: pointer;
    flex: none;
  }
  .guided-x:hover {
    opacity: 1;
    background: transparent;
  }
  .guided-x svg {
    width: 10px;
    height: 10px;
  }
  /* 待发送附件条 */
  .composer-attachments {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 8px 12px 6px;
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .att-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    box-sizing: border-box;
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 8px;
    padding: 0 9px;
    font-size: 12px;
    line-height: 1.25;
    color: var(--tint-blue-fg);
    max-width: 240px;
    cursor: pointer; /* 点击打开预览（2026-11-10） */
  }
  .att-chip:hover {
    border-color: var(--g5);
  }
  .att-thumb {
    width: 20px;
    height: 20px;
    flex: none;
    object-fit: cover;
    border-radius: 4px;
  }
  .att-ft-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .att-ft-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .att-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 120px;
  }
  .att-size {
    flex: none;
    white-space: nowrap;
    font-size: 10.5px;
    color: var(--g5);
  }
  .att-del {
    flex: none;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
    font-size: 11px;
    padding: 0 2px;
    line-height: 1;
  }
  .att-del:hover {
    color: var(--tint-red-fg);
  }
  /* 引用对话/回答的 chip：文字与图标走 --ref-fg，与输入框里的 /引用、@引用 同一口径
     （2026-12-06 橙转蓝） */
  .conv-chip {
    color: var(--ref-fg);
  }
  .conv-chip .att-ico {
    color: var(--ref-fg);
  }
  .conv-chip .att-name {
    max-width: 200px;
  }
  .att-ico {
    width: 15px;
    height: 15px;
    flex: none;
    color: var(--g6);
  }
</style>




