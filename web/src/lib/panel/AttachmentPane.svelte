<script>
  // 右侧栏附件预览（2026-12-06）：输入栏附件 chip 统一在右栏打开，不再走模态。
  // 附件是 data URL，Office 预览直接用它喂现有渲染器（不经工作区 raw 路径）。
  import { createEventDispatcher } from 'svelte';
  import { fmtBytes } from '../format.js';
  import { docxDataPreview, pptxDataPreview, xlsxDataPreview } from './officePreview.js';
  const dispatch = createEventDispatcher();

  export let att = null;
  export let err = '';

  $: mime = (att && att.mime) || '';
  $: name = (att && att.name) || '';
  $: isImg = mime.startsWith('image/');
  $: isVid = mime.startsWith('video/');
  $: isAud = mime.startsWith('audio/');
  $: isDocx = mime === 'application/vnd.openxmlformats-officedocument.wordprocessingml.document' || /\.docx$/i.test(name);
  $: isPptx = mime === 'application/vnd.openxmlformats-officedocument.presentationml.presentation' || /\.pptx$/i.test(name);
  $: isXlsx = mime === 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' || mime === 'application/vnd.ms-excel' || /\.(xlsx|xls|xlsm)$/i.test(name);
  $: isPdf = mime === 'application/pdf' || /\.pdf$/i.test(name);

  let zoom = 1;
  let zoomAtt = null;
  $: if (att !== zoomAtt) {
    zoomAtt = att;
    zoom = 1;
  }
  function setZoom(next) {
    zoom = Math.min(2.5, Math.max(0.5, Math.round(next * 10) / 10));
  }

  // PDF：data URL 直接交给 pdf.js，渲染成 canvas 页（与工作区预览同一路线）
  function pdfDataPreview(node, dataUrl) {
    let token = 0;
    async function render(url) {
      const my = ++token;
      node.textContent = '渲染中…';
      try {
        const pdfjs = await import('pdfjs-dist');
        const worker = await import('pdfjs-dist/build/pdf.worker.min.mjs?url');
        pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
        const pdf = await pdfjs.getDocument({ url }).promise;
        if (my !== token) {
          pdf.destroy();
          return;
        }
        node.textContent = '';
        const width = Math.max(320, node.clientWidth - 8);
        for (let i = 1; i <= pdf.numPages; i++) {
          const page = await pdf.getPage(i);
          if (my !== token) break;
          const base = page.getViewport({ scale: 1 });
          const scale = Math.max(0.6, Math.min(2.5, width / base.width));
          const vp = page.getViewport({ scale });
          const canvas = document.createElement('canvas');
          canvas.className = 'att-pdf-page';
          canvas.width = Math.floor(vp.width);
          canvas.height = Math.floor(vp.height);
          canvas.style.height = 'auto';
          const label = document.createElement('div');
          label.className = 'att-pdf-num';
          label.textContent = `${i} / ${pdf.numPages}`;
          node.appendChild(canvas);
          node.appendChild(label);
          await page.render({ canvasContext: canvas.getContext('2d'), viewport: vp }).promise;
        }
      } catch (e) {
        if (my === token) node.textContent = `PDF 渲染失败：${e && e.message ? e.message : e}`;
      }
    }
    render(dataUrl);
    return { update: render, destroy: () => { token++; node.textContent = ''; } };
  }
</script>

{#if att}
  <div class="att-pane">
    <div class="att-head">
      <span class="att-title" title={att.name}>{att.name}</span>
      <span class="att-meta">{fmtBytes(att.size)}</span>
      <span class="flex-sp"></span>
      {#if isImg || isDocx || isPptx || isXlsx || isPdf}
        <span class="att-zoom" title="预览缩放">
          <button class="att-zb" title="缩小" aria-label="缩小" disabled={zoom <= 0.5} on:click={() => setZoom(zoom - 0.1)}>−</button>
          <button class="att-zp" title="恢复 100%" on:click={() => setZoom(1)}>{Math.round(zoom * 100)}%</button>
          <button class="att-zb" title="放大" aria-label="放大" disabled={zoom >= 2.5} on:click={() => setZoom(zoom + 0.1)}>+</button>
        </span>
      {/if}
      {#if !isImg && !isVid && !isAud}
        <button class="btn ghost" on:click={() => dispatch('open-external', att)}>用系统程序打开</button>
      {/if}
    </div>
    <div class="att-body" class:office={isDocx || isPptx || isXlsx || isPdf}>
      {#if isImg}
        <img src={att.data} alt={att.name} style:zoom={zoom} />
      {:else if isVid}
        <video src={att.data} controls autoplay playsinline>
          <track kind="captions" />
        </video>
      {:else if isAud}
        <audio src={att.data} controls autoplay></audio>
      {:else if isDocx}
        <div class="att-docx" style:zoom={zoom} use:docxDataPreview={att.data}></div>
      {:else if isPptx}
        <div class="att-pptx" style:zoom={zoom} use:pptxDataPreview={att.data}></div>
      {:else if isXlsx}
        <div class="att-xlsx" style:zoom={zoom} use:xlsxDataPreview={att.data}></div>
      {:else if isPdf}
        <div class="att-pdf" style={`--pdf-zoom:${zoom}`} use:pdfDataPreview={att.data}></div>
      {:else}
        <div class="att-doc">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/></svg>
          <p>该类型在应用内不解析，用系统默认程序打开预览</p>
          <button class="btn primary" on:click={() => dispatch('open-external', att)}>打开</button>
        </div>
      {/if}
      {#if err}<div class="att-err">{err}</div>{/if}
    </div>
  </div>
{:else}
  <div class="att-empty">附件已移除</div>
{/if}

<style>
  .att-pane {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 8px;
    gap: 8px;
  }
  .att-head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 2px;
  }
  .att-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 600;
    color: var(--g7);
  }
  .att-meta {
    flex: none;
    font-size: 11.5px;
    color: var(--g5);
  }
  .att-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    overflow: auto;
    /* 2026-12-08 内容区不铺实底（与产物/网页预览一致） */
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 8px;
    padding: 12px;
  }
  .att-zoom {
    display: inline-flex;
    align-items: center;
    gap: 1px;
    flex: none;
  }
  .att-zb,
  .att-zp {
    height: 24px;
    border: 1px solid var(--g3);
    border-radius: 6px;
    background: transparent;
    color: var(--g6);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }
  .att-zb {
    width: 24px;
    padding: 0;
    display: grid;
    place-items: center;
  }
  .att-zp {
    min-width: 44px;
    padding: 0 4px;
    border-color: transparent;
    font-variant-numeric: tabular-nums;
  }
  .att-zb:hover,
  .att-zp:hover {
    color: var(--g7);
    border-color: var(--g4);
  }
  .att-zb:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .att-body.office {
    display: block;
    padding: 0;
    overflow: hidden;
  }
  .att-docx,
  .att-pptx,
  .att-xlsx,
  .att-pdf {
    width: 100%;
    height: 100%;
    overflow: auto;
    color: var(--g5);
    font-size: 12px;
  }
  .att-docx {
    padding: 10px;
  }
  .att-pptx {
    padding: 10px;
    background: transparent;
  }
  .att-xlsx {
    padding: 0;
    background: #fff;
    color: #24292f;
  }
  .att-xlsx :global(.rp-xlsx-sheet) {
    padding: 12px 16px 18px;
  }
  .att-xlsx :global(.rp-xlsx-name) {
    padding: 0 0 8px;
    font-size: 12px;
    font-weight: 600;
    color: #57606a;
  }
  .att-xlsx :global(.rp-xlsx-body) {
    overflow: auto;
  }
  .att-xlsx :global(.rp-xlsx-canvas) {
    display: block;
    margin: 0 auto;
  }
  .att-pdf {
    padding: 8px;
    background: transparent;
  }
  .att-pdf :global(.att-pdf-page) {
    display: block;
    width: calc(100% * var(--pdf-zoom, 1));
    max-width: calc(900px * var(--pdf-zoom, 1));
    height: auto;
    margin: 0 auto 8px;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, .18);
  }
  .att-pdf :global(.att-pdf-num) {
    text-align: center;
    color: var(--g5);
    font-size: 11px;
    margin: 0 0 12px;
  }
  .att-docx :global(.docx-wrapper) {
    background: transparent;
    padding: 0;
  }
  .att-docx :global(.docx) {
    background: #fff;
    color: #24292f;
    margin: 0 auto 10px;
    box-shadow: 0 1px 4px rgba(0, 0, 0, .18);
  }
  .att-body img,
  .att-body video {
    max-width: 100%;
    max-height: 100%;
    border-radius: 6px;
  }
  .att-body audio {
    width: 100%;
  }
  .att-doc {
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.7;
  }
  .att-doc svg {
    width: 34px;
    height: 34px;
    color: var(--g4);
    margin-bottom: 8px;
  }
  .att-doc p {
    margin: 0 0 12px;
  }
  .att-err {
    flex: none;
    color: var(--tint-red-fg);
    font-size: 12px;
  }
  .att-empty {
    margin: auto;
    color: var(--g5);
    font-size: 12.5px;
  }
</style>
