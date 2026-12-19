<script>
  // 插件制作器（2026-12-05 从 plugins/plugin-maker 的 iframe 弹窗迁成宿主 Svelte 模态）。
  // 表单：需求 + 工作区；确定后在所选工作区新建对话并预填「需求 + 插件契约规范」，
  // 不代发（用户自己审、自己回车）。提示词模板来自 /api/plugin-maker/prompt（运行时可改）。
  import { onMount, createEventDispatcher } from 'svelte';
  import Select from '../Select.svelte';
  import { backdropClose } from './dom.js';
  import { apiGet } from './api';
  import hostApiDts from './plugins/hostApi.d.ts?raw';

  export let onCreate = async () => ({ ok: false, error: '未接入' });
  export let uiOps = [];

  const dispatch = createEventDispatcher();
  let requirements = '';
  let reqEl;
  let workspace = '';
  let options = [];
  let template = '';
  let wat = '';
  let pluginsDir = '';
  let loading = true;
  let busy = false;
  let msg = '';
  let msgErr = false;

  // 需求框固定宽度、随内容自动增行（不要拖拽手柄）；超过上限内部滚动
  function growReq() {
    if (!reqEl) return;
    reqEl.style.height = 'auto';
    reqEl.style.height = Math.min(reqEl.scrollHeight, 220) + 'px';
  }
  function baseName(p) {
    return String(p || '').split(/[\\/]/).filter(Boolean).pop() || String(p || '');
  }
  const api = (url) => apiGet(url, { cache: 'no-store' });

  onMount(async () => {
    try {
      const [p, w] = await Promise.all([api('/api/plugin-maker/prompt'), api('/api/workspace')]);
      template = p.prompt || '';
      wat = (p.wat || '').trim();
      pluginsDir = p.plugins_dir || '';
      if (!template.trim()) {
        msg = '提示词模板为空：请检查 prompts/plugin-maker.md';
        msgErr = true;
      }
      const current = w.current || '';
      const recent = w.recent || [];
      const seen = new Set();
      const list = [];
      for (const x of [current, ...recent]) {
        const k = String(x || '').toLowerCase();
        if (x && !seen.has(k)) {
          seen.add(k);
          list.push(x);
        }
      }
      if (!list.length) list.push('');
      options = list.map((x) => ({ value: x, label: (x === current ? '（当前）' : '') + (baseName(x) || '工作区') }));
      workspace = current || list[0] || '';
    } catch (e) {
      msg = '读取模板/工作区失败：' + (e.message || e);
      msgErr = true;
    } finally {
      loading = false;
    }
  });

  function buildPrompt(req, ws) {
    const base = template
      .replaceAll('{{REQUIREMENTS}}', req)
      .replaceAll('{{WORKSPACE}}', ws)
      .replaceAll('{{PLUGINS_DIR}}', pluginsDir)
      .replaceAll('{{WAT_TPL}}', wat);
    const opsJson = Array.isArray(uiOps) && uiOps.length
      ? `\n\n### 可用宿主 UI_OPS 清单\n\`\`\`json\n${JSON.stringify(uiOps, null, 2)}\n\`\`\``
      : '';
    const dtsBlock = hostApiDts
      ? `\n\n### 宿主插件 SDK 类型契约 (hostApi.d.ts)\n\`\`\`ts\n${hostApiDts.trim()}\n\`\`\``
      : '';
    return `${base}${dtsBlock}${opsJson}`;
  }

  async function submit() {
    const req = requirements.trim();
    if (!req || busy || !template.trim()) return;
    busy = true;
    msg = '正在新建对话…';
    msgErr = false;
    try {
      const r = await onCreate({ workspace, text: buildPrompt(req, workspace) });
      if (!r || !r.ok) {
        msg = (r && r.error) || '新建对话失败';
        msgErr = true;
      }
    } catch (e) {
      msg = '新建对话失败：' + (e.message || e);
      msgErr = true;
    }
    busy = false;
  }

  function onKey(e) {
    if (e.key === 'Escape') {
      e.stopPropagation();
      dispatch('close');
    } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      submit();
    }
  }
</script>

<svelte:window on:keydown={onKey} />

<div class="pm-back" role="presentation" use:backdropClose={() => dispatch('close')}></div>
<div class="pm-modal" role="dialog" aria-modal="true" aria-label="新建插件">
  <div class="modal-top-bar">
    <button class="pm-x" title="关闭" aria-label="关闭" on:click={() => dispatch('close')}>×</button>
  </div>

  <label class="pm-label" for="pm-req">需求</label>
  <textarea id="pm-req" bind:this={reqEl} bind:value={requirements} rows="5" spellcheck="false" on:input={growReq}></textarea>

  <div class="pm-ws">
    <label class="pm-label">工作区</label>
    <Select bind:value={workspace} options={options} title="新对话所在工作区" preferUp />
  </div>

  <div class="pm-msg" class:err={msgErr}>{loading ? '读取中…' : msg}</div>

  <div class="pm-foot">
    <button class="pm-cancel" on:click={() => dispatch('close')}>取消</button>
    <button class="pm-go" disabled={loading || busy || !requirements.trim() || !template.trim()} on:click={submit}>确定</button>
  </div>
</div>

<style>
  .pm-back {
    position: fixed;
    inset: 0;
    z-index: 40;
    /* 2026-12-05 用户：插件制作器开在设置弹窗里，设置已有黑遮罩；这里不再叠第二层黑，
       只保留透明点击层（点外面仍然关闭）。 */
    background: transparent;
  }
  .pm-modal {
    box-sizing: border-box;
    position: fixed;
    z-index: 41;
    /* 不用 transform 居中：transform 会成为内部 fixed 下拉的包含块，菜单一超出
       弹窗就被 overflow 裁出横竖滚动条。inset:0 + margin:auto 同效且不产生包含块。 */
    inset: 0;
    margin: auto;
    height: fit-content;
    width: min(560px, calc(100vw - 48px));
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    background: var(--glass-float);
    border: 1.5px solid var(--settings-nav-line);
    border-radius: 12px;
    padding: 16px 18px 14px;
    box-shadow: 0 18px 48px rgb(0 0 0 / 40%);
  }
  .pm-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 12px;
  }
  .pm-head b {
    font-size: 14px;
    color: var(--g7);
  }
  .pm-x {
    border: none;
    background: transparent;
    color: var(--g5);
    font-size: 18px;
    line-height: 1;
    cursor: pointer;
    padding: 2px 6px;
    border-radius: 6px;
  }
  .pm-x:hover {
    color: var(--g7);
    background: transparent;
  }
  .pm-label {
    display: block;
    font-size: 13px;
    color: var(--g7);
    margin-bottom: 6px;
  }
  textarea {
    box-sizing: border-box;
    width: 100%;
    min-height: 110px;
    max-height: 220px;
    resize: none;
    overflow-y: auto;
    padding: 9px 10px;
    border: 1.5px solid var(--settings-nav-line);
    border-radius: 8px;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 13px;
    line-height: 1.6;
    outline: none;
  }
  textarea:focus {
    border-color: var(--g6);
  }
  .pm-ws {
    margin-top: 12px;
  }
  .pm-msg {
    min-height: 18px;
    margin-top: 10px;
    font-size: 12px;
    color: var(--g5);
    white-space: pre-wrap;
    word-break: break-all;
  }
  .pm-msg.err {
    color: var(--tint-red-fg);
  }
  .pm-foot {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
    padding-top: 12px;
  }
  .pm-foot button {
    padding: 6px 16px;
    border-radius: 8px;
    border: 1.5px solid var(--settings-nav-line);
    background: transparent;
    color: var(--g6);
    font-size: 13px;
    cursor: pointer;
  }
  .pm-foot button:hover:not(:disabled) {
    color: var(--g7);
    border-color: var(--g6);
  }
  .pm-foot .pm-go {
    color: var(--g7);
    font-weight: 560;
  }
  .pm-foot button:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
