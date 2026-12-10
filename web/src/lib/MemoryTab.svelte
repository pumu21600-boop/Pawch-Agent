<script>
  import Select from '../Select.svelte';

  export let tab = '';

  // —— 记忆分区（约定文件编辑 + 自动记忆）——
  // 系统约定 prompts/system.md、全局约定 ~/.pawch-agent/AGENTS.md（旧名 ~/.agent 兼容一个版本）、项目约定 工作区根 AGENTS.md、
  // 自动记忆 <app_root>/.pawch-agent/profile.md（agent 也会写，行级增改；用户可自由编辑）。
  // 文本框始终显示文件当前内容：进入分区/切 chips/保存后都回读一次盘。
  let memData = null;
  let memTab = 'system';
  let memText = '';
  let memSaving = false;
  let memMsg = '';
  // 操作类提示只在本页停留期间有效，下次进入本页（切页签/重开设置）就清
  $: if (tab === 'memory') memMsg = '';
  // 有未保存的编辑：后台回读不得覆盖输入框（否则刚写的约定会被静默清空/回退成旧内容）
  let memDirty = false;
  const MEM_SCOPES = {
    system: { text: 'system_prompt', path: 'system_path', label: '系统约定' },
    global: { text: 'agents_global', path: 'global_agents_path', label: '全局约定' },
    project: { text: 'agents_project', path: 'project_agents_path', label: '项目约定' },
    profile: { text: 'agents_profile', path: 'profile_path', label: '自动记忆' },
  };
  const MEM_OPTIONS = Object.entries(MEM_SCOPES).map(([value, v]) => ({ value, label: v.label }));
  function memTextOf(r, tab) {
    const k = (MEM_SCOPES[tab] || MEM_SCOPES.project).text;
    return (r && r[k]) || '';
  }
  // 当前约定文件路径。必须是响应式变量：模板里直接调用函数不会随 memTab 重算（Svelte 看不到函数体依赖）
  $: memPath = (memData && MEM_SCOPES[memTab] ? memData[MEM_SCOPES[memTab].path] : '') || '';
  async function loadMemory() {
    try {
      // 带时间戳绕开浏览器缓存：显示的一定是盘上当下的内容
      const r = await fetch(`/api/memory?t=${Date.now()}`).then((r) => r.json());
      memData = r;
      if (!memDirty) memText = memTextOf(r, memTab);
    } catch (e) {
      // 2026-10-08 修：原来只在首次加载（memData 空）时报错——首屏成功之后所有
      // 回读失败被静默吞掉，框里留着旧内容，用户以为盘上就是这内容，继续编辑保存
      // 会把外部改动覆盖掉。回读失败一律亮出来（保存前/换 tab 都会回读）。
      memMsg = `读取失败: ${e.message || e}`;
    }
  }
  function pickMemTab(t) {
    if (!memData || memTab === t) return;
    memTab = t;
    memText = memTextOf(memData, t); // 先用上一份快照，随即回读盘上真容
    memDirty = false; // 换 tab = 看那个文件的内容，放弃当前未保存编辑
    memMsg = '';
    loadMemory();
  }
  async function saveAgents() {
    memSaving = true;
    memMsg = '';
    try {
      const r = await fetch('/api/memory/agents', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ scope: memTab, content: memText }),
      }).then((r) => r.json());
      if (r.ok) {
        memDirty = false; // 先清脏标记再回读，框里保留的就是文件真实内容
        await loadMemory();
        memMsg = `已保存到 ${r.path}`;
      } else {
        memMsg = `保存失败: ${r.error}`;
      }
    } catch (e) {
      memMsg = `保存失败: ${e.message || e}`;
    } finally {
      memSaving = false;
    }
  }
  // 打开设置面板 / 切到记忆分区时都回读文件（含直接打开面板、持久化分区的情形）
  $: if (tab === 'memory') loadMemory();
</script>

      {#if tab === 'memory'}
        {#if memData}
          {#if memData.agents_conflict}
            <div class="mem-conflict">{memData.agents_conflict}</div>
          {/if}
          <div class="group-label">记忆存储</div>
          <div class="list-box">
            <div class="mem-row">
              <span class="mem-k">全局记忆</span>
              <code title={memData.user_global_dir}>{memData.user_global_dir}</code>
            </div>
            <div class="mem-row">
              <span class="mem-k">项目记忆</span>
              <code title={memData.project_dir}>{memData.project_dir}</code>
            </div>
          </div>
          <div class="group-label">约定文件</div>
          <div class="list-box">
            <div class="mem-row pick">
              <span class="mem-k">范围</span>
              <div class="mem-ctl">
                <Select value={memTab} options={MEM_OPTIONS} title="约定文件范围" on:change={(e) => pickMemTab(e.detail)} />
              </div>
            </div>
            {#if memTab === 'profile'}
              <div class="mem-row pick">
                <span class="mem-k">字符数</span>
                <span class="mem-cap-val" class:warn={memData.profile_chars > (memData.profile_max_chars || 2500) * 4 / 5}>
                  {memData.profile_chars}/{memData.profile_max_chars || 2500} 字符（理想 ≤{memData.profile_ideal_chars || 1200} · 预警线 {((memData.profile_max_chars || 2500) * 4 / 5)}）
                </span>
              </div>
            {/if}
            <div class="mem-editor">
              <textarea class="mem-code" rows="12" spellcheck="false" bind:value={memText} on:input={() => (memDirty = true)}></textarea>
            </div>
            <div class="mem-row save-row">
              <span class="save-msg">{memMsg}</span>
              <button class="btn" on:click={saveAgents} disabled={memSaving}>{memSaving ? '保存中…' : '保存'}</button>
            </div>
          </div>
          <div class="param-hint">目录：<code>{memPath}</code></div>
        {:else}
          <div class="trace-empty">{memMsg || '加载中…'}</div>
        {/if}
      {/if}

<style>
  .mem-conflict {
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--tint-orange-fg);
    background: var(--tint-orange-bg);
    border: 1px solid var(--tint-orange-fg);
    border-radius: 8px;
    padding: 9px 12px;
    margin-bottom: 14px;
    word-break: break-all;
  }
  .mem-row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 10px 12px;
    font-size: 13px;
  }
  .mem-row.pick {
    align-items: center;
    justify-content: space-between;
    padding: 6px 12px;
    min-height: 40px;
    box-sizing: border-box;
  }
  .mem-k {
    flex: none;
    color: var(--g7);
  }
  .mem-row code {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    color: var(--g5);
    word-break: break-all;
    text-align: right;
  }
  .mem-ctl {
    flex: none;
    width: 120px;
  }
  .mem-ctl :global(.csel) {
    font-size: 12px;
    padding: 5px 8px;
  }
  .mem-ctl :global(.csel-label) {
    flex: 1;
    text-align: center;
  }
  .mem-cap-val {
    flex: 1;
    min-width: 0;
    text-align: right;
    color: var(--g5);
    font-size: 11.5px;
  }
  .mem-cap-val.warn {
    color: var(--tint-orange-fg);
  }
  .mem-editor {
    padding: 10px 12px;
  }
  .mem-code {
    display: block;
    width: 100%;
    height: 200px;
    resize: vertical;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--g7);
    font-family: Consolas, 'Courier New', monospace;
    font-size: 12.5px;
    line-height: 1.7;
    outline: none;
  }
  .mem-code:focus {
    outline: none;
  }
  .save-row {
    align-items: center;
    justify-content: space-between;
    padding: 6px 12px;
    min-height: 40px;
    box-sizing: border-box;
  }
  .save-row :global(.btn) {
    padding: 5px 14px;
    font-size: 12px;
    border-radius: 8px;
    line-height: 1.3;
  }
  .save-msg {
    flex: 1;
    min-width: 0;
    color: var(--g5);
    font-size: 11.5px;
    overflow-wrap: anywhere;
  }
  .param-hint code {
    font-family: Consolas, 'Courier New', monospace;
    font-size: 11px;
    color: var(--g5);
  }
</style>
