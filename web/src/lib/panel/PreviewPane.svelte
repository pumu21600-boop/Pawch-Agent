<script>
  // 右侧面板「文件预览」标签（2026-11-14 阶段 A-2，自 App.svelte 逐字平移）。
  // 预览内容/编辑态由根的 rpPreviewCache 持有，这里按 entry 渲染 + 上行动作事件；
  // 编辑/保存/刷新的写逻辑都在根（rpSet/savePreview/cancelEditPreview/startEditPreview）。
  import { createEventDispatcher } from 'svelte';
  import { previewKind, previewTruncated, extOf } from './preview.js';
  import { docxPreview, pptxPreview, xlsxPreview } from './officePreview.js';
  const dispatch = createEventDispatcher();

  export let path = ''; // 工作区相对路径（=预览标签的 t.path）
  export let entry = {}; // rpPreviewCache[path] || {}：{ loading, error, content, editing, draft, editNote, saving, savedAt }
  export let embedded = false; // 产物面板内联展开：只渲染内容，不渲染路径/缩放/编辑这一行

  const MEDIA_VIDEO = ['mp4', 'm4v', 'webm', 'mov'];
  const rawSrc = (p) => `/api/workspace/raw?path=${encodeURIComponent(p)}`;

  // 预览缩放：50%–250%，10% 步进；切文件回到 100%
  let zoom = 1;
  let zoomPath = '';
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

</script>

{#if !embedded}
<div class="rp-preview-head">
  <span class="rp-preview-path" title={path}>{path}</span>
  <span class="flex-sp"></span>
  {#if entry.savedAt}
    <span class="rp-saved">已保存 {entry.savedAt}</span>
  {/if}
  {#if !entry.editing}
    <span class="rp-zoom" title="预览缩放">
      <button class="rp-btn" title="缩小" aria-label="缩小" disabled={zoom <= 0.5} on:click={() => setZoom(zoom - 0.1)}>−</button>
      <button class="rp-zoom-pct" title="恢复 100%" on:click={() => (zoom = 1)}>{Math.round(zoom * 100)}%</button>
      <button class="rp-btn" title="放大" aria-label="放大" disabled={zoom >= 2.5} on:click={() => setZoom(zoom + 0.1)}>+</button>
    </span>
  {/if}
  {#if entry.editing}
    <button class="rp-btn" title="保存（写回工作区文件）" disabled={entry.saving} on:click={() => dispatch('save', path)}>
      {entry.saving ? '保存中…' : '保存'}
    </button>
    <button class="rp-btn" title="取消编辑（丢弃改动）" on:click={() => dispatch('canceledit', path)}>取消</button>
  {:else if previewKind(path) === 'text' && entry.content && !previewTruncated(entry.content)}
    <button class="rp-btn" title="编辑内容" on:click={() => dispatch('startedit', path)}>编辑</button>
  {/if}
  <button class="rp-refresh" title="重新读取" on:click={() => dispatch('refresh', path)}><span class="refresh-glyph">↻</span></button>
</div>
{/if}
{#if entry.editing && !embedded}
  {#if entry.editNote}
    <div class="rp-edit-note">{entry.editNote}</div>
  {/if}
  <textarea
    class="rp-edit"
    spellcheck="false"
    value={entry.draft || ''}
    on:input={(e) => dispatch('draft', e.currentTarget.value)}
  ></textarea>
{:else if previewKind(path) === 'image'}
  <div class="rp-image-wrap">
    <img class="rp-image" style:zoom={zoom} src={rawSrc(path)} alt={path} />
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
{:else if entry.loading}
  <pre class="rp-preview">读取中…</pre>
{:else if entry.error}
  <pre class="rp-preview fail">{`读取失败: ${entry.error}`}</pre>
{:else}
  {#if previewKind(path) === 'doc'}
    <div class="rp-note">文档类预览：这里是抽取出来的文本（排版与图表不在其中），不提供编辑</div>
  {:else if previewTruncated(entry.content)}
    <div class="rp-note">文件较大，预览是头尾压缩过的（中间省略）——为避免把省略部分写没，不提供编辑</div>
  {/if}
  <pre class="rp-preview" style:zoom={zoom}>{entry.content || '（空文件）'}</pre>
{/if}

<style>
  /* 预览面板样式：自 App.svelte 逐字平移（原件已删，含 .rp-note/.rp-preview-path 两处
     同名级联副本）。.rp-refresh/.flex-sp 为多面板共享类，App.svelte 原件仍在，这里留副本。
     a.rp-btn（<a> 下载钮）在源里本就是死样式（构建既有 unused 告警），未随迁。 */
  .rp-preview-head {
    position: sticky;
    /* 2026-12-06 用户：去掉标题行底色，并往下让一点，别贴在面板上沿 */
    top: 0;
    z-index: 2;
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 -8px 8px;
    padding: 8px 6px 8px 10px;
    background: transparent;
    border-bottom: 1px solid var(--g3);
  }
  .rp-preview-head .rp-preview-path {
    position: static;
    top: auto;
    z-index: auto;
    margin: 0;
    padding: 0;
    flex: 1;
    min-width: 0;
    background: transparent;
    border: none;
    border-radius: 0;
  }
  .rp-preview-path {
    position: sticky;
    top: -8px; /* 抵消 .rp-body 的 8px padding，贴住面板上沿 */
    z-index: 2;
    flex: none;
    margin: -8px -8px 6px;
    padding: 8px 10px;
    background: var(--g1);
    border-bottom: 1px solid var(--g2);
    color: var(--g5);
    font-family: Consolas, monospace;
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rp-btn {
    flex: none;
    padding: 2px 10px;
    border-radius: 6px;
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
  .rp-refresh {
    background: transparent;
    border: none;
    color: var(--g5);
    font-size: 15px;
    cursor: pointer;
    padding: 2px 8px;
    border-radius: 5px;
  }
  .rp-refresh:hover {
    color: var(--g7);
    background: transparent;
  }
  .flex-sp {
    flex: 1;
  }
  .rp-saved {
    flex: none;
    font-size: 11.5px;
    color: var(--tint-green-fg, #7fd6a4);
  }
  /* 预览缩放：− 100% + 一组紧贴的胶囊按钮，100% 可点恢复 */
  .rp-zoom {
    display: inline-flex;
    align-items: center;
    gap: 1px;
    flex: none;
  }
  .rp-zoom .rp-btn {
    padding: 2px 7px;
  }
  .rp-zoom-pct {
    min-width: 42px;
    padding: 2px 4px;
    border: 1.5px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--g6);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }
  .rp-zoom-pct:hover {
    border-color: var(--g3);
    color: var(--g7);
  }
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
    border-bottom: 1px solid var(--g2);
    margin-bottom: 4px;
  }
  .rp-edit-note {
    flex: none;
    margin: 0 0 6px;
    padding: 6px 9px;
    border-radius: 6px;
    border: 1px solid color-mix(in srgb, var(--tint-yellow-fg) 40%, transparent);
    background: var(--tint-yellow-bg);
    color: var(--tint-yellow-fg);
    font-size: 12px;
    line-height: 1.5;
  }
  .rp-edit {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 8px;
    border: 1px solid var(--g3);
    border-radius: 8px;
    background: transparent;
    color: var(--g6);
    font: 12.5px/1.55 Consolas, "Cascadia Code", monospace;
    resize: none;
    outline: none;
  }
  .rp-edit:focus {
    border-color: var(--g6);
  }
  .rp-image-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: grid;
    place-items: center;
    overflow: auto;
    padding: 6px;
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
    padding: 8px;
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
  /* docx 纸张预览：细边框把白纸和深色界面隔开 */
  .rp-doc-paper {
    border: 1px solid var(--g3);
    border-radius: 6px;
  }
  .rp-doc-shadow {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    background: transparent;
  }
  .rp-doc-shadow :global(.docx-wrapper) { background: transparent; padding: 8px; }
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
    padding: 8px;
    /* 2026-12-08 用户：内容不再铺实底，和对话里的代码块同一口径（透明+描边） */
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 8px;
    color: var(--g6);
    font-family: Consolas, monospace;
    font-size: 12px;
    /* 代码按词换行，不从单词中间劈开（原来 break-all 会把 SECURITY 拆成两行） */
    white-space: pre-wrap;
    word-break: normal;
    overflow-wrap: break-word;
    tab-size: 4;
  }
  /* 读取/渲染失败是提示，不是内容：不铺背景块，只留文字（2026-12-07 用户圈选）。
     壁纸模式那条全局规则（body.has-wallpaper .rp-preview 铺 80% 底）也一并盖掉。 */
  .rp-preview.fail,
  :global(body.has-wallpaper) .rp-preview.fail {
    background: transparent;
    border-color: transparent;
  }
  /* xlsx 表格渲染区 */
  .rp-xlsx-sheet { padding: 12px 16px 20px; }  .rp-media-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: grid;
    place-items: center;
    padding: 10px;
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
