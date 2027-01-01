<script>
  // 右侧面板「文件预览」标签（2026-11-14 阶段 A-2，自 App.svelte 逐字平移）。
  // 预览内容/编辑态由根的 rpPreviewCache 持有，这里按 entry 渲染 + 上行动作事件；
  // 编辑/保存/刷新的写逻辑位于 web/src/lib/panel/rightPanelController.ts（rpSet/savePreview/cancelEditPreview/startEditPreview）。
  import { createEventDispatcher } from 'svelte';
  import { previewKind, previewTruncated, extOf, buildPreviewDiffRows, parseUnifiedDiffRows, extractToolAnchorLines } from './preview.js';
  import { docxPreview, pptxPreview, xlsxPreview } from './officePreview.js';
  import { fileTypeIconSvg } from '../fileIcons.js';
  import { scrollFade } from '../scrollFade.js';
  const dispatch = createEventDispatcher();

  function findDiffAnchorEl(root, diffTool) {
    const { addLines, delLines } = extractToolAnchorLines(diffTool);
    if (addLines.length) {
      const adds = [...root.querySelectorAll('.rp-dl-add .rp-dtx')];
      for (const needle of addLines) {
        const hit = adds.find((el) => (el.textContent || '').replace(/^\+\s?/, '').trim() === needle)
          || adds.find((el) => (el.textContent || '').includes(needle));
        if (hit) return hit.closest('.rp-dl');
      }
    }
    if (delLines.length) {
      const dels = [...root.querySelectorAll('.rp-dl-del .rp-dtx')];
      for (const needle of delLines) {
        const hit = dels.find((el) => (el.textContent || '').replace(/^-\s?/, '').trim() === needle)
          || dels.find((el) => (el.textContent || '').includes(needle));
        if (hit) return hit.closest('.rp-dl');
      }
    }
    return null;
  }

  function scrollFirstDiff(node, param) {
    let lastKey = '';
    const run = (p) => {
      const key = p ? `${p.seq || 0}:${p.hasUnified ? 1 : 0}` : '';
      if (!key || key === lastKey) return;
      lastKey = key;
      const dt = p.diffTool;
      // 完整文件 diff（Git 面板/本任务改动「审查改动」、整轮改动摘要、write_file）
      // 一律从顶部开始看；actual scroll container 是 node（.rp-preview-diff）自身。
      const startAtTop =
        !dt ||
        dt.name === 'git' ||
        dt.name === 'write_file' ||
        dt.fromTurnSummary ||
        (Array.isArray(dt.diffIds) && dt.diffIds.length > 1);
      if (startAtTop) {
        node.scrollTop = 0;
        return;
      }
      const target = findDiffAnchorEl(node, dt);
      if (target) {
        target.scrollIntoView({ block: 'center', behavior: 'smooth' });
      } else {
        node.scrollTop = 0;
      }
    };
    requestAnimationFrame(() => run(param));
    return {
      update(nextParam) {
        requestAnimationFrame(() => run(nextParam));
      },
    };
  }

  export let path = ''; // 工作区相对路径（=预览标签的 t.path）
  export let entry = {}; // rpPreviewCache[path] || {}：{ loading, error, content, editing, draft, editNote, saving, savedAt }
  export let embedded = false; // 产物面板内联展开：只渲染内容，不渲染路径/缩放/编辑这一行
  export let isGitRepo = false; // 工作区是否在 git 仓库中（有单次 diff 时提供「转到 git」入口看汇总改动）

  const MEDIA_VIDEO = ['mp4', 'm4v', 'webm', 'mov'];
  const rawSrc = (p) => `/api/workspace/raw?path=${encodeURIComponent(p)}`;

  function splitPath(p) {
    const s = String(p || '');
    const idx = Math.max(s.lastIndexOf('/'), s.lastIndexOf('\\'));
    if (idx < 0) return { dir: '', name: s };
    return { dir: s.slice(0, idx + 1), name: s.slice(idx + 1) };
  }
  $: pathParts = splitPath(path);
  $: previewIcon = fileTypeIconSvg(path);

  // 预览缩放：50%–250%，10% 步进；切文件回到 100%
  let zoom = 1;
  let zoomPath = '';
  let imgWrapW = 0;
  let imgWrapH = 0;
  $: if (path !== zoomPath) {
    zoomPath = path;
    zoom = 1;
  }
  function setZoom(next) {
    zoom = Math.min(2.5, Math.max(0.5, Math.round(next * 10) / 10));
  }

  // —— PDF 预览：PDF.js canvas（2026-12-05 去 iframe；纯预览，自适应宽度）——
  async function renderPdfInto(node, path) {
    const my = ++node._pdfToken;
    node.textContent = '渲染中…';
    try {
      const pdfjs = await import('pdfjs-dist');
      const worker = await import('pdfjs-dist/build/pdf.worker.min.mjs?url');
      pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
      const pdf = await pdfjs.getDocument({ url: rawSrc(path), withCredentials: true }).promise;
      if (my !== node._pdfToken) {
        pdf.destroy();
        return;
      }
      node.textContent = '';
      const width = Math.max(320, node.clientWidth - 8);
      for (let i = 1; i <= pdf.numPages; i++) {
        const page = await pdf.getPage(i);
        if (my !== node._pdfToken) break;
        const base = page.getViewport({ scale: 1 });
        const scale = Math.max(0.6, Math.min(2.5, width / base.width));
        const vp = page.getViewport({ scale });
        const canvas = document.createElement('canvas');
        canvas.className = 'rp-pdf-page';
        canvas.width = Math.floor(vp.width);
        canvas.height = Math.floor(vp.height);
        // 宽度交给 CSS（按 --pdf-zoom 缩放）；这里写死 100% 会把缩放吃掉
        canvas.style.height = 'auto';
        const label = document.createElement('div');
        label.className = 'rp-pdf-num';
        label.textContent = `${i} / ${pdf.numPages}`;
        node.appendChild(canvas);
        node.appendChild(label);
        await page.render({ canvasContext: canvas.getContext('2d'), viewport: vp }).promise;
      }
    } catch (e) {
      if (my === node._pdfToken) node.textContent = `PDF 渲染失败：${e && e.message ? e.message : e}`;
    }
  }
  function pdfPreview(node, path) {
    node._pdfToken = node._pdfToken || 0;
    renderPdfInto(node, path);
    return { update: (p) => renderPdfInto(node, p), destroy: () => { node._pdfToken++; } };
  }

  function clipDiffLine(s) {
    const str = String(s ?? '');
    if (str.length <= 260) return str;
    return `${str.slice(0, 240)} …（该行共 ${str.length} 字符）`;
  }
</script>

{#if !embedded}
<div class="rp-pane">
  <div class="rp-preview-head">
    <span class="rp-preview-path" title={path}>
      {#if previewIcon}<span class="rp-head-ico" aria-hidden="true">{@html previewIcon}</span>{/if}
      <span class="rp-path-text">{#if pathParts.dir && !entry.diffTool}<span class="rp-path-dir">{pathParts.dir}</span>{/if}<span class="rp-path-name">{pathParts.name}</span></span>
      {#if entry.diffTool && entry.diffTool.adds !== null && entry.diffTool.adds !== undefined}
        <span class="rp-head-diff">
          <span class="rp-head-add">+{entry.diffTool.adds}</span>
          <span class="rp-head-del">-{entry.diffTool.dels}</span>
        </span>
      {/if}
    </span>
    <div class="rp-preview-actions">
      {#if entry.savedAt}
        <span class="rp-saved">已保存 {entry.savedAt}</span>
      {/if}
      {#if !entry.editing}
        <span class="rp-zoom" title="预览缩放">
          <button class="rp-zoom-step" title="缩小" aria-label="缩小" disabled={zoom <= 0.5} on:click={() => setZoom(zoom - 0.1)}>−</button>
          <button class="rp-zoom-pct" title="恢复 100%" on:click={() => (zoom = 1)}>{Math.round(zoom * 100)}%</button>
          <button class="rp-zoom-step" title="放大" aria-label="放大" disabled={zoom >= 2.5} on:click={() => setZoom(zoom + 0.1)}>+</button>
        </span>
      {/if}
      {#if entry.editing}
        <button class="rp-btn" title="保存（写回工作区文件）" disabled={entry.saving} on:click={() => dispatch('save', path)}>
          {entry.saving ? '保存中…' : '保存'}
        </button>
        <button class="rp-btn" title="取消编辑（丢弃改动）" on:click={() => dispatch('canceledit', path)}>取消</button>
      {:else}
        {#if entry.diffTool && isGitRepo}
          <button class="rp-btn" title="切换到 git 面板查看该文件的最终汇总改动" on:click={() => dispatch('opengit', path)}>转到 git</button>
        {/if}
        {#if previewKind(path) === 'text' && entry.content && !previewTruncated(entry.content)}
          <button class="rp-btn" title="编辑内容" on:click={() => dispatch('startedit', path)}>编辑</button>
        {/if}
      {/if}
    </div>
  </div>
  <div class="rp-pane-content">
    {#if entry.editing}
      {#if entry.editNote}
        <div class="rp-edit-note">{entry.editNote}</div>
      {/if}
      <textarea
        class="rp-edit"
        spellcheck="false"
        disabled={!!entry.saving}
        value={entry.draft || ''}
        on:input={(e) => dispatch('draft', e.currentTarget.value)}
      ></textarea>
    {:else if previewKind(path) === 'image'}
      <div class="rp-image-wrap" bind:clientWidth={imgWrapW} bind:clientHeight={imgWrapH}>
        <div
          class="rp-image-stage"
          style:width={imgWrapW ? `${imgWrapW}px` : '100%'}
          style:height={imgWrapH ? `${imgWrapH}px` : '100%'}
          style:zoom={zoom}
        >
          <img class="rp-image" src={rawSrc(path)} alt={path} />
        </div>
      </div>
    {:else if previewKind(path) === 'pdf'}
      <!-- PDF.js canvas：纯预览，不用 iframe -->
      {#key entry.rev || 0}<div class="rp-pdf-scroll" style={`--pdf-zoom:${zoom}`} use:pdfPreview={path}></div>{/key}
    {:else if previewKind(path) === 'docx'}
      <!-- docx：docx-preview 按页渲染，纯预览 -->
      {#if entry.loading}
        <pre class="rp-preview">渲染中…</pre>
      {:else if entry.error}
        <pre class="rp-preview fail">{`渲染失败: ${entry.error}`}</pre>
      {:else}
        {#key entry.rev || 0}<div class="rp-doc-paper rp-doc-shadow" style:zoom={zoom} use:docxPreview={path}></div>{/key}
      {/if}
    {:else if previewKind(path) === 'xlsx'}
      <!-- xlsx：SheetJS + canvas 网格（合并单元格/列宽/行高/样式），纯预览 -->
      {#key entry.rev || 0}<div class="rp-xlsx-host" style:zoom={zoom} use:xlsxPreview={path}></div>{/key}
    {:else if previewKind(path) === 'pptx'}
      <!-- pptx：pptx-renderer 按幻灯片排版渲染，纯预览 -->
      {#key entry.rev || 0}<div class="rp-pptx-host" style:zoom={zoom} use:pptxPreview={path}></div>{/key}
    {:else if previewKind(path) === 'media'}
      {#if entry.loading}
        <pre class="rp-preview">读取中…</pre>
      {:else if entry.error}
        <pre class="rp-preview fail">{`渲染失败: ${entry.error}`}</pre>
      {:else}
        <div class="rp-media-wrap" style:zoom={zoom}>
          {#if MEDIA_VIDEO.includes(extOf(path))}
            <video
              class="rp-media"
              controls
              autoplay={false}
              src={rawSrc(path)}
              on:loadedmetadata={(e) => {
                const v = e.currentTarget;
                if (v && v.videoWidth === 0) dispatch('mediaerror', path);
              }}
              on:error={() => dispatch('mediaerror', path)}
            >
              <track kind="captions" />
            </video>
          {:else}
            <audio class="rp-media rp-audio" controls src={rawSrc(path)} on:error={() => dispatch('mediaerror', path)}></audio>
          {/if}
        </div>
      {/if}
    {:else if entry.loading || entry.diffTool?.diffLoading}
      <pre class="rp-preview">{entry.diffTool?.diffLoading ? '读取改动中…' : '读取中…'}</pre>
    {:else}
      {@const hasToolDiff = !!(entry.diffTool && previewKind(path) === 'text')}
      {@const diffRows = hasToolDiff
        ? (entry.diffTool.unifiedDiff
            ? parseUnifiedDiffRows(entry.diffTool.unifiedDiff)
            : buildPreviewDiffRows(entry.error ? '' : (entry.content || ''), entry.diffTool).rows)
        : []}
      {#if entry.error && diffRows.length === 0}
        <pre class="rp-preview fail">{`读取失败: ${entry.error}`}</pre>
      {:else}
        {#if entry.error}
          <div class="rp-note">原文件已不在当前工作区，以下为该次操作记录的改动</div>
        {:else if previewKind(path) === 'doc'}
          <div class="rp-note">文档类预览：这里是抽取出来的文本（排版与图表不在其中），不提供编辑</div>
        {:else if previewTruncated(entry.content)}
          <div class="rp-note">文件较大，预览是头尾压缩过的（中间省略）——为避免把省略部分写没，不提供编辑</div>
        {/if}
        {#if hasToolDiff}
          <pre class="rp-preview rp-preview-diff" style:zoom={zoom} use:scrollFirstDiff={{ seq: entry.diffTool.seq, hasUnified: !!entry.diffTool.unifiedDiff, diffTool: entry.diffTool }}>{#each diffRows as l, i (i)}<span class="rp-dl rp-dl-{l.t}">{#if l.t === 'add' || l.t === 'del' || l.t === 'ctx'}<span class="rp-dno">{l.n || l.o}</span>{/if}<span class="rp-dtx">{l.t === 'add' ? '+ ' + clipDiffLine(l.s) : l.t === 'del' ? '- ' + clipDiffLine(l.s) : l.t === 'ctx' ? '  ' + clipDiffLine(l.s) : l.s}</span></span>{/each}</pre>
        {:else}
          <pre class="rp-preview" style:zoom={zoom}>{entry.content || '（空文件）'}</pre>
        {/if}
      {/if}
    {/if}
  </div>
</div>
{:else if previewKind(path) === 'image'}
  <div class="rp-image-wrap">
    <img class="rp-image" style:zoom={zoom} src={rawSrc(path)} alt={path} />
  </div>
{:else if previewKind(path) === 'pdf'}
  <!-- PDF.js canvas：纯预览，不用 iframe -->
  {#key entry.rev || 0}<div class="rp-pdf-scroll scroll-fade" style={`--pdf-zoom:${zoom}`} use:pdfPreview={path} use:scrollFade></div>{/key}
{:else if previewKind(path) === 'docx'}
  <!-- docx：docx-preview 按页渲染，纯预览 -->
  {#if entry.loading}
    <pre class="rp-preview embedded">渲染中…</pre>
  {:else if entry.error}
    <pre class="rp-preview embedded fail">{`渲染失败: ${entry.error}`}</pre>
  {:else}
    {#key entry.rev || 0}<div class="rp-doc-paper rp-doc-shadow scroll-fade" style:zoom={zoom} use:docxPreview={path} use:scrollFade></div>{/key}
  {/if}
{:else if previewKind(path) === 'xlsx'}
  <!-- xlsx：SheetJS + canvas 网格（合并单元格/列宽/行高/样式），纯预览 -->
  {#key entry.rev || 0}<div class="rp-xlsx-host scroll-fade" style:zoom={zoom} use:xlsxPreview={path} use:scrollFade></div>{/key}
{:else if previewKind(path) === 'pptx'}
  <!-- pptx：pptx-renderer 按幻灯片排版渲染，纯预览 -->
  {#key entry.rev || 0}<div class="rp-pptx-host scroll-fade" style:zoom={zoom} use:pptxPreview={path} use:scrollFade></div>{/key}
{:else if previewKind(path) === 'media'}
  {#if entry.loading}
    <pre class="rp-preview embedded">读取中…</pre>
  {:else if entry.error}
    <pre class="rp-preview embedded fail">{`渲染失败: ${entry.error}`}</pre>
  {:else}
    <div class="rp-media-wrap" style:zoom={zoom}>
      {#if MEDIA_VIDEO.includes(extOf(path))}
        <video
          class="rp-media"
          controls
          autoplay={false}
          src={rawSrc(path)}
          on:loadedmetadata={(e) => {
            const v = e.currentTarget;
            if (v && v.videoWidth === 0) dispatch('mediaerror', path);
          }}
          on:error={() => dispatch('mediaerror', path)}
        >
          <track kind="captions" />
        </video>
      {:else}
        <audio class="rp-media rp-audio" controls src={rawSrc(path)} on:error={() => dispatch('mediaerror', path)}></audio>
      {/if}
    </div>
  {/if}
{:else if entry.loading}
  <pre class="rp-preview embedded">读取中…</pre>
{:else if entry.error}
  <pre class="rp-preview embedded fail">{`读取失败: ${entry.error}`}</pre>
{:else}
  {#if previewKind(path) === 'doc'}
    <div class="rp-note">文档类预览：这里是抽取出来的文本（排版与图表不在其中），不提供编辑</div>
  {:else if previewTruncated(entry.content)}
    <div class="rp-note">文件较大，预览是头尾压缩过的（中间省略）——为避免把省略部分写没，不提供编辑</div>
  {/if}
  <pre class="rp-preview embedded" style:zoom={zoom}>{entry.content || '（空文件）'}</pre>
{/if}

<style>
  /* 预览面板样式：自 App.svelte 逐字平移（原件已删，含 .rp-note/.rp-preview-path 两处
     同名级联副本）。.rp-refresh/.flex-sp 为多面板共享类，App.svelte 原件仍在，这里留副本。
     a.rp-btn（<a> 下载钮）在源里本就是死样式（构建既有 unused 告警），未随迁。 */
  /* 独立预览面板容器：接管 .rp-body 全部空间并禁止外层再出滚动条，形成「固定工具栏 + 唯一滚动内容区」 */
  :global(.rp-body:has(> .rp-pane)) {
    padding: 0;
    overflow: hidden;
  }
  .rp-pane {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .rp-pane-content {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  .rp-pane-content > .rp-preview {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
  }
  .rp-preview-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 14px;
    background: transparent;
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .rp-preview-path {
    flex: 1;
    min-width: 0;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-family: Consolas, "Cascadia Code", monospace;
    font-size: 12px;
    line-height: 1.3;
  }
  .rp-head-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .rp-head-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .rp-path-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rp-path-dir {
    color: var(--g5);
  }
  .rp-path-name {
    color: var(--g7);
    font-weight: 600;
  }
  .rp-preview-actions {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .rp-btn {
    flex: none;
    padding: 3px 11px;
    border-radius: 7px;
    border: 1.5px solid var(--g3);
    background: transparent;
    color: var(--g6);
    font-size: 12px;
    cursor: pointer;
  }
  .rp-btn:hover {
    color: var(--g7);
    border-color: var(--g4);
  }
  .rp-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .rp-saved {
    flex: none;
    font-size: 11.5px;
    color: var(--tint-green-fg, #7fd6a4);
  }
  /* 预览缩放：统一玻璃胶囊容器，内部 − / 100% / + 扁平衔接 */
  .rp-zoom {
    display: inline-flex;
    align-items: center;
    flex: none;
    border: 1px solid var(--g3);
    border-radius: 7px;
    overflow: hidden;
    height: 24px;
  }
  .rp-zoom-step {
    width: 24px;
    height: 100%;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--g5);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: color 0.16s ease;
  }
  .rp-zoom-step:hover:not(:disabled) {
    color: var(--g7);
  }
  .rp-zoom-step:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .rp-zoom-pct {
    min-width: 42px;
    height: 100%;
    padding: 0 4px;
    border: none;
    border-left: 1px solid var(--settings-nav-line);
    border-right: 1px solid var(--settings-nav-line);
    border-radius: 0;
    background: transparent;
    color: var(--g6);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
    transition: color 0.16s ease;
  }
  .rp-zoom-pct:hover {
    color: var(--g7);
  }
  .rp-note {
    flex: none;
    color: var(--g5);
    font-size: 11.5px;
    line-height: 1.5;
    padding: 7px 16px;
    border-bottom: 1px solid var(--settings-nav-line);
    background: transparent;
  }
  .rp-edit-note {
    flex: none;
    padding: 7px 16px;
    border-bottom: 1px solid color-mix(in srgb, var(--tint-yellow-fg) 35%, transparent);
    background: transparent;
    color: var(--tint-yellow-fg);
    font-size: 12px;
    line-height: 1.5;
  }
  .rp-edit {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 14px 16px 24px;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--g7);
    font: 12.5px/1.6 Consolas, "Cascadia Code", monospace;
    resize: none;
    outline: none;
  }
  .rp-head-diff {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-left: 8px;
    font-family: Consolas, 'Cascadia Code', monospace;
    font-size: 11.5px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .rp-head-add {
    color: var(--tint-green-fg);
  }
  .rp-head-del {
    color: var(--tint-red-fg);
  }
  .rp-preview-diff {
    padding: 4px 0;
  }
  .rp-dl {
    display: flex;
    min-width: 100%;
    padding: 0 8px 0 0;
  }
  .rp-dno {
    flex: none;
    width: 34px;
    padding: 0 4px 0 0;
    text-align: right;
    color: var(--g5);
    opacity: 0.65;
    user-select: none;
  }
  .rp-dtx {
    flex: 1;
    white-space: pre-wrap;
    word-break: break-all;
  }
  .rp-dl-add {
    background: color-mix(in srgb, var(--tint-green-fg) 15%, transparent);
    color: var(--tint-green-fg);
  }
  .rp-dl-del {
    background: color-mix(in srgb, var(--tint-red-fg) 15%, transparent);
    color: var(--tint-red-fg);
  }
  .rp-dl-hunk {
    padding: 3px 8px;
    color: var(--diff-hunk-fg);
    background: transparent;
  }
  .rp-dl-sep {
    justify-content: center;
    padding: 4px 8px;
    color: var(--g5);
    border-top: 1px dashed var(--g3);
    border-bottom: 1px dashed var(--g3);
    margin: 4px 0;
  }
  .rp-image-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    overflow: auto;
  }
  .rp-image-stage {
    flex: none;
    margin: auto;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 12px;
    box-sizing: border-box;
  }
  .rp-image {
    max-width: 100%;
    max-height: 100%;
    border-radius: 6px;
    background: transparent;
  }
  /* PDF 内嵌查看器与音视频播放器 */
  .rp-pdf-scroll {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    padding: 12px;
    background: transparent;
  }
  :global(.rp-pdf-page) {
    display: block;
    width: 100%;
    max-width: 900px;
    margin: 0 auto 8px;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0,0,0,.18);
  }
  /* 缩放作用在页面宽度上：直接 zoom 容器会被 flex 宽度和页面的 width:100% 互相抵消 */
  .rp-pdf-scroll :global(.rp-pdf-page) {
    width: calc(100% * var(--pdf-zoom, 1));
    max-width: calc(900px * var(--pdf-zoom, 1));
    height: auto;
  }
  :global(.rp-pdf-num) {
    text-align: center;
    color: var(--g5);
    font-size: 11px;
    margin: 0 0 12px;
  }
  /* docx 纸张预览：去掉多余外层套框，保留内部白纸页自身投影 */
  .rp-doc-paper {
    border: none;
    border-radius: 0;
  }
  .rp-doc-shadow {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    background: transparent;
  }
  .rp-doc-shadow :global(.docx-wrapper) { background: transparent; padding: 12px; }
  .rp-doc-shadow :global(.docx) {
    background: #fff;
    color: #24292f;
    margin: 0 auto 10px;
    box-shadow: 0 1px 4px rgba(0,0,0,.18);
  }
  .rp-pptx-host {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    padding: 12px;
    background: transparent;
  }
  .rp-xlsx-host {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    background: #fff;
    color: #24292f;
  }
  .rp-xlsx-name {
    padding: 8px 14px;
    font-size: 12px;
    font-weight: 600;
    color: #57606a;
    border-bottom: 1px solid #e2e2e2;
    background: #f6f8fa;
  }
  .rp-xlsx-canvas { display: block; margin: 0 auto; }
  .rp-preview {
    margin: 0;
    padding: 14px 16px 24px;
    background: transparent;
    border: none;
    border-radius: 0;
    color: var(--g6);
    font-family: Consolas, "Cascadia Code", monospace;
    font-size: 12.5px;
    line-height: 1.6;
    /* 代码按词换行，不从单词中间劈开（原来 break-all 会把 SECURITY 拆成两行） */
    white-space: pre-wrap;
    word-break: normal;
    overflow-wrap: break-word;
    tab-size: 4;
  }
  .rp-preview.embedded {
    padding: 6px 2px 10px;
    font-size: 12px;
  }
  /* 读取/渲染失败是提示，不是内容：不铺背景块，只留文字 */
  .rp-preview.fail,
  :global(body.has-wallpaper) .rp-preview.fail {
    background: transparent;
    border-color: transparent;
    color: var(--g5);
  }
  /* xlsx 表格渲染区 */
  .rp-xlsx-sheet { padding: 12px 16px 20px; }  .rp-media-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: grid;
    place-items: center;
    overflow: auto;
    padding: 14px;
  }
  .rp-media {
    max-width: 100%;
    max-height: 100%;
    border-radius: 8px;
    background: transparent;
  }
  .rp-audio {
    width: 100%;
  }
</style>
