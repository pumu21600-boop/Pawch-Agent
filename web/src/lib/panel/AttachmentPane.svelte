<script>
  // 右侧栏附件预览（2026-12-06）：输入栏附件 chip 统一在右栏打开，不再走模态。
  // 附件是 data URL，Office 预览直接用它喂现有渲染器（不经工作区 raw 路径）。
  import { createEventDispatcher } from 'svelte';
  import { fmtBytes } from '../format.js';
  import { docxDataPreview, pptxDataPreview, xlsxDataPreview } from './officePreview.js';
  import { fileTypeIconSvg } from '../fileIcons.js';
  const dispatch = createEventDispatcher();

  export let att = null;
  export let err = '';

  $: mime = (att && att.mime) || '';
  $: name = (att && att.name) || '';
  $: attFileIcon = fileTypeIconSvg(name);
  const TEXT_EXT = new Set([
    'md', 'markdown', 'mdx', 'txt', 'log', 'csv', 'tsv', 'json', 'jsonc', 'jsonl',
    'yaml', 'yml', 'toml', 'ini', 'conf', 'cfg', 'env', 'xml', 'svg', 'html', 'htm',
    'css', 'scss', 'less', 'js', 'mjs', 'cjs', 'ts', 'mts', 'cts', 'jsx', 'tsx',
    'svelte', 'vue', 'py', 'rs', 'go', 'java', 'kt', 'kts', 'c', 'h', 'cpp', 'hpp',
    'cs', 'rb', 'php', 'sh', 'bash', 'zsh', 'ps1', 'bat', 'cmd', 'sql', 'graphql',
    'proto', 'gradle', 'properties', 'gitignore', 'gitattributes', 'editorconfig',
  ]);
  const TEXT_MIME = new Set([
    'application/json', 'application/ld+json', 'application/xml', 'application/javascript',
    'application/typescript', 'application/x-yaml', 'application/yaml', 'application/toml',
    'application/x-sh', 'application/sql', 'application/markdown',
  ]);
  function extOf(p) {
    const base = String(p || '').split(/[\\/]/).pop() || '';
    const i = base.lastIndexOf('.');
    return i > 0 ? base.slice(i + 1).toLowerCase() : '';
  }
  function isTextAttachment(m, n) {
    if (m.startsWith('text/') || TEXT_MIME.has(m)) return true;
    const e = extOf(n);
    if (TEXT_EXT.has(e)) return true;
    return /^(readme|license|changelog|agents|makefile|dockerfile)$/i.test(String(n || '').trim());
  }
  function decodeDataUrlText(dataUrl) {
    const s = String(dataUrl || '');
    const comma = s.indexOf(',');
    if (comma < 0) return '';
    const header = s.slice(0, comma);
    const body = s.slice(comma + 1);
    if (/;base64/i.test(header)) {
      try {
        const bin = atob(body);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        return new TextDecoder('utf-8', { fatal: false }).decode(bytes);
      } catch {
        return '';
      }
    }
    try {
      return decodeURIComponent(body);
    } catch {
      return body;
    }
  }
  $: isImg = mime.startsWith('image/');
  $: isVid = mime.startsWith('video/');
  $: isAud = mime.startsWith('audio/');
  $: isDocx = mime === 'application/vnd.openxmlformats-officedocument.wordprocessingml.document' || /\.docx$/i.test(name);
  $: isPptx = mime === 'application/vnd.openxmlformats-officedocument.presentationml.presentation' || /\.pptx$/i.test(name);
  $: isXlsx = mime === 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' || mime === 'application/vnd.ms-excel' || /\.(xlsx|xls|xlsm)$/i.test(name);
  $: isPdf = mime === 'application/pdf' || /\.pdf$/i.test(name);
  $: isText = !isImg && !isVid && !isAud && !isDocx && !isPptx && !isXlsx && !isPdf && isTextAttachment(mime, name) && !!(att && att.data);
  $: textContent = isText ? decodeDataUrlText(att.data) : '';

  let zoom = 1;
  let zoomAtt = null;
  let imgWrapW = 0;
  let imgWrapH = 0;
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
      <div class="att-title-wrap">
        {#if attFileIcon}<span class="att-head-ico" aria-hidden="true">{@html attFileIcon}</span>{/if}
        <span class="att-title" title={att.name}>{att.name}</span>
        <span class="att-meta">{fmtBytes(att.size)}</span>
      </div>
      {#if isImg || isDocx || isPptx || isXlsx || isPdf || isText}
        <span class="att-zoom" title="预览缩放">
          <button class="att-zb" title="缩小" aria-label="缩小" disabled={zoom <= 0.5} on:click={() => setZoom(zoom - 0.1)}>−</button>
          <button class="att-zp" title="恢复 100%" on:click={() => setZoom(1)}>{Math.round(zoom * 100)}%</button>
          <button class="att-zb" title="放大" aria-label="放大" disabled={zoom >= 2.5} on:click={() => setZoom(zoom + 0.1)}>+</button>
        </span>
      {/if}
    </div>
    <div class="att-body">
      {#if isImg}
        <div class="att-image-wrap" bind:clientWidth={imgWrapW} bind:clientHeight={imgWrapH}>
          <div
            class="att-image-stage"
            style:width={imgWrapW ? `${imgWrapW}px` : '100%'}
            style:height={imgWrapH ? `${imgWrapH}px` : '100%'}
            style:zoom={zoom}
          >
            <img class="att-image" src={att.data} alt={att.name} />
          </div>
        </div>
      {:else if isVid}
        <div class="att-media-wrap">
          <video class="att-media" src={att.data} controls autoplay playsinline>
            <track kind="captions" />
          </video>
        </div>
      {:else if isAud}
        <div class="att-media-wrap">
          <audio class="att-media att-audio" src={att.data} controls autoplay></audio>
        </div>
      {:else if isDocx}
        <div class="att-scroll">
          <div class="att-docx" style:zoom={zoom} use:docxDataPreview={att.data}></div>
        </div>
      {:else if isPptx}
        <div class="att-scroll">
          <div class="att-pptx" style:zoom={zoom} use:pptxDataPreview={att.data}></div>
        </div>
      {:else if isXlsx}
        <div class="att-scroll xlsx">
          <div class="att-xlsx" style:zoom={zoom} use:xlsxDataPreview={att.data}></div>
        </div>
      {:else if isPdf}
        <div class="att-pdf" style={`--pdf-zoom:${zoom}`} use:pdfDataPreview={att.data}></div>
      {:else if isText}
        <pre class="att-text" style={`--text-zoom:${zoom}`}>{textContent || '（空文件）'}</pre>
      {:else}
        <div class="att-doc">
          {#if attFileIcon}
            <span class="att-doc-ico" aria-hidden="true">{@html attFileIcon}</span>
          {:else}
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/></svg>
          {/if}
          <p>该类型暂不支持在应用内直接预览</p>
        </div>
      {/if}
      {#if err}<div class="att-err">{err}</div>{/if}
    </div>
  </div>
{:else}
  <div class="att-empty">附件已移除</div>
{/if}

<style>
  :global(.rp-body:has(> .att-pane)) {
    padding: 0;
    overflow: hidden;
  }
  .att-pane {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .att-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 14px;
    background: transparent;
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .att-title-wrap {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .att-head-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .att-head-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .att-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: Consolas, "Cascadia Code", monospace;
    font-size: 12px;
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
    min-width: 0;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    background: transparent;
    border: none;
    border-radius: 0;
    padding: 0;
  }
  .att-zoom {
    display: inline-flex;
    align-items: center;
    flex: none;
    border: 1px solid var(--g3);
    border-radius: 7px;
    overflow: hidden;
    height: 24px;
  }
  .att-zb,
  .att-zp {
    height: 100%;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--g6);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
    transition: color 0.16s ease;
  }
  .att-zb {
    width: 24px;
    padding: 0;
    color: var(--g5);
    font-size: 13px;
    line-height: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .att-zp {
    min-width: 42px;
    padding: 0 4px;
    border-left: 1px solid var(--settings-nav-line);
    border-right: 1px solid var(--settings-nav-line);
    font-variant-numeric: tabular-nums;
  }
  .att-zb:hover:not(:disabled),
  .att-zp:hover {
    color: var(--g7);
  }
  .att-zb:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .att-image-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    overflow: auto;
  }
  .att-image-stage {
    flex: none;
    margin: auto;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 12px;
    box-sizing: border-box;
  }
  .att-image {
    max-width: 100%;
    max-height: 100%;
    border-radius: 6px;
    background: transparent;
  }
  .att-media-wrap {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: grid;
    place-items: center;
    overflow: auto;
    padding: 14px;
  }
  .att-media {
    max-width: 100%;
    max-height: 100%;
    border-radius: 8px;
    background: transparent;
  }
  .att-audio {
    width: 100%;
  }
  .att-text {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 14px 16px 24px;
    background: transparent;
    border: none;
    border-radius: 0;
    color: var(--g6);
    font-family: Consolas, "Cascadia Code", monospace;
    font-size: calc(12.5px * var(--text-zoom, 1));
    line-height: 1.6;
    white-space: pre-wrap;
    word-break: normal;
    overflow-wrap: break-word;
    overflow-y: auto;
    overflow-x: hidden;
    tab-size: 4;
  }
  .att-scroll,
  .att-pdf {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    color: var(--g5);
    font-size: 12px;
  }
  .att-scroll.xlsx {
    background: #fff;
    color: #24292f;
  }
  .att-docx {
    padding: 12px;
    background: transparent;
  }
  .att-pptx {
    padding: 12px;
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
    padding: 12px;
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
  .att-doc {
    margin: auto;
    padding: 16px;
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
  .att-doc-ico {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    margin-bottom: 8px;
  }
  .att-doc-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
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
