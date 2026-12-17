<script>
  import { tick } from 'svelte';
  import Select from '../Select.svelte';
  import { ApiError, apiGet, apiPost } from './api';

  export let tab = '';
  // 模型配置分区的状态本体在 App 侧（模型快选菜单/上下文圆环/发送路径都读同一份），
  // 这里只做设置分区的界面半边：输入框全部 bind 回根，保存动作调根的 autoSave
  export let providers = [];
  export let configs = [];
  export let activeConfigId = '';
  export let configLabel = () => '';
  export let manageConfig = () => {};
  export let newConfig = () => {};
  export let deleteConfig = () => {};
  export let providerId = '';
  export let onProviderChange = () => {};
  /// 「API 格式」三选（openai/anthropic/responses）与「自动补后缀」勾选
  export let protocol = 'openai';
  export let autoSuffix = true;
  export let baseUrl = '';
  export let apiKey = '';
  export let typingHint = '';
  export let clearKey = () => {};
  export let configName = '';
  export let model = '';
  export let savedModels = [];
  /// 当前配置的「每模型参数覆盖」（键=模型 id）
  export let modelParams = {};
  export let fetchModels = () => {};
  export let capabilities = { tools: true, vision: false, video: false, audio: false };

  let keyPool = [];
  let lastPoolSig = '';
  let addKeyOpen = false;
  let addKeyText = '';
  let addKeyInput;
  let addKeyErr = '';
  let dragKeyIdx = null;

  async function loadKeyPool() {
    try {
      const r = await apiGet('/api/models/key-pool', { cache: 'no-store' });
      keyPool = Array.isArray(r.keys) ? r.keys : [];
    } catch {
      keyPool = [];
    }
  }

  async function openAddKey() {
    addKeyOpen = true;
    addKeyText = '';
    addKeyErr = '';
    await tick();
    addKeyInput && addKeyInput.focus();
  }

  function closeAddKey() {
    addKeyOpen = false;
    addKeyText = '';
    addKeyErr = '';
  }

  async function submitAddKey(rawVal) {
    const val = String(rawVal ?? addKeyText).trim();
    if (!val) {
      addKeyErr = '请输入 API Key';
      return;
    }
    addKeyErr = '';
    try {
      const d = await apiPost('/api/models/key-pool/manage', { action: 'add', key: val });
      if (Array.isArray(d.keys)) keyPool = d.keys;
      if (typeof d.key_hint === 'string') typingHint = d.key_hint;
      apiKey = '';
      closeAddKey();
    } catch (e) {
      addKeyErr = e.message || String(e);
    }
  }

  async function removePoolKey(idx) {
    try {
      const d = await apiPost('/api/models/key-pool/manage', { action: 'remove', index: idx });
      if (Array.isArray(d.keys)) {
        keyPool = d.keys;
        if (typeof d.key_hint === 'string') typingHint = d.key_hint;
      }
    } catch {}
  }

  async function movePoolKey(from, to) {
    if (from === to || from < 0 || to < 0 || from >= keyPool.length || to >= keyPool.length) return;
    try {
      const d = await apiPost('/api/models/key-pool/manage', { action: 'move', from, to });
      if (Array.isArray(d.keys)) {
        keyPool = d.keys;
        if (typeof d.key_hint === 'string') typingHint = d.key_hint;
      }
    } catch {}
  }

  $: {
    const sig = `${tab}|${activeConfigId}|${typingHint}`;
    if (tab === 'model' && sig !== lastPoolSig) {
      lastPoolSig = sig;
      loadKeyPool();
    }
  }
  export let autoSave = () => {};
  export let confirm = async () => true;

  let openModel = ''; // 展开参数面板的模型
  let addOpen = false; // 「+ 添加模型」展开的输入行
  let addText = ''; // 手动添加模型 id
  let addErr = '';
  let addInput = null;
  let rowTest = {}; // 模型 id → { state: 'testing'|'ok'|'fail', text }
  let rowTestTimers = {}; // 结果 2 秒后自动收掉（避免测试记录常驻）
  let rowCtxErr = {}; // 模型 id → 上下文长度校验错误

  const CAPS = [
    ['tools', '工具调用'],
    ['vision', '图片解析'],
    ['video', '视频解析'],
    ['audio', '音频解析'],
  ];
  // 每模型可覆盖的四项数值参数
  const NUM_FIELDS = [
    ['context_length', '最大上下文长度'],
    ['max_output_tokens', '最大输出长度'],
    ['temperature', '温度'],
    ['top_p', 'top_p'],
  ];

  /// 某模型的覆盖值（没填 = 空，运行时会回落配置级/渠道默认）
  function eff(m, key) {
    const p = (modelParams || {})[m] || {};
    return p[key] !== undefined && p[key] !== null ? p[key] : null;
  }
  function hasOverride(m, key) {
    return eff(m, key) !== null;
  }
  function effCaps(m) {
    const p = (modelParams || {})[m] || {};
    return p.capabilities || capabilities;
  }

  /// 改某个模型的一项覆盖：null/空 = 删除该项（回落配置级）；
  /// 整条记录空了就把该模型从 model_params 里删掉
  function patchModel(m, patch) {
    const next = { ...(modelParams || {}) };
    const cur = { ...(next[m] || {}) };
    for (const [k, v] of Object.entries(patch)) {
      if (v === null || v === undefined || v === '') delete cur[k];
      else cur[k] = v;
    }
    if (Object.keys(cur).length === 0) delete next[m];
    else next[m] = cur;
    modelParams = next;
    autoSave({ model_params: next }, 0);
  }
  function setCap(m, key, val) {
    patchModel(m, { capabilities: { ...effCaps(m), [key]: val } });
  }
  function setNum(m, key, raw) {
    const s = String(raw == null ? '' : raw).trim();
    if (key === 'context_length') {
      if (s === '') {
        if (rowCtxErr[m]) {
          const nextErr = { ...rowCtxErr };
          delete nextErr[m];
          rowCtxErr = nextErr;
        }
        patchModel(m, { context_length: null });
        return;
      }
      const n = Math.floor(Number(s));
      if (!Number.isFinite(n) || n <= 0) {
        rowCtxErr = { ...rowCtxErr, [m]: '上下文长度必须为大于 0 的整数' };
        return;
      }
      if (rowCtxErr[m]) {
        const nextErr = { ...rowCtxErr };
        delete nextErr[m];
        rowCtxErr = nextErr;
      }
      patchModel(m, { context_length: n });
      return;
    }
    const n = Number(s);
    patchModel(m, { [key]: s === '' || !Number.isFinite(n) ? null : n });
  }
  async function removeModel(m) {
    const list = (savedModels || []).filter((x) => x !== m);
    if (!list.length) {
      rowTest = { ...rowTest, [m]: { state: 'fail', text: '至少要保留一个模型' } };
      return;
    }
    if (!(await confirm(`删除模型「${m}」？`))) return;
    const nextModel = list.includes(model) ? model : list[0];
    const nextParams = { ...(modelParams || {}) };
    delete nextParams[m];
    if (openModel === m) openModel = '';
    modelParams = nextParams;
    autoSave({ models: list, model: nextModel, model_params: nextParams }, 0);
  }
  function openAdd() {
    addOpen = true;
    addErr = '';
    tick().then(() => addInput?.focus());
  }
  function closeAdd() {
    addOpen = false;
    addText = '';
    addErr = '';
  }
  function addModel() {
    const id = addText.trim();
    if (!id) return;
    const list = savedModels || [];
    if (list.includes(id)) {
      addErr = '这个模型已经在列表里';
      return;
    }
    closeAdd();
    autoSave({ models: [...list, id], model: model || id }, 0);
  }
  /// 单模型连通性：后端用这个模型真发一条极短补全（不是只看模型清单）。
  /// 结果带协议与目标 URL（2026-11-11）：失败能立刻看出「按错协议打错门」。
  const protoLabel = (p) =>
    p === 'anthropic-messages'
      ? 'Anthropic Messages'
      : p === 'openai-responses'
        ? 'Responses'
        : p === 'google-gemini'
          ? 'Google Gemini'
          : 'Chat Completions';
  async function testModelConn(m) {
    clearTimeout(rowTestTimers[m]);
    rowTest = { ...rowTest, [m]: { state: 'testing', text: '测试中…' } };
    try {
      const d = await apiPost('/api/models/test', { base_url: baseUrl, api_key: apiKey, model: m });
      if (!d.ok) {
        const where_ = d.url ? `（${protoLabel(d.protocol)} → ${d.url}）` : '';
        throw new Error((d.error || '连接失败') + where_);
      }
      rowTest = {
        ...rowTest,
        [m]: {
          state: 'ok',
          text: `连通（${d.latency_ms}ms · ${protoLabel(d.protocol)}）${d.reply ? ' · ' + d.reply : ''}`,
        },
      };
    } catch (e) {
      const d = e instanceof ApiError && e.body && typeof e.body === 'object' ? e.body : null;
      const where_ = d && d.url ? `（${protoLabel(d.protocol)} → ${d.url}）` : '';
      const msg = d && d.error ? d.error + where_ : (e.message || String(e));
      rowTest = { ...rowTest, [m]: { state: 'fail', text: '连接失败：' + msg } };
    }
    // 结果只留 2 秒（用户 2026-11-10：连通提示两秒后消失）
    rowTestTimers[m] = setTimeout(() => {
      const next = { ...rowTest };
      delete next[m];
      rowTest = next;
      delete rowTestTimers[m];
    }, 2000);
  }
  /// 直接改模型 id：列表、model_params 的键、当前模型三处一起迁移
  function renameModel(oldId, newId) {
    const id = String(newId || '').trim();
    const list = savedModels || [];
    if (!id || id === oldId || list.includes(id)) return;
    const nextList = list.map((x) => (x === oldId ? id : x));
    const nextParams = { ...(modelParams || {}) };
    if (nextParams[oldId] !== undefined) {
      nextParams[id] = nextParams[oldId];
      delete nextParams[oldId];
    }
    modelParams = nextParams;
    if (openModel === oldId) openModel = id;
    autoSave({ models: nextList, model: model === oldId ? id : model, model_params: nextParams }, 0);
  }
</script>

{#if tab === 'model'}
  <div class="field">
    <label>配置</label>
    <div class="config-row">
      <Select
        value={activeConfigId}
        title="切换配置"
        options={configs.map((c) => ({
          value: c.id,
          label: configLabel(c),
          hint: c.has_key ? '' : '无key',
        }))}
        on:change={(e) => manageConfig('apply', e.detail)}
      />
      <button
        class="btn cfg-del"
        title={configs.length <= 1 ? '至少保留一套配置' : '删除当前配置'}
        disabled={configs.length <= 1}
        on:click={deleteConfig}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        ><path d="M3 6h18" /><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" /><path
            d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"
          /></svg>
      </button>
      <button class="chip add primary" on:click={newConfig}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
        新建配置
      </button>
    </div>
  </div>

  <div class="field">
    <label>配置名称</label>
    <input
      data-field="configName"
      bind:value={configName}
      on:input={() => autoSave({ name: configName })}
    />
  </div>

  <div class="field">
    <label>供应商</label>
    <Select
      value={providerId}
      title="供应商预设"
      options={[
        ...providers.map((p) => ({ value: p.id, label: p.name })),
        // 老渠道可能还挂在已下架的预设 id 上：回显为「旧预设」，不主动改它
        ...(providerId && !providers.some((p) => p.id === providerId)
          ? [{ value: providerId, label: providerId + '（旧预设）' }]
          : []),
      ]}
      on:change={(e) => {
        providerId = e.detail;
        onProviderChange();
      }}
    />
  </div>

  <!-- API 格式三选（2026-11-11）：预设不背协议的账，任何厂商的双协议端点都从这里锁 -->
  <div class="field">
    <label>API 格式</label>
    <Select
      value={protocol}
      title="API 格式"
      options={[
        { value: 'openai', label: 'Chat Completions（/chat/completions）' },
        { value: 'anthropic', label: 'Anthropic Messages（/v1/messages）' },
        { value: 'responses', label: 'Responses（/responses）' },
        { value: 'gemini', label: 'Google Gemini（:streamGenerateContent）' },
      ]}
      on:change={(e) => {
        protocol = e.detail;
        autoSave({ protocol });
      }}
    />
    <label class="cap-check" title="不勾时 Base URL 就是最终地址，原样直发一个字符不加">
      <input
        type="checkbox"
        checked={autoSuffix}
        on:change={(e) => {
          autoSuffix = e.currentTarget.checked;
          autoSave({ auto_suffix: autoSuffix });
        }}
      />
      自动补后缀
    </label>
  </div>

  <div class="field">
    <label>Base URL</label>
    <input
      data-field="baseUrl"
      bind:value={baseUrl}
      on:input={() => autoSave({ base_url: baseUrl })}
    />
  </div>

  <div class="field">
    <div class="models-head">
      <label>API Key{#if keyPool.length > 1}<span class="kp-meta">（{keyPool.length} 把 Key · 粘性保缓存）</span>{/if}</label>
      <div class="models-actions">
        <button class="chip add primary" on:click={openAddKey} title="添加一把新的 API Key 到当前配置池">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
          添加 Key
        </button>
      </div>
    </div>

    {#if addKeyOpen}
      <div class="sub-row kp-add-box">
        <input
          type="password"
          class="api-key"
          style="flex: 1;"
          bind:this={addKeyInput}
          bind:value={addKeyText}
          autocomplete="new-password"
          spellcheck="false"
          placeholder="粘贴或输入新的 API Key…"
          on:keydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              submitAddKey();
            }
            if (e.key === 'Escape') {
              e.preventDefault();
              closeAddKey();
            }
          }}
        />
        <button class="btn primary" on:click={() => submitAddKey()}>保存</button>
        <button class="btn ghost" on:click={closeAddKey}>取消</button>
      </div>
      {#if addKeyErr}<div class="add-err">{addKeyErr}</div>{/if}
    {/if}

    {#if keyPool.length === 0 && !addKeyOpen}
      <div class="sub-row kp-empty-row">
        <input
          bind:value={apiKey}
          type="password"
          class="api-key"
          style="flex: 1;"
          autocomplete="new-password"
          spellcheck="false"
          placeholder="粘贴 API Key，填好后点右侧保存"
          on:keydown={(e) => {
            if (e.key === 'Enter' && apiKey.trim()) {
              e.preventDefault();
              submitAddKey(apiKey);
            }
          }}
        />
        <button class="btn primary" disabled={!apiKey.trim()} on:click={() => submitAddKey(apiKey)}>保存</button>
      </div>
    {:else if keyPool.length > 0}
      <div class="list-box key-pool-list">
        {#each keyPool as k (k.index)}
          <div
            class="kp-row"
            class:dragging={dragKeyIdx === k.index}
            draggable={keyPool.length > 1}
            on:dragstart={(e) => {
              dragKeyIdx = k.index;
              if (e.dataTransfer) {
                e.dataTransfer.effectAllowed = 'move';
                e.dataTransfer.setData('text/plain', String(k.index));
              }
            }}
            on:dragover|preventDefault={(e) => {
              if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
            }}
            on:drop|preventDefault={() => {
              const from = dragKeyIdx;
              dragKeyIdx = null;
              if (from !== null && from !== k.index) movePoolKey(from, k.index);
            }}
            on:dragend={() => { dragKeyIdx = null; }}
          >
            <span class="kp-idx">#{k.index + 1}</span>
            <span class="kp-hint">{k.hint}</span>
            {#if k.state === 'cooling'}
              <span class="kp-badge cooling">冷却中 {k.cooldown_remaining_secs}s</span>
            {:else if k.index > 0}
              <span class="kp-badge">备选</span>
            {/if}
            {#if keyPool.length > 1}
              <div class="kp-moves">
                <button
                  type="button"
                  class="kp-move"
                  title="上移"
                  aria-label="上移"
                  disabled={k.index === 0}
                  on:click={() => movePoolKey(k.index, k.index - 1)}
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 15l-6-6-6 6"/></svg>
                </button>
                <button
                  type="button"
                  class="kp-move"
                  title="下移"
                  aria-label="下移"
                  disabled={k.index === keyPool.length - 1}
                  on:click={() => movePoolKey(k.index, k.index + 1)}
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>
                </button>
              </div>
            {/if}
            <button
              type="button"
              class="kp-del"
              title="移除这把 Key"
              aria-label="移除 Key"
              on:click={() => removePoolKey(k.index)}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </div>

  <div class="field">
    <div class="models-head">
      <label>模型</label>
      <div class="models-actions">
        <!-- 与「+ 新建配置」同款 chip 样式（2026-11-11：去掉主按钮配色，消掉割裂感） -->
        <button class="chip add primary" on:click={fetchModels} title="从端点拉取模型清单">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
          获取模型
        </button>
        <button class="chip add primary" on:click={openAdd} title="添加模型">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
          添加模型
        </button>
      </div>
    </div>

    {#if addOpen}
      <div class="add-box">
        <input
          class="m-id-input"
          bind:this={addInput}
          bind:value={addText}
          spellcheck="false"
          on:keydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addModel();
            }
            if (e.key === 'Escape') {
              e.preventDefault();
              closeAdd();
            }
          }}
        />
        <button class="btn primary" on:click={addModel}>添加</button>
        <button class="btn ghost" on:click={closeAdd}>取消</button>
      </div>
      {#if addErr}<div class="add-err">{addErr}</div>{/if}
    {/if}

    {#if savedModels.length}
    <div class="list-box model-list">
    {#each savedModels as m}
      <div class="model-card" class:cur={m === model}>
        <div class="model-row">
          <span class="cur-dot" class:on={m === model} title={m === model ? '当前模型' : ''}></span>
          <span class="model-name" title={m}>{m}</span>
          <div class="row-actions">
            <button
              class="act"
              class:busy={rowTest[m] && rowTest[m].state === 'testing'}
              disabled={rowTest[m] && rowTest[m].state === 'testing'}
              title="测试连通性"
              on:click={() => testModelConn(m)}
            >
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              ><g transform="rotate(45 12 12)"><path d="M12 22v-5" /><path d="M9 8V2" /><path d="M15 8V2" /><path
                    d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"
                  /></g></svg>
            </button>
            <button
              class="act"
              class:on={openModel === m}
              title="编辑参数"
              on:click={() => (openModel = openModel === m ? '' : m)}
            >
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              ><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z" /><path d="m15 5 4 4" /></svg>
            </button>
            <button class="act del" title="删除模型" on:click={() => removeModel(m)}>
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              ><path d="M3 6h18" /><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" /><path
                  d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"
                /></svg>
            </button>
          </div>
        </div>
        {#if rowTest[m]}
          <div
            class="row-test"
            class:ok={rowTest[m].state === 'ok'}
            class:fail={rowTest[m].state === 'fail'}
          >{rowTest[m].text}</div>
        {/if}
        {#if openModel === m}
          <div class="model-params">
            <div class="list-box param-box">
            <div class="mp-row">
              <div class="mp-label">模型 id</div>
              <input
                class="num-input m-id-input"
                value={m}
                spellcheck="false"
                on:change={(e) => renameModel(m, e.currentTarget.value)}
                on:keydown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    e.currentTarget.blur();
                  }
                }}
              />
            </div>
            {#each NUM_FIELDS as [key, label]}
              <div class="mp-row" class:req-err={key === 'context_length' && !!rowCtxErr[m]}>
                <div class="mp-label">{label}</div>
                <div class="mp-val">
                  <input
                    class="num-input"
                    type="number"
                    min={key === 'context_length' ? '1' : '0'}
                    placeholder={key === 'context_length' ? '未设置（作主对话模型时建议填写）' : ''}
                    value={hasOverride(m, key) ? eff(m, key) : ''}
                    on:change={(e) => setNum(m, key, e.currentTarget.value)}
                  />
                  {#if key === 'context_length' && rowCtxErr[m]}
                    <div class="mp-err">{rowCtxErr[m]}</div>
                  {/if}
                </div>
              </div>
            {/each}
            <div class="mp-row caps">
              <div class="mp-label">模型能力</div>
              <div class="caps-row">
                {#each CAPS as [key, label]}
                  <label class="cap-check">
                    <input
                      type="checkbox"
                      checked={!!effCaps(m)[key]}
                      on:change={(e) => setCap(m, key, e.currentTarget.checked)}
                    />
                    {label}
                  </label>
                {/each}
              </div>
            </div>
            </div>
          </div>
        {/if}
      </div>
    {/each}
    </div>
    {/if}
  </div>
{/if}

<style>
  /* 配置一行放下拉 + 删除 + 新建（2026-11-11 改版：chips 行换成下拉菜单） */
  .config-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .config-row :global(.csel-wrap) {
    flex: 1;
    min-width: 0;
  }
  .cfg-del {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    padding: 0 !important;
    border-radius: 8px;
    color: var(--tint-red-fg) !important;
    cursor: pointer;
  }
  .cfg-del svg {
    width: 15px;
    height: 15px;
    flex: none;
  }
  .cfg-del:hover:not(:disabled) {
    color: var(--tint-red-fg);
  }
  .cfg-del:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .chip:not(.primary) {
    padding: 7px 13px;
    border-radius: 14px;
    border: 1px solid var(--g3);
    background: transparent; /* 描边无底色（2026-11-11 设置统一样式） */
    color: var(--g6);
    font-size: 12px;
    cursor: pointer;
  }
  .chip.primary {
    padding: 7px 13px;
    border-radius: 14px;
    border-width: 1px;
    border-style: solid;
    font-size: 12px;
    cursor: pointer;
    transition: border-color 0.16s ease, box-shadow 0.18s ease, color 0.15s ease, transform 0.1s ease;
  }
  /* 设置面板统一黑白：彩色只留给「已存 Key」的绿点（.dot.haskey） */
  .chip.add {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .chip.add:not(.primary) {
    color: var(--g6);
    border-color: var(--g3);
  }
  .chip.add svg {
    width: 12px;
    height: 12px;
    flex: none;
  }
  .chip.add:not(.primary):hover {
    color: var(--g7);
    border-color: var(--g5);
  }

  /* 模型区只有一行按钮：左获取模型，右 + 添加模型——两个都是 chip.add 样式，
     与上方「+ 新建配置」同款（标题在上面一行） */
  /* 模型标题和两个动作同一行：获取模型/添加模型右侧排，列表紧接在下面 */
  .models-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  .models-head label {
    margin: 0;
  }
  .models-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  .add-box {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 2px;
  }
  .add-box .m-id-input {
    flex: 1;
    min-width: 0;
  }
  .add-err {
    font-size: 11.5px;
    color: var(--tint-red-fg);
  }

  .model-list {
    margin-top: 8px;
  }
  .model-card {
    display: flex;
    flex-direction: column;
    background: transparent;
  }
  .model-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 46px;
    padding: 0 8px 0 12px;
  }
  .cur-dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: transparent;
  }
  .cur-dot.on {
    background: var(--model-cur);
    /* 当前模型：呼吸点（2026-12-09 用户指定） */
    animation: cur-breathe 2.4s ease-in-out infinite;
  }
  @keyframes cur-breathe {
    0%,
    100% {
      opacity: 0.55;
      transform: scale(0.9);
      box-shadow: 0 0 0 0 color-mix(in srgb, var(--model-cur) 34%, transparent);
    }
    50% {
      opacity: 1;
      transform: scale(1.3);
      box-shadow: 0 0 7px 2px color-mix(in srgb, var(--model-cur) 60%, transparent);
    }
  }
  .model-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    color: var(--g7);
  }
  .model-card.cur .model-name {
    /* 当前模型名用模型高亮色（原金色，2026-12-06 改蓝） */
    color: var(--model-cur);
  }
  .row-actions {
    flex: none;
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .act {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .act svg {
    width: 15px;
    height: 15px;
  }
  .act:hover {
    background: transparent;
    color: var(--g7);
  }
  .act.on {
    /* 开关态钮：统一选中口径（橙字无底色；底色模式铺 --sel-bg） */
    background: var(--sel-bg);
    color: var(--sel-fg);
  }
  .act:disabled {
    opacity: 0.45;
    cursor: default;
    background: transparent;
  }
  .act.del {
    color: var(--tint-red-fg);
  }
  .act.del:hover {
    background: transparent;
    color: var(--tint-red-fg);
  }
  .row-test {
    padding: 0 12px 9px 26px;
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--g5);
    word-break: break-word;
  }
  .row-test.ok {
    color: var(--tint-green-fg);
  }
  .row-test.fail {
    color: var(--tint-red-fg);
  }

  .m-id-input {
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--g3);
    border-radius: 8px;
    background: transparent;
    color: var(--g6);
    font-size: 12.5px;
    font-family: Consolas, 'Cascadia Code', monospace;
  }
  .mp-row .m-id-input {
    height: auto;
    padding: 3px 9px;
    line-height: 1.4;
  }
  .m-id-input:focus {
    outline: none;
    border-color: var(--g5);
    color: var(--g7);
  }

  .model-params {
    padding: 0 16px 16px 22px;
  }
  .param-box {
    margin-top: 8px;
  }
  .mp-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
  }
  .mp-row.caps {
    display: flex;
    align-items: center;
    padding: 9px 12px;
  }
  .mp-label {
    flex: none;
    width: 150px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--g7);
  }
  .mp-row .num-input {
    flex: 1;
    min-width: 0;
  }
  .mp-val {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .mp-val .num-input {
    width: 100%;
    box-sizing: border-box;
  }
  .mp-row.req-err .num-input {
    border-color: var(--tint-red-fg);
  }
  .mp-err {
    font-size: 11.5px;
    color: var(--tint-red-fg);
    line-height: 1.4;
  }
  .caps-row {
    display: flex;
    gap: 12px 22px;
    flex-wrap: wrap;
    flex: 1;
    min-width: 0;
    padding: 0;
  }
  .cap-check {
    display: inline-flex;
    gap: 5px;
    align-items: center;
    font-size: 12px;
    color: var(--g6);
    cursor: pointer;
  }
  /* 能力勾选框：去掉系统填充底色，只留描边和勾（2026-12-06 用户） */
  .cap-check input[type='checkbox'] {
    appearance: none;
    -webkit-appearance: none;
    width: 14px;
    height: 14px;
    margin: 0;
    flex: none;
    border: 1px solid var(--g4);
    border-radius: 3px;
    background: transparent;
    cursor: pointer;
  }
  .cap-check input[type='checkbox']:checked {
    border-color: var(--g5);
    background-color: transparent;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Cpath d='M3.5 8.5l3 3 6-6' fill='none' stroke='%238a8a8a' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E");
    background-repeat: no-repeat;
    background-position: center;
    background-size: 10px 10px;
  }
  .cap-check input[type='checkbox']:focus-visible {
    outline: 1px solid var(--g5);
    outline-offset: 1px;
  }
  .sub-row :global(.del-key) {
    flex: none;
    padding: 5px 12px;
    font-size: 12px;
    border-radius: 8px;
    line-height: 1.3;
  }
  .sub-row .api-key {
    padding: 6px 10px;
    font-size: 13px;
    line-height: 1.3;
  }
  .kp-meta {
    font-size: 11.5px;
    color: var(--g5);
    font-weight: 400;
    margin-left: 6px;
  }
  .kp-add-box {
    margin-top: 8px;
    gap: 8px;
    align-items: center;
  }
  .kp-empty-row {
    gap: 8px;
    margin-top: 6px;
    align-items: center;
  }
  .key-pool-list {
    margin-top: 8px;
    background: transparent;
  }
  .kp-row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    font-size: 12px;
    color: var(--g7);
  }
  .kp-row[draggable='true'] {
    cursor: grab;
  }
  .kp-row.dragging {
    opacity: 0.5;
  }
  .kp-row + .kp-row::before {
    content: '';
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
  }
  .kp-idx {
    color: var(--g5);
    font-variant-numeric: tabular-nums;
    min-width: 24px;
  }
  .kp-hint {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    color: var(--g8);
    flex: 1;
  }
  .kp-badge {
    font-size: 11px;
    padding: 2px 9px;
    border-radius: 999px;
    border: 1px solid var(--g3);
    background: transparent;
    color: var(--g6);
    cursor: default;
    line-height: 1.4;
  }
  .kp-badge.cooling {
    border-color: color-mix(in srgb, var(--tint-red-fg) 45%, transparent);
    color: var(--tint-red-fg);
  }
  .kp-moves {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }
  .kp-move {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .kp-move:hover:not(:disabled) {
    color: var(--g8);
  }
  .kp-move:disabled {
    opacity: 0.25;
    cursor: default;
  }
  .kp-move svg {
    width: 12px;
    height: 12px;
  }
  .kp-probe {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .kp-probe.ok {
    color: var(--tint-blue-fg);
  }
  .kp-probe.err {
    color: var(--tint-red-fg);
  }
  .kp-del {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--tint-red-fg);
    opacity: 0.85;
    cursor: pointer;
  }
  .kp-del:hover {
    color: var(--tint-red-fg);
    opacity: 1;
  }
  .kp-del svg {
    width: 12px;
    height: 12px;
  }
</style>
