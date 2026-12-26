<script>
  // 右侧面板「产物」标签（2026-11-14 阶段 A 第一片，自 App.svelte 逐字平移）。
  // 数据与动作留根：文件清单/选中态/预览缓存在根，这里只渲染 + 上行事件。
  // 2026-12-06：改成时间线同款「大框 + 条目分隔线」，行可展开内联预览。
  import { createEventDispatcher } from 'svelte';
  import PreviewPane from './PreviewPane.svelte';
  import { previewKind } from './preview.js';
  import { fileTypeIconSvg } from '../fileIcons.js';
  import { scrollFade } from '../scrollFade.js';
  const dispatch = createEventDispatcher();

  export let loading = false;
  export let files = []; // [{ path }]
  export let note = ''; // 空态文案（读取失败/无产物原因）
  export let backfilled = false; // 旧会话回溯提示
  export let selPath = ''; // 选中行（选中态归根：右键菜单动作要拿它）
  export let previewCache = {}; // 根上的 rpPreviewCache（展开时读同一份缓存）

  // 渲染上限：账本里躺几千条时逐行 <button> 会拖死右栏。噪声路径（venv 等）已在
  // 后端账本侧过滤，这里兜底正当的大批量产物：只渲染最新 400 条，头上给一句总数。
  // files 按首次记录顺序（旧在前新在后），保尾 = 保最新。
  const RP_MAX_RENDER = 400;
  $: shown = files.length > RP_MAX_RENDER ? files.slice(-RP_MAX_RENDER) : files;
  $: overflow = files.length - shown.length;

  let expanded = '';
  // 切会话/产物刷新后，展开的那条可能已经不在了
  $: if (expanded && !shown.some((f) => f.path === expanded)) expanded = '';
  const TALL_KINDS = ['image', 'pdf', 'docx', 'xlsx', 'pptx', 'media'];

  function toggle(path) {
    dispatch('select', path);
    if (expanded === path) {
      expanded = '';
      return;
    }
    expanded = path;
    // 预览内容由根加载（复用文件预览的同一份缓存，不在面板里另拉一份）
    dispatch('expandpreview', path);
  }

  function rowContext(e, path) {
    // 拦下冒泡：根上的微调右键（onMicroContext）不能再抢这个事件
    e.preventDefault();
    e.stopPropagation();
    dispatch('select', path);
    dispatch('artmenu', { e, path });
  }
</script>

{#if loading}
  <div class="trace-empty">加载中…</div>
{:else if !files.length}
  <div class="rp-empty">{note || '本会话还没有产物。agent 改到过的工作区文件会列在这里。'}</div>
{:else}
  <div class="af-list">
    {#each shown as f (f.path)}
      {@const afIcon = fileTypeIconSvg(f.path)}
      <!-- 单击展开/收起内联预览，双击仍在预览标签中打开（右键菜单保留） -->
      <div class="af-row">
        <button
          class="af-head"
          class:sel={expanded === f.path}
          title={f.path}
          on:click={() => toggle(f.path)}
          on:dblclick={() => dispatch('preview', f.path)}
          on:contextmenu={(e) => rowContext(e, f.path)}
        >
          {#if afIcon}
            <span class="af-ico" aria-hidden="true">{@html afIcon}</span>
          {:else}
            <svg class="af-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 3.5h6.5L18 8v12.5H7z" /><path d="M13.5 3.5V8H18" /></svg>
          {/if}
          <span class="af-path">{f.path}</span>
          <svg class="caret" class:open={expanded === f.path} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><path d="m9 6 6 6-6 6" /></svg>
        </button>
        {#if expanded === f.path}
          {@const isTall = TALL_KINDS.includes(previewKind(f.path))}
          <div class="af-prev-wrap">
            <div class="af-prev" class:tall={isTall} class:scroll-fade={!isTall} use:scrollFade={{ disabled: isTall }}>
              <PreviewPane path={f.path} entry={previewCache[f.path] || { loading: true }} embedded />
            </div>
          </div>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  /* 与 App.svelte 同名类保持同步：.trace-empty/.rp-empty 是 git/ext 等面板共用类，
     那边原件还在；.rp-note 家族为本面板特有，已从 App 迁入此处。 */
  .trace-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12px;
  }
  .rp-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.7;
    padding: 0 16px;
  }
  /* .rp-note 源里有两层同名定义（黄底提示条 + 灰字覆盖），级联结果才是原貌——两份都搬 */
  .rp-note {
    flex: none;
    margin: 0 0 6px;
    padding: 6px 10px;
    border-radius: 6px;
    background: var(--tint-yellow-bg, #3a3417);
    color: var(--tint-yellow-fg, #e8d47f);
    font-size: 12px;
  }
  .rp-note {
    color: var(--g5);
    font-size: 11.5px;
    padding: 4px 10px 6px;
    background: transparent;
    border-bottom: 1px solid var(--g2);
    margin-bottom: 4px;
  }
  /* 提示行 + 刷新：刷新永远贴在提示文字最右 */
  .af-bar {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    flex: none;
  }
  .af-notes {
    flex: 1;
    min-width: 0;
  }
  .af-refresh {
    flex: none;
    width: 24px;
    height: 24px;
    margin-top: 1px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .af-refresh:hover {
    color: var(--g7);
  }
  .af-refresh .refresh-glyph {
    font-size: 14px;
    line-height: 1;
  }
  /* 产物列表：一个大框，文件之间用分隔线（和时间线/设置页同口径） */
  .af-list {
    border: 1.5px solid var(--g3);
    border-radius: 10px;
    overflow: hidden;
    flex: none;
  }
  .af-row {
    position: relative;
    flex: none;
    contain: layout style;
  }
  .af-row + .af-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
    pointer-events: none;
  }
  .af-head {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 8px 12px;
    border: 0;
    background: transparent;
    color: var(--g7);
    font-family: Consolas, monospace;
    font-size: 13px;
    cursor: pointer;
    text-align: left;
  }
  .af-head:hover {
    background: transparent;
    color: var(--g7);
  }
  .af-head.sel {
    /* 选中只提亮文字，不铺背景；蓝色与侧栏/其它面板统一 */
    background: transparent;
    color: var(--ref-fg);
    font-weight: 600;
  }
  .af-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .af-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .af-path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .af-head .caret {
    flex: none;
    color: var(--g5);
    transition: transform 0.15s;
  }
  .af-head .caret.open {
    transform: rotate(90deg);
    color: var(--g7);
  }
  /* 内联预览：外层绘制羽化顶部分隔线，内层固定最大高度 + 上下边缘柔淡遮罩 */
  .af-prev-wrap {
    position: relative;
  }
  .af-prev-wrap::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .af-prev {
    margin: 0 12px;
    padding: 6px 0 10px;
    max-height: 448px;
    overflow: auto;
    --fade-size: 28px;
  }
  .af-prev.tall {
    height: 512px;
    max-height: 512px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
</style>
