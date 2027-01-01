import { tick } from 'svelte';
import { apiGet, apiPost } from '../api';
import { MAX_ATTACHMENT_BYTES, MAX_IMAGE_DIM, fitImageBounds, inferAttachmentMime } from '../attachments.js';
import { COMPOSER_KEY, readStorageMap } from '../session/draftStorage.js';
import { insertRefAt, pruneRefTokens, bindConvTokens } from '../chat.js';

export interface PendingAttachment {
  name: string;
  mime: string;
  data?: string | ArrayBuffer | null;
  path?: string;
  size?: number;
}

export interface PendingConv {
  id: string;
  title: string;
  text: string;
  omitted?: boolean;
}

export interface PendingFile {
  path: string;
  size?: number;
}

export interface PendingAbility {
  ref: string;
  [k: string]: unknown;
}

export interface RightPanelTabItem {
  key: string;
  kind?: string;
  title?: string;
  [k: string]: unknown;
}

export interface CtxSessionItem {
  id: string;
  title?: string;
  [k: string]: unknown;
}

interface ComposerDraftEntry {
  text?: string;
  atts?: PendingAttachment[];
  convs?: PendingConv[];
  refs?: string[];
  files?: PendingFile[];
  abilities?: PendingAbility[];
  dropped?: number;
  ts?: number;
}

export interface ComposerHelpersDeps {
  getInput: () => string;
  setInput: (v: string) => void;
  getComposerInputEl: () => HTMLTextAreaElement | null;
  getComposerHlEl: () => HTMLElement | null;
  getComposerComposing: () => boolean;
  getRefTokens: () => string[];
  setRefTokens: (v: string[]) => void;
  getPendingAttachments: () => PendingAttachment[];
  setPendingAttachments: (v: PendingAttachment[]) => void;
  getPendingConvs: () => PendingConv[];
  setPendingConvs: (v: PendingConv[]) => void;
  getPendingFiles: () => PendingFile[];
  setPendingFiles: (v: PendingFile[]) => void;
  getPendingAbilities: () => PendingAbility[];
  setPendingAbilities: (v: PendingAbility[]) => void;
  getRpTabs: () => RightPanelTabItem[];
  setRpTabs: (v: RightPanelTabItem[]) => void;
  setRpAttachment: (v: PendingAttachment | null) => void;
  setAttPreviewErr: (v: string) => void;
  setRightPanelOpen: (v: boolean) => void;
  setTerminalOpen: (v: boolean) => void;
  activateRpTab: (key: string) => void;
  setDropHover: (v: boolean) => void;
  setPlusMenuOpen: (v: boolean) => void;
  setCtxPickerOpen: (v: boolean) => void;
  setCtxQuery: (v: string) => void;
  setCtxLoading: (v: boolean) => void;
  setCtxTab: (v: string) => void;
  setCtxFiles: (v: string[]) => void;
  setCtxSessions: (v: CtxSessionItem[]) => void;
  setCtxSessionsLoading: (v: boolean) => void;
  setCtxMsg: (v: string) => void;
  getCurrentSessionId: () => string | null;
  curKey: () => string;
  getComposerNotices: () => Record<string, string>;
  confirmAsk: (msg: string, alertOnly?: boolean) => Promise<boolean>;
  send: () => void;
}

export function createComposerHelpers(deps: ComposerHelpersDeps) {
  let dragDepth = 0;
  let composerHlRo: ResizeObserver | null = null;
  let ctxFileSizes: Record<string, number> = {};

  function onFileSelect(e: Event) {
    const target = e.target as HTMLInputElement | null;
    const files = target?.files;
    if (!files || !files.length) return;
    for (let i = 0; i < files.length; i++) {
      addAttachmentFile(files[i]);
    }
    if (target) target.value = '';
  }

  async function addAttachmentFile(file: File) {
    if (file.size > MAX_ATTACHMENT_BYTES) {
      await deps.confirmAsk(`文件「${file.name}」超过 25MB 上限，可直接引用文件路径发送`, true);
      return;
    }
    // 对图片附件进行前端等比缩放与优质压缩（最长边 1536px，符合各大视觉模型规范且规避反代请求体体积限制）
    if (file.type && file.type.startsWith('image/')) {
      const reader = new FileReader();
      reader.onload = (ev) => {
        const rawData = ev.target?.result;
        if (typeof rawData !== 'string') return;
        const img = new Image();
        img.onload = () => {
          const { w, h } = fitImageBounds(img.width, img.height, MAX_IMAGE_DIM);
          const canvas = document.createElement('canvas');
          canvas.width = w;
          canvas.height = h;
          const ctx = canvas.getContext('2d');
          if (!ctx) return;
          ctx.drawImage(img, 0, 0, w, h);
          // 转为 0.85 压缩率的 jpeg，体积极小（百KB量级）且画质清晰
          const compressedData = canvas.toDataURL('image/jpeg', 0.85);
          deps.setPendingAttachments([
            ...deps.getPendingAttachments(),
            {
              name: file.name,
              mime: 'image/jpeg',
              data: compressedData,
              size: Math.round(compressedData.length * 0.75),
            },
          ]);
        };
        img.src = rawData;
      };
      reader.readAsDataURL(file);
      return;
    }

    // 非图片文件（视频/音频/其他）走标准直读
    const reader = new FileReader();
    reader.onload = (ev) => {
      const mime = inferAttachmentMime(file.name, file.type);
      deps.setPendingAttachments([
        ...deps.getPendingAttachments(),
        {
          name: file.name,
          mime,
          data: ev.target?.result,
          size: file.size,
        },
      ]);
    };
    reader.readAsDataURL(file);
  }

  function removeAttachment(index: number) {
    deps.setPendingAttachments(deps.getPendingAttachments().filter((_, i) => i !== index));
  }

  // 输入框附件预览（2026-11-10）：图片/视频/音频浮层直接看；文档类在浮层里给
  // 「用系统程序打开」（后端写临时文件 + 默认关联程序）。
  function openAttachmentTab(att: PendingAttachment) {
    deps.setAttPreviewErr('');
    deps.setRpAttachment(att);
    const tabs = deps.getRpTabs();
    if (tabs.some((t) => t.key === 'att')) {
      deps.setRpTabs(tabs.map((t) => (t.key === 'att' ? { ...t, kind: 'attachment', title: att.name } : t)));
    } else {
      deps.setRpTabs([...tabs, { key: 'att', kind: 'attachment', title: att.name }]);
    }
    deps.setRightPanelOpen(true);
    deps.setTerminalOpen(false);
    deps.activateRpTab('att');
  }

  async function openAttachmentExternal(att: PendingAttachment) {
    deps.setAttPreviewErr('');
    try {
      const body = att.data
        ? { name: att.name, mime: att.mime, data: att.data }
        : { name: att.name, mime: att.mime, path: att.path };
      await apiPost('/api/attachments/open', body);
    } catch (e: unknown) {
      deps.setAttPreviewErr(e instanceof Error ? e.message : '打开失败');
    }
  }

  function handlePaste(e: ClipboardEvent) {
    const files = e.clipboardData && e.clipboardData.files;
    if (files && files.length > 0) {
      let hasMedia = false;
      for (let i = 0; i < files.length; i++) {
        const file = files[i];
        if (file.type.startsWith('image/') || file.type.startsWith('video/') || file.type.startsWith('audio/') || file.size > 0) {
          hasMedia = true;
          addAttachmentFile(file);
        }
      }
      if (hasMedia) {
        e.preventDefault();
        return;
      }
    }
    const items = e.clipboardData && e.clipboardData.items;
    if (!items) return;
    for (let i = 0; i < items.length; i++) {
      const type = items[i].type || '';
      if (type.startsWith('image/') || type.startsWith('video/') || type.startsWith('audio/') || items[i].kind === 'file') {
        const file = items[i].getAsFile();
        if (file) {
          e.preventDefault();
          addAttachmentFile(file);
        }
      }
    }
  }

  function hasFiles(e: DragEvent) {
    const dt = e && e.dataTransfer;
    return !!dt && Array.prototype.indexOf.call(dt.types || [], 'Files') >= 0;
  }

  function onDragEnter(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth += 1;
    deps.setDropHover(true);
  }

  function onDragOver(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
  }

  function onDragLeave(e: DragEvent) {
    if (!hasFiles(e)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) deps.setDropHover(false);
  }

  function onDropZone(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    deps.setDropHover(false);
    handleDrop(e);
  }

  function handleDrop(e: DragEvent) {
    e.preventDefault();
    const files = e.dataTransfer && e.dataTransfer.files;
    if (!files || !files.length) return;
    for (let i = 0; i < files.length; i++) {
      const f = files[i];
      if (!f) continue;
      // 文件夹拖进来在 WebView 里是一个 size=0、无 mime 的伪 File——读出来是空内容，
      // 用户会以为加上了。当场说清楚，别静默。
      if (f.size === 0 && !f.type) {
        deps.confirmAsk(`「${f.name}」是空文件或文件夹，没有添加（文件夹请先压缩成 zip）`, true);
        continue;
      }
      addAttachmentFile(f);
    }
  }

  function syncComposerHl() {
    const hlEl = deps.getComposerHlEl();
    const inputEl = deps.getComposerInputEl();
    if (!hlEl || !inputEl) return;
    hlEl.scrollTop = inputEl.scrollTop;
  }

  function observeComposerHl(el: HTMLElement | null) {
    if (composerHlRo) composerHlRo.disconnect();
    if (!el || typeof ResizeObserver === 'undefined') return;
    composerHlRo = new ResizeObserver(() => syncComposerHl());
    composerHlRo.observe(el);
  }

  function autoRows(e: { target: HTMLTextAreaElement }) {
    const el = e.target;
    el.style.height = 'auto';
    el.style.height = Math.min(el.scrollHeight, 200) + 'px';
    syncComposerHl();
  }

  // 程序化改动 input 后手动回收高度（不触发 input 事件，autoRows 不会跑）
  function resetComposerHeight() {
    const el = deps.getComposerInputEl();
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = Math.min(el.scrollHeight, 200) + 'px';
    syncComposerHl();
  }

  /// 光标处命中引用 token（与 COMPOSER_REF_RE 同一把尺子）：back=找 s<pos≤e，
  /// del=找 s≤pos<e。命中返回 [start, end]（end 吃掉紧随的一个空格）。
  function composerTokenAt(text: string, pos: number, dir: 'back' | 'del'): [number, number] | null {
    const re = /(^|\s)([/@][^\s]+)/g;
    const refTokens = deps.getRefTokens();
    let m: RegExpExecArray | null;
    while ((m = re.exec(text))) {
      const s = m.index + m[1].length;
      let e = s + m[2].length;
      const hit = dir === 'back' ? s < pos && pos <= e : s <= pos && pos < e;
      if (!hit) continue;
      // 只有菜单插入的引用才整块删；手打的 /、@ 普通文字按字符删
      if (!refTokens.includes(m[2])) continue;
      if (text[e] === ' ') e += 1; // 引用插入时带尾随空格，删块连它一起
      return [s, e];
    }
    return null;
  }

  function removeComposerSpan([s, e]: [number, number]) {
    const el = deps.getComposerInputEl();
    if (!el) return;
    el.focus();
    el.setSelectionRange(s, e);
    let ok = false;
    try { ok = document.execCommand('delete'); } catch {}
    if (!ok) {
      el.setRangeText('', s, e, 'end');
      deps.setInput(el.value);
      autoRows({ target: el });
      syncComposerHl();
    }
  }

  function handleKey(e: KeyboardEvent) {
    // 中文输入法组词中的 Enter（isComposing/229）只负责确认候选词，不触发发送
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      deps.send();
      return;
    }
    if ((e.key === 'Backspace' || e.key === 'Delete') && !deps.getComposerComposing()) {
      const el = deps.getComposerInputEl();
      if (!el || el.selectionStart !== el.selectionEnd) return;
      const p = el.selectionStart;
      const input = deps.getInput() || '';
      const dir = e.key === 'Backspace' ? 'back' : 'del';
      if (dir === 'back' ? p === 0 : p >= input.length) return;
      const span = composerTokenAt(input, p, dir);
      if (!span) return;
      e.preventDefault();
      removeComposerSpan(span);
    }
  }

  async function insertAtCursor(text: string) {
    if (/^[/@]/.test(text)) {
      const tok = text.trimEnd();
      const refs = deps.getRefTokens();
      if (tok && !refs.includes(tok)) deps.setRefTokens([...refs, tok]);
    }
    const el = deps.getComposerInputEl();
    const input = deps.getInput();
    if (!el) {
      deps.setInput(input + text);
      return;
    }
    const s = el.selectionStart ?? input.length;
    const epos = el.selectionEnd ?? input.length;
    const r = insertRefAt(input, s, epos, text);
    deps.setInput(r.value);
    await tick();
    el.focus();
    el.setSelectionRange(r.caret, r.caret);
    resetComposerHeight();
  }

  async function loadCtxSessions() {
    deps.setCtxSessionsLoading(true);
    try {
      const r = await apiGet<{ sessions?: CtxSessionItem[] }>('/api/sessions?scope=workspace');
      const curSid = deps.getCurrentSessionId();
      deps.setCtxSessions((r.sessions || []).filter((s) => s.id !== curSid));
    } catch {
      deps.setCtxSessions([]);
    }
    deps.setCtxSessionsLoading(false);
  }

  async function openCtxPicker() {
    deps.setPlusMenuOpen(false);
    deps.setCtxPickerOpen(true);
    deps.setCtxQuery('');
    deps.setCtxLoading(true);
    deps.setCtxTab('files');
    loadCtxSessions();
    try {
      const r = await apiGet<{ files?: string[]; sizes?: Record<string, number> }>('/api/workspace/files');
      deps.setCtxFiles(r.files || []);
      ctxFileSizes = r.sizes || {};
    } catch {
      deps.setCtxFiles([]);
    }
    deps.setCtxLoading(false);
  }

  async function hydrateFileSizes(paths: string[]) {
    const uniq = Array.from(new Set((paths || []).filter(Boolean)));
    if (!uniq.length) return;
    await Promise.all(
      uniq.map(async (rel) => {
        try {
          const r = await apiGet<{ ok?: boolean; size?: number }>(
            `/api/workspace/stat?path=${encodeURIComponent(rel)}`,
            { cache: 'no-store' }
          );
          if (typeof r?.size !== 'number' || !Number.isFinite(r.size)) return;
          ctxFileSizes[rel] = r.size;
          const cur = deps.getPendingFiles();
          let changed = false;
          const next = cur.map((f) => {
            if (f.path === rel && f.size !== r.size) {
              changed = true;
              return { ...f, size: r.size };
            }
            return f;
          });
          if (changed) {
            deps.setPendingFiles(next);
            persistComposer(deps.curKey());
          }
        } catch {
          /* 文件不存在或越界时保持无体积显示，不阻塞插入 */
        }
      })
    );
  }

  function pickCtxFile(rel: string, size?: number) {
    deps.setCtxPickerOpen(false);
    const knownSize =
      typeof size === 'number' && Number.isFinite(size)
        ? size
        : typeof ctxFileSizes[rel] === 'number'
          ? ctxFileSizes[rel]
          : undefined;
    if (knownSize !== undefined) ctxFileSizes[rel] = knownSize;
    const pendingFiles = deps.getPendingFiles();
    const existing = pendingFiles.find((f) => f.path === rel);
    if (!existing) {
      deps.setPendingFiles([
        ...pendingFiles,
        knownSize !== undefined ? { path: rel, size: knownSize } : { path: rel },
      ]);
    } else if (knownSize !== undefined && existing.size !== knownSize) {
      deps.setPendingFiles(pendingFiles.map((f) => (f.path === rel ? { ...f, size: knownSize } : f)));
    }
    if (knownSize === undefined) {
      void hydrateFileSizes([rel]);
    }
    tick().then(() => deps.getComposerInputEl()?.focus());
    persistComposer(deps.curKey());
  }

  async function pickCtxSession(s: CtxSessionItem) {
    deps.setCtxPickerOpen(false);
    const pendingConvs = deps.getPendingConvs();
    if (pendingConvs.some((c) => c.id === s.id)) {
      tick().then(() => deps.getComposerInputEl()?.focus());
      return;
    }
    try {
      const r = await apiGet<{ messages?: { role?: string; content?: string }[]; title?: string; omitted?: boolean }>(
        `/api/sessions/transcript?id=${encodeURIComponent(s.id)}`
      );
      const lines = (r.messages || []).map((m) => `${m.role === 'user' ? '用户' : '助手'}: ${m.content}`);
      const text = lines.join('\n\n');
      const title = r.title || s.title || s.id;
      deps.setPendingConvs([
        ...deps.getPendingConvs().filter((c) => c.id !== s.id),
        { id: s.id, title, text, omitted: !!r.omitted },
      ]);
      persistComposer(deps.curKey());
      tick().then(() => deps.getComposerInputEl()?.focus());
    } catch (e: unknown) {
      deps.setCtxMsg(`读取对话失败: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  function composerMap(): Record<string, ComposerDraftEntry> {
    return readStorageMap(localStorage, COMPOSER_KEY) as Record<string, ComposerDraftEntry>;
  }

  function composerWrite(map: Record<string, ComposerDraftEntry>) {
    try {
      localStorage.setItem(COMPOSER_KEY, JSON.stringify(map));
    } catch {
      /* 配额满：本次不落盘，内存里的草稿仍在 */
    }
  }

  /// 把当前输入区存到 key 名下；空输入 = 删除该会话的草稿。
  function persistComposer(key: string) {
    const map = composerMap();
    const entry = {
      text: deps.getInput(),
      atts: deps.getPendingAttachments(),
      convs: deps.getPendingConvs(),
      refs: deps.getRefTokens(),
      files: deps.getPendingFiles(),
      abilities: deps.getPendingAbilities(),
      ts: Date.now(),
    };
    const empty = !entry.text.trim() && !entry.atts.length && !entry.convs.length && !entry.files.length && !entry.abilities.length;
    if (empty) {
      if (map[key]) {
        delete map[key];
        composerWrite(map);
      }
      return;
    }
    try {
      localStorage.setItem(COMPOSER_KEY, JSON.stringify({ ...map, [key]: entry }));
    } catch {
      map[key] = {
        text: entry.text,
        atts: [],
        convs: entry.convs,
        refs: entry.refs,
        files: entry.files,
        abilities: entry.abilities,
        dropped: entry.atts.length,
        ts: entry.ts,
      };
      composerWrite(map);
    }
  }

  /// 载入 key 名下的草稿（没有就清空输入区）。附件被配额挤掉时留一句可见说明。
  function restoreComposer(key: string) {
    const map = composerMap();
    const e = map[key];
    const nextInput = e && typeof e.text === 'string' ? e.text : '';
    deps.setInput(nextInput);
    deps.setRefTokens(e && Array.isArray(e.refs) ? pruneRefTokens(e.refs, nextInput) : []);
    deps.setPendingAttachments(e && Array.isArray(e.atts) ? e.atts : []);
    deps.setPendingConvs(e && Array.isArray(e.convs) ? bindConvTokens(e.convs, nextInput) : []);
    const restoredFiles = e && Array.isArray(e.files) ? e.files.filter((f) => f && f.path) : [];
    deps.setPendingFiles(restoredFiles);
    const missingSizes = restoredFiles.filter((f) => typeof f.size !== 'number').map((f) => f.path);
    if (missingSizes.length) void hydrateFileSizes(missingSizes);
    deps.setPendingAbilities(e && Array.isArray(e.abilities) ? e.abilities.filter((a) => a && a.ref) : []);
    if (e && e.dropped) {
      deps.getComposerNotices()[key] = `[通知] 刷新前的 ${e.dropped} 个附件体积较大，未能随草稿保留；请重新添加`;
      delete map[key];
      composerWrite(map);
    }
    tick().then(() => resetComposerHeight());
  }

  return {
    onFileSelect,
    addAttachmentFile,
    removeAttachment,
    openAttachmentTab,
    openAttachmentExternal,
    handlePaste,
    hasFiles,
    onDragEnter,
    onDragOver,
    onDragLeave,
    onDropZone,
    handleDrop,
    syncComposerHl,
    observeComposerHl,
    autoRows,
    resetComposerHeight,
    composerTokenAt,
    removeComposerSpan,
    handleKey,
    insertAtCursor,
    loadCtxSessions,
    openCtxPicker,
    pickCtxFile,
    hydrateFileSizes,
    pickCtxSession,
    composerMap,
    composerWrite,
    persistComposer,
    restoreComposer,
  };
}
