// Office 文件预览动作（2026-12-05 对齐 ZCode 的渲染路线）：
// docx = docx-preview 按页渲染；pptx = @aiden0z/pptx-renderer 按幻灯片渲染；
// xlsx = SheetJS + canvas 网格（合并单元格/列宽/行高/样式）。全部纯预览、按需动态加载。
const rawSrc = (p) => `/api/workspace/raw?path=${encodeURIComponent(p)}`;

function readFailure(status) {
  return new Error(`读取失败: HTTP ${status}`);
}

function docxAction(node, initial, srcOf) {
  let token = 0;
  async function render(p) {
    const my = ++token;
    node.innerHTML = '<div class="rp-preview">渲染中…</div>';
    try {
      const buf = await fetch(srcOf(p)).then((r) => {
        if (!r.ok) throw readFailure(r.status);
        return r.arrayBuffer();
      });
      const { renderAsync } = await import('docx-preview');
      if (my !== token) return;
      node.innerHTML = '';
      await renderAsync(buf, node, undefined, {
        className: 'docx',
        inWrapper: true,
        breakPages: true,
        ignoreWidth: false,
        ignoreHeight: false,
        renderHeaders: true,
        renderFooters: true,
        useBase64URL: true,
      });
    } catch (e) {
      if (my === token) node.innerHTML = `<div class="rp-preview">docx 渲染失败：${e && e.message ? e.message : e}</div>`;
    }
  }
  render(initial);
  return { update: (p) => render(p), destroy: () => { token++; node.innerHTML = ''; } };
}
export function docxPreview(node, path) {
  return docxAction(node, path, (p) => rawSrc(p));
}
export function docxDataPreview(node, url) {
  return docxAction(node, url, () => url);
}

function pptxAction(node, initial, srcOf) {
  let token = 0;
  let viewer = null;
  async function render(p) {
    const my = ++token;
    try { viewer?.destroy?.(); } catch {}
    viewer = null;
    node.innerHTML = '<div class="rp-preview">渲染中…</div>';
    try {
      const buf = await fetch(srcOf(p)).then((r) => {
        if (!r.ok) throw readFailure(r.status);
        return r.arrayBuffer();
      });
      const { PptxRenderer } = await import('@aiden0z/pptx-renderer/browser');
      if (my !== token) return;
      node.innerHTML = '';
      viewer = new PptxRenderer(node, { fitMode: 'contain', width: Math.max(320, node.clientWidth) });
      await viewer.preview(buf);
    } catch (e) {
      if (my === token) node.innerHTML = `<div class="rp-preview">pptx 渲染失败：${e && e.message ? e.message : e}</div>`;
    }
  }
  render(initial);
  return {
    update: (p) => render(p),
    destroy: () => { token++; try { viewer?.destroy?.(); } catch {} node.innerHTML = ''; },
  };
}
export function pptxPreview(node, path) {
  return pptxAction(node, path, (p) => rawSrc(p));
}
export function pptxDataPreview(node, url) {
  return pptxAction(node, url, () => url);
}

const XLSX_MAX_ROWS = 300;
const XLSX_MAX_COLS = 80;

function xlsxColor(c) {
  const rgb = c && (c.rgb || c.argb);
  if (!rgb || typeof rgb !== 'string') return null;
  const v = rgb.length === 8 ? rgb.slice(2) : rgb;
  return /^[0-9a-f]{6}$/i.test(v) ? '#' + v : null;
}

function xlsxAction(node, initial, srcOf) {
  let token = 0;
  async function render(p) {
    const my = ++token;
    node.innerHTML = '<div class="rp-preview">读取中…</div>';
    try {
      const buf = await fetch(srcOf(p)).then((r) => {
        if (!r.ok) throw readFailure(r.status);
        return r.arrayBuffer();
      });
      const XLSX = await import('xlsx/dist/xlsx.full.min.js');
      const wb = XLSX.read(new Uint8Array(buf), { type: 'array', cellStyles: true });
      if (my !== token) return;
      node.innerHTML = '';
      for (const name of wb.SheetNames) {
        const ws = wb.Sheets[name];
        if (!ws || !ws['!ref']) continue;
        const wrap = document.createElement('div');
        wrap.className = 'rp-xlsx-sheet';
        const title = document.createElement('div');
        title.className = 'rp-xlsx-name';
        title.textContent = name;
        wrap.appendChild(title);
        const range = XLSX.utils.decode_range(ws['!ref']);
        const maxR = Math.min(range.e.r, range.s.r + XLSX_MAX_ROWS - 1);
        const maxC = Math.min(range.e.c, range.s.c + XLSX_MAX_COLS - 1);
        const cols = [];
        const rows = [];
        for (let c = range.s.c; c <= maxC; c++) {
          const meta = ws['!cols'] && ws['!cols'][c];
          cols.push(Math.max(36, Math.round((meta && (meta.wpx || meta.wch * 7 + 5)) || 80)));
        }
        for (let r = range.s.r; r <= maxR; r++) {
          const meta = ws['!rows'] && ws['!rows'][r];
          rows.push(Math.max(20, Math.round((meta && (meta.hpx || meta.hpt * 96 / 72)) || 22)));
        }
        const totalW = cols.reduce((a, b) => a + b, 0);
        const totalH = rows.reduce((a, b) => a + b, 0);
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        const canvas = document.createElement('canvas');
        canvas.className = 'rp-xlsx-canvas';
        canvas.width = Math.ceil(totalW * dpr);
        canvas.height = Math.ceil(totalH * dpr);
        canvas.style.width = totalW + 'px';
        canvas.style.height = totalH + 'px';
        const ctx = canvas.getContext('2d');
        ctx.scale(dpr, dpr);
        ctx.fillStyle = '#fff';
        ctx.fillRect(0, 0, totalW, totalH);
        const covered = new Set();
        const merges = ws['!merges'] || [];
        for (const m of merges) {
          for (let r = m.s.r; r <= Math.min(m.e.r, maxR); r++) {
            for (let c = m.s.c; c <= Math.min(m.e.c, maxC); c++) {
              if (r !== m.s.r || c !== m.s.c) covered.add(r + ':' + c);
            }
          }
        }
        for (let r = range.s.r; r <= maxR; r++) {
          const y = rows.slice(0, r - range.s.r).reduce((a, b) => a + b, 0);
          for (let c = range.s.c; c <= maxC; c++) {
            if (covered.has(r + ':' + c)) continue;
            const x = cols.slice(0, c - range.s.c).reduce((a, b) => a + b, 0);
            const cell = ws[XLSX.utils.encode_cell({ r, c })];
            let w = cols[c - range.s.c];
            let h = rows[r - range.s.r];
            const merge = merges.find((m) => m.s.r === r && m.s.c === c);
            if (merge) {
              w = cols.slice(c - range.s.c, Math.min(merge.e.c, maxC) - range.s.c + 1).reduce((a, b) => a + b, 0);
              h = rows.slice(r - range.s.r, Math.min(merge.e.r, maxR) - range.s.r + 1).reduce((a, b) => a + b, 0);
            }
            const st = cell && cell.s;
            if (st && st.fill && st.fill.patternType === 'solid') {
              const fc = xlsxColor(st.fill.fgColor);
              if (fc) { ctx.fillStyle = fc; ctx.fillRect(x, y, w, h); }
            }
            ctx.strokeStyle = '#e2e2e2';
            ctx.lineWidth = 0.5;
            ctx.strokeRect(x + 0.25, y + 0.25, w - 0.5, h - 0.5);
            if (cell) {
              const text = String(cell.w ?? cell.v ?? '');
              if (text) {
                const f = (st && st.font) || {};
                const size = Math.max(9, (f.sz || 11) * 96 / 72);
                ctx.font = `${f.italic ? 'italic ' : ''}${f.bold ? 'bold ' : ''}${size}px "Segoe UI","Microsoft YaHei",sans-serif`;
                ctx.fillStyle = xlsxColor(f.color) || '#1a1a1a';
                const al = st && st.alignment;
                ctx.textAlign = al && al.horizontal === 'right' ? 'right' : al && al.horizontal === 'center' ? 'center' : 'left';
                ctx.textBaseline = al && al.vertical === 'top' ? 'top' : 'middle';
                const pad = 5;
                const tx = ctx.textAlign === 'right' ? x + w - pad : ctx.textAlign === 'center' ? x + w / 2 : x + pad;
                const ty = ctx.textBaseline === 'top' ? y + pad : y + h / 2;
                ctx.save();
                ctx.beginPath();
                ctx.rect(x, y, w, h);
                ctx.clip();
                ctx.fillText(text, tx, ty, Math.max(4, w - pad * 2));
                ctx.restore();
              }
            }
          }
        }
        const body = document.createElement('div');
        body.className = 'rp-xlsx-body';
        body.appendChild(canvas);
        wrap.appendChild(body);
        node.appendChild(wrap);
        if (range.e.r > maxR || range.e.c > maxC) {
          const note = document.createElement('div');
          note.className = 'rp-note';
          note.textContent = '表格较大，预览只显示前 300 行 / 80 列';
          node.appendChild(note);
        }
      }
    } catch (e) {
      if (my === token) node.innerHTML = `<div class="rp-preview">xlsx 渲染失败：${e && e.message ? e.message : e}</div>`;
    }
  }
  render(initial);
  return { update: (p) => render(p), destroy: () => { token++; node.innerHTML = ''; } };
}
export function xlsxPreview(node, path) {
  return xlsxAction(node, path, (p) => rawSrc(p));
}
export function xlsxDataPreview(node, url) {
  return xlsxAction(node, url, () => url);
}
