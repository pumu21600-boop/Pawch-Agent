// 文件预览的纯函数：扩展名 → 预览形态（2026-11-14 阶段 A-2 自 App.svelte 平移）。
// App.svelte（loadPreview）与 PreviewPane.svelte 共用，改这里两边同步生效。

const RP_IMG_EXT = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif']);
const RP_PDF_EXT = new Set(['pdf']);
const RP_MEDIA_EXT = new Set(['mp4', 'm4v', 'webm', 'mov', 'mp3', 'wav', 'ogg', 'm4a', 'flac']);
const RP_DOCX_EXT = new Set(['docx']);
const RP_XLSX_EXT = new Set(['xlsx']);
const RP_PPTX_EXT = new Set(['pptx']);
const RP_DOC_EXT = new Set(['ppt', 'odt', 'ods', 'odp']);

export function extOf(path) {
  const i = String(path).lastIndexOf('.');
  return i > 0 ? String(path).slice(i + 1).toLowerCase() : '';
}

// 预览形态：image / pdf / media / docx / xlsx / pptx / doc / text
export function previewKind(path) {
  const e = extOf(path);
  if (RP_IMG_EXT.has(e)) return 'image';
  if (RP_PDF_EXT.has(e)) return 'pdf';
  if (RP_MEDIA_EXT.has(e)) return 'media';
  if (RP_DOCX_EXT.has(e)) return 'docx';
  if (RP_XLSX_EXT.has(e)) return 'xlsx';
  if (RP_PPTX_EXT.has(e)) return 'pptx';
  if (RP_DOC_EXT.has(e)) return 'doc';
  return 'text';
}

// 后端 200KB 头尾压缩标记（context::OMITTED_MARK）：压缩过的内容拿去保存会把中间
// 省略掉的部分整段写没——这类文件不给编辑，宁可不让改也不许写坏文件
export function previewTruncated(text) {
  return String(text || '').includes('……[中间省略');
}

function parseToolArgsObj(raw) {
  if (!raw) return null;
  if (typeof raw === 'object') return raw;
  try {
    return JSON.parse(String(raw));
  } catch {
    return null;
  }
}

/**
 * 为非 git 仓库的侧栏文本预览构造带红绿标记的行列表。
 * 支持 edit_file (old_string / new_string) 与 write_file (content)。
 */
export function buildPreviewDiffRows(content, diffTool) {
  const args = parseToolArgsObj(diffTool && diffTool.args);
  const fullText = String(content || '').replace(/\r\n/g, '\n');
  const fullLines = fullText.split('\n');
  if (!args) {
    return { rows: fullLines.map((s, i) => ({ t: 'ctx', o: i + 1, n: i + 1, s })), firstChangeIdx: -1 };
  }
  const hasOld = typeof args.old_string === 'string' || typeof args.old_str === 'string';
  const hasNew = typeof args.new_string === 'string' || typeof args.new_str === 'string';
  if (hasOld || hasNew) {
    const oldLines = String(args.old_string ?? args.old_str ?? '').replace(/\r\n/g, '\n').split('\n');
    const newLines = String(args.new_string ?? args.new_str ?? '').replace(/\r\n/g, '\n').split('\n');
    let pre = 0;
    while (pre < oldLines.length && pre < newLines.length && oldLines[pre] === newLines[pre]) pre++;
    let suf = 0;
    while (
      suf < oldLines.length - pre &&
      suf < newLines.length - pre &&
      oldLines[oldLines.length - 1 - suf] === newLines[newLines.length - 1 - suf]
    ) suf++;
    const delMid = oldLines.slice(pre, oldLines.length - suf);
    const addMid = newLines.slice(pre, newLines.length - suf);

    // 在当前文件内容里定位 newLines 的起始行
    let matchAt = -1;
    if (newLines.length > 0 && !(newLines.length === 1 && newLines[0] === '')) {
      for (let i = 0; i <= fullLines.length - newLines.length; i++) {
        let ok = true;
        for (let j = 0; j < newLines.length; j++) {
          if (fullLines[i + j] !== newLines[j]) {
            ok = false;
            break;
          }
        }
        if (ok) {
          matchAt = i;
          break;
        }
      }
    }
    const rows = [];
    let firstChangeIdx = -1;
    if (matchAt >= 0) {
      const changeStart = matchAt + pre;
      const changeEnd = matchAt + newLines.length - suf;
      let oldNo = 1;
      for (let i = 0; i < changeStart; i++) {
        rows.push({ t: 'ctx', o: oldNo, n: i + 1, s: fullLines[i] });
        oldNo++;
      }
      firstChangeIdx = rows.length;
      for (const dl of delMid) {
        rows.push({ t: 'del', o: oldNo++, n: '', s: dl });
      }
      for (let k = 0; k < addMid.length; k++) {
        rows.push({ t: 'add', o: '', n: changeStart + k + 1, s: addMid[k] });
      }
      for (let i = changeEnd; i < fullLines.length; i++) {
        rows.push({ t: 'ctx', o: oldNo, n: i + 1, s: fullLines[i] });
        oldNo++;
      }
      return { rows, firstChangeIdx };
    }
    // 文件后续又被修改导致原文未精准匹配：顶部展示本次工具的红绿 diff，下方保留全文
    firstChangeIdx = 0;
    for (let i = 0; i < delMid.length; i++) rows.push({ t: 'del', o: i + 1, n: '', s: delMid[i] });
    for (let i = 0; i < addMid.length; i++) rows.push({ t: 'add', o: '', n: i + 1, s: addMid[i] });
    rows.push({ t: 'sep', o: '', n: '', s: '── 以下为当前文件内容 ──' });
    for (let i = 0; i < fullLines.length; i++) rows.push({ t: 'ctx', o: i + 1, n: i + 1, s: fullLines[i] });
    return { rows, firstChangeIdx };
  }
  // write_file：只有明确新建文件（dels === 0）时才整篇标绿；覆写文件（dels > 0）因参数中不含旧文件全文，不整篇涂绿以免误导
  const delsNum = Number(diffTool && diffTool.dels);
  if (!Number.isFinite(delsNum) || delsNum === 0) {
    const rows = fullLines.map((s, i) => ({ t: 'add', o: '', n: i + 1, s }));
    return { rows, firstChangeIdx: rows.length ? 0 : -1 };
  }
  const rows = fullLines.map((s, i) => ({ t: 'ctx', o: i + 1, n: i + 1, s }));
  return { rows, firstChangeIdx: -1 };
}

/**
 * 解析标准 unified diff 文本为逐行结构（供 PreviewPane 与 GitPane 复用）。
 */
export function parseUnifiedDiffRows(text) {
  const out = [];
  let oldNo = 0;
  let newNo = 0;
  for (const ln of String(text || '').split('\n')) {
    if (ln.startsWith('diff --git ') || ln.startsWith('index ') || ln.startsWith('--- ') || ln.startsWith('+++ ') || ln.startsWith('new file ') || ln.startsWith('deleted file ')) {
      continue;
    }
    if (ln.startsWith('@@')) {
      const m = /@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(ln);
      if (m) {
        oldNo = parseInt(m[1], 10);
        newNo = parseInt(m[2], 10);
      }
      out.push({ t: 'hunk', o: '', n: '', s: ln });
    } else if (ln.startsWith('+')) {
      out.push({ t: 'add', o: '', n: newNo, s: ln.slice(1) });
      newNo += 1;
    } else if (ln.startsWith('-')) {
      out.push({ t: 'del', o: oldNo, n: '', s: ln.slice(1) });
      oldNo += 1;
    } else if (ln.startsWith('\\')) {
      out.push({ t: 'meta', o: '', n: '', s: ln });
    } else {
      out.push({ t: 'ctx', o: oldNo, n: newNo, s: ln.startsWith(' ') ? ln.slice(1) : ln });
      oldNo += 1;
      newNo += 1;
    }
  }
  return out;
}

/**
 * 从工具参数（edit_file / write_file）提取用于定位 diff 行的特征文本行列表。
 * 优先返回实际增删区间内非空、较具辨识度的行。
 */
export function extractToolAnchorLines(diffTool) {
  const args = parseToolArgsObj(diffTool && diffTool.args);
  if (!args) return { addLines: [], delLines: [] };
  const hasOld = typeof args.old_string === 'string' || typeof args.old_str === 'string';
  const hasNew = typeof args.new_string === 'string' || typeof args.new_str === 'string';
  const pick = (arr) => {
    const cleaned = arr.map((s) => s.trim()).filter((s) => s.length > 0);
    // 优先较长且非纯括号/符号的行，退化保留所有非空行
    const strong = cleaned.filter((s) => s.length >= 4 && !/^[{}\[\]();,]+$/.test(s));
    return strong.length ? strong : cleaned;
  };
  if (hasOld || hasNew) {
    const oldLines = String(args.old_string ?? args.old_str ?? '').replace(/\r\n/g, '\n').split('\n');
    const newLines = String(args.new_string ?? args.new_str ?? '').replace(/\r\n/g, '\n').split('\n');
    let pre = 0;
    while (pre < oldLines.length && pre < newLines.length && oldLines[pre] === newLines[pre]) pre++;
    let suf = 0;
    while (
      suf < oldLines.length - pre &&
      suf < newLines.length - pre &&
      oldLines[oldLines.length - 1 - suf] === newLines[newLines.length - 1 - suf]
    ) suf++;
    return {
      addLines: pick(newLines.slice(pre, newLines.length - suf)),
      delLines: pick(oldLines.slice(pre, oldLines.length - suf)),
    };
  }
  if (typeof args.content === 'string') {
    return {
      addLines: pick(args.content.replace(/\r\n/g, '\n').split('\n').slice(0, 40)),
      delLines: [],
    };
  }
  return { addLines: [], delLines: [] };
}
