<script>
  import { createEventDispatcher } from 'svelte';

  const dispatch = createEventDispatcher();
  export let tab = '';
  export let skills = [];
  export let roots = [];
  export let loading = false;
  // 删除确认弹窗：用宿主 App 的通用确认框（confirmAsk）——技能/MCP/定时任务等删除类
  // 一律先弹确认。默认放行以兼容独立挂载（测试用）。
  export let confirm = async () => true;
  // 列表数据(skills)与加载(loadSkills)在 App 侧:能力菜单共用;保存/删除/启停后回酒刷新

  // 技能分组（2026-12-05 用户口径）：内置技能按用途分组，用户技能归一组；
  // 只认安装目录（内置）与数据目录（用户）两个长期根，不再有工作区项目级。
  const SKILL_GROUPS = [
    { label: '文档', names: ['docx', 'pptx', 'xlsx', 'pdf'] },
    { label: '浏览器', names: ['browser-use'] },
    { label: '应用能力', names: ['builtin-capabilities'] },
    { label: 'Git / GitHub', names: ['git-commit', 'github'] },
  ];
  const GROUPED_SKILLS = new Set(SKILL_GROUPS.flatMap((g) => g.names));
  const lowerName = (s) => String(s.name || '').toLowerCase();
  $: visibleSkills = skills.filter((s) => s.source !== 'plugin');
  $: skillGroups = [
    ...SKILL_GROUPS.map((g) => ({
      label: g.label,
      items: visibleSkills.filter((s) => g.names.includes(lowerName(s))),
    })),
    {
      label: '用户技能',
      items: visibleSkills.filter((s) => !GROUPED_SKILLS.has(lowerName(s))),
    },
  ];

  let skillMsg = '';
  // 操作/删除类提示只在本页停留期间有效，下次进入本页（切页签/重开设置）就清
  $: if (tab === 'skills') skillMsg = '';
  let skillEditor = null; // { isNew, name, description, content, source }
  // GitHub 链接一键导入态（与新建/编辑表单互斥；支持多技能仓扫描预览与勾选安装）
  let githubImportOpen = false;
  let githubUrl = '';
  let githubName = '';
  let githubScanning = false;
  let githubImporting = false;
  let githubScan = null; // { cache_id, source, url, skills: [{ name, description, rel_dir, files, exists }] }
  let githubSelected = {}; // { [name]: boolean }
  $: githubPickedNames = githubScan
    ? githubScan.skills.filter((s) => githubSelected[s.name]).map((s) => s.name)
    : [];
  $: githubAllSelected = !!(githubScan && githubScan.skills.length && githubPickedNames.length === githubScan.skills.length);
  // 链接改了就清掉旧扫描结果，避免误用旧 cache_id
  $: if (githubScan && githubUrl.trim() !== githubScan.url) {
    githubScan = null;
    githubSelected = {};
  }
  // 新建输入框不再预填模板（正文自己写；name/description 由保存时回填校验）
  // 新建默认走全局（保存位置由后端定：无同名已存在技能 → ~/.pawch-agent/skills/）
  function newSkill() {
    githubImportOpen = false;
    skillEditor = { isNew: true, name: '', description: '', content: '', source: 'global', originalName: '' };
  }
  function openGithubImport() {
    skillEditor = null;
    skillMsg = '';
    githubImportOpen = true;
  }
  function cancelGithubImport() {
    githubImportOpen = false;
    githubUrl = '';
    githubName = '';
    githubScan = null;
    githubSelected = {};
    skillMsg = '';
  }
  function toggleGithubAll() {
    if (!githubScan) return;
    const next = !githubAllSelected;
    const map = {};
    for (const s of githubScan.skills) map[s.name] = next;
    githubSelected = map;
  }
  async function scanGithubRepo() {
    const url = githubUrl.trim();
    if (!url || githubScanning || githubImporting) return;
    githubScanning = true;
    skillMsg = '';
    githubScan = null;
    githubSelected = {};
    try {
      const r = await fetch('/api/skills', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'inspect_github', url }),
      }).then((res) => res.json());
      if (r.error) {
        skillMsg = `扫描失败: ${r.error}`;
        return;
      }
      const list = Array.isArray(r.skills) ? r.skills : [];
      githubScan = {
        cache_id: r.cache_id || '',
        source: r.source || '',
        url,
        skills: list,
      };
      const map = {};
      for (const s of list) map[s.name] = true;
      githubSelected = map;
    } catch (e) {
      skillMsg = `扫描失败: ${e.message || e}`;
    } finally {
      githubScanning = false;
    }
  }
  async function runGithubImport() {
    const url = githubUrl.trim();
    if (!url || githubImporting || githubScanning) return;
    if (githubScan && !githubPickedNames.length) return;
    githubImporting = true;
    skillMsg = '';
    try {
      const payload = { action: 'import_github', url };
      if (githubScan) {
        payload.cache_id = githubScan.cache_id;
        payload.selected = githubPickedNames;
      }
      if ((!githubScan || githubPickedNames.length === 1) && githubName.trim()) {
        payload.name = githubName.trim();
      }
      const r = await fetch('/api/skills', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      }).then((res) => res.json());
      if (r.error) {
        skillMsg = `导入失败: ${r.error}`;
        return;
      }
      const installed = Array.isArray(r.installed) ? r.installed : [];
      if (installed.length === 1) {
        const one = installed[0];
        skillMsg = one.files > 1 ? `已导入 ${one.name}（共 ${one.files} 个文件）` : `已导入 ${one.name}`;
      } else {
        skillMsg = `已导入 ${r.count || installed.length} 个 skill`;
      }
      githubImportOpen = false;
      githubUrl = '';
      githubName = '';
      githubScan = null;
      githubSelected = {};
      dispatch('reload');
    } catch (e) {
      skillMsg = `导入失败: ${e.message || e}`;
    } finally {
      githubImporting = false;
    }
  }
  function editSkill(s) {
    githubImportOpen = false;
    skillEditor = {
      isNew: false,
      name: s.name,
      originalName: s.name,
      description: s.description || '',
      content: s.content || '',
      source: s.source || 'global',
    };
  }
  async function saveSkill() {
    if (!skillEditor) return;
    const name = skillEditor.name.trim();
    if (!name) {
      skillMsg = '技能名不能为空';
      return;
    }
    try {
      const payload = {
        action: 'save',
        name,
        description: skillEditor.description,
        content: skillEditor.content,
      };
      // 用户技能改名：把原名称一起带上；内置技能名称在表单里是只读的
      if (skillEditor.originalName && skillEditor.originalName !== name) {
        payload.original_name = skillEditor.originalName;
      }
      const r = await fetch('/api/skills', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      }).then((r) => r.json());
      if (r.error) {
        skillMsg = `保存失败: ${r.error}`;
        return;
      }
      skillMsg = `已保存到 ${r.dir}`;
      skillEditor = null;
      dispatch('reload');
    } catch (e) {
      skillMsg = `保存失败: ${e.message || e}`;
    }
  }
  async function deleteSkill(name) {
    if (!(await confirm(`删除技能「${name}」？不可恢复。`))) return;
    try {
      const r = await fetch('/api/skills', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'delete', name }),
      }).then((r) => r.json());
      skillMsg = r.error ? `删除失败: ${r.error}` : `已删除 ${name}`;
      dispatch('reload');
    } catch (e) {
      skillMsg = `删除失败: ${e.message || e}`;
    }
  }
  // 2026-10-02：行内启停（与插件页同款 switch）。停用的技能不进系统提示索引与 composer 菜单
  async function toggleSkill(s) {
    try {
      const r = await fetch('/api/skills', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'toggle', name: s.name, enabled: !(s.enabled !== false) }),
      }).then((r) => r.json());
      skillMsg = r.error ? `操作失败: ${r.error}` : '';
      dispatch('reload');
    } catch (e) {
      skillMsg = `操作失败: ${e.message || e}`;
    }
  }
</script>

      {#if tab === 'skills'}
        <div class="sub-row">
          <button class="btn primary btn-plus" on:click={newSkill}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
            新建 skill
          </button>
          <button class="btn btn-plus" on:click={openGithubImport} title="粘贴 GitHub 仓库/目录/SKILL.md 链接一键导入">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12"/><path d="m7 10 5 5 5-5"/><path d="M5 20h14"/></svg>
            从 GitHub 导入
          </button>
          <button class="icon-act" title="刷新" aria-label="刷新" on:click={() => dispatch('reload')}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
          </button>
          {#if skillMsg}<span class="hint">{skillMsg}</span>{/if}
        </div>
        <!-- 编辑器开着时不出现下方技能列表（编辑态只留编辑器） -->
        {#if skillEditor}
          <div class="skill-form">
            <div class="g-sec">
              <div class="g-sec-title">基本信息</div>
              <div class="g-box">
                <div class="f-row">
                  <span class="f-label">skill 名</span>
                  <div class="f-ctrl">
                    <input class="inp" bind:value={skillEditor.name} />
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">描述</span>
                  <div class="f-ctrl wide"><input class="inp" bind:value={skillEditor.description} /></div>
                </div>
              </div>
            </div>

            <div class="g-sec">
              <div class="g-sec-title">内容</div>
              <div class="g-box">
                <div class="g-editor">
                  <textarea class="ta" spellcheck="false" bind:value={skillEditor.content}></textarea>
                </div>
              </div>
            </div>

            <div class="form-actions">
              <button class="btn" on:click={() => (skillEditor = null)}>取消</button>
              <button class="btn primary" on:click={saveSkill}>保存</button>
            </div>
          </div>
        {:else if githubImportOpen}
          <div class="skill-form">
            <div class="g-sec">
              <div class="g-sec-title">
                <span>从 GitHub 导入 skill</span>
                <span class="gh-hint">支持仓库 / tree 目录 / SKILL.md 链接</span>
              </div>
              <div class="g-box">
                <div class="f-row">
                  <span class="f-label">GitHub 链接</span>
                  <div class="f-ctrl wide">
                    <input
                      class="inp inp-left"
                      type="url"
                      placeholder="https://github.com/owner/repo"
                      bind:value={githubUrl}
                      on:keydown={(e) => e.key === 'Enter' && scanGithubRepo()}
                    />
                    <button
                      class="btn gh-scan-btn"
                      type="button"
                      on:click={scanGithubRepo}
                      disabled={githubScanning || githubImporting || !githubUrl.trim()}
                    >
                      {githubScanning ? '扫描中…' : '扫描'}
                    </button>
                  </div>
                </div>
                {#if !githubScan || githubPickedNames.length <= 1}
                  <div class="f-row">
                    <span class="f-label">skill 名</span>
                    <div class="f-ctrl">
                      <input
                        class="inp"
                        placeholder="留空自动识别"
                        bind:value={githubName}
                        on:keydown={(e) => e.key === 'Enter' && runGithubImport()}
                      />
                    </div>
                  </div>
                {/if}
              </div>
            </div>

            {#if githubScan && githubScan.skills.length}
              <div class="g-sec">
                <div class="g-sec-title">
                  <span>
                    发现 {githubScan.skills.length} 个 skill
                    {#if githubScan.source && githubScan.source !== 'direct'}
                      <span class="gh-src">· {githubScan.source}</span>
                    {/if}
                  </span>
                  {#if githubScan.skills.length > 1}
                    <button class="gh-sel-all" type="button" on:click={toggleGithubAll}>
                      {githubAllSelected ? '全不选' : '全选'}
                    </button>
                  {/if}
                </div>
                <div class="g-box gh-list">
                  {#each githubScan.skills as sk (sk.name)}
                    <label class="gh-row">
                      <input
                        class="gh-chk"
                        type="checkbox"
                        checked={!!githubSelected[sk.name]}
                        on:change={(e) => {
                          githubSelected = { ...githubSelected, [sk.name]: e.currentTarget.checked };
                        }}
                      />
                      <div class="gh-meta">
                        <div class="gh-head">
                          <span class="gh-name">{sk.name}</span>
                          <span class="gh-tag">{sk.files} 个文件</span>
                          {#if sk.exists}
                            <span class="gh-tag warn">覆盖已有</span>
                          {:else}
                            <span class="gh-tag add">新增</span>
                          {/if}
                        </div>
                        <div class="gh-desc">
                          {sk.description || sk.rel_dir || '（无描述）'}
                        </div>
                      </div>
                    </label>
                  {/each}
                </div>
              </div>
            {/if}

            <div class="form-actions">
              <button class="btn" on:click={cancelGithubImport} disabled={githubImporting || githubScanning}>取消</button>
              <button
                class="btn primary"
                on:click={runGithubImport}
                disabled={githubImporting || githubScanning || !githubUrl.trim() || (githubScan && !githubPickedNames.length)}
              >
                {#if githubImporting}
                  导入中…
                {:else if githubScan}
                  导入 {githubPickedNames.length} 个
                {:else}
                  导入
                {/if}
              </button>
            </div>
          </div>
        {:else if loading}
          <div class="trace-empty">加载中…</div>
        {:else}
          <!-- 形式对齐插件页 plug-row：图标 + 名字 + 一句话描述 + 行内开关。
               2026-12-05：按「文档 / 第三方插件」分组，每组一个大框、行间分隔线。
               插件自带的技能不在这页列出（s.source !== 'plugin'）。 -->
          {#each skillGroups as g (g.label)}
            {#if g.items.length}
              <div class="group-label">{g.label}</div>
              <div class="list-box">
                {#each g.items as s (s.name)}
                  <div class="list-item">
                    <div class="plug-row" class:off={s.enabled === false}>
                      <div class="plug-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2 4.5 13.5H11L9.5 22 19 10h-6.5z"/></svg></div>
                      <div class="plug-meta">
                        <div class="plug-title">{s.name}</div>
                        <div class="plug-desc">{s.description || '（无描述）'}</div>
                      </div>
                      <!-- 内置技能不再挂「内置」徽标；删除只给用户技能，改成垃圾桶图标 -->
                      <span class="flex-sp"></span>
                      {#if s.source !== 'builtin'}
                        <button class="icon-act danger" title="删除技能" aria-label="删除" on:click={() => deleteSkill(s.name)}>
                          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
                        </button>
                      {/if}
                      <button class="icon-act" title="编辑" aria-label="编辑" on:click={() => editSkill(s)}>
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/></svg>
                      </button>
                      <button class="switch" class:on={s.enabled !== false} role="switch" aria-checked={s.enabled !== false} aria-label="{s.name} 启用/停用" on:click={() => toggleSkill(s)}><span class="knob"></span></button>
                    </div>
                  </div>
                {/each}
              </div>
            {/if}
          {/each}
        {/if}
        {#if roots.length}
          <div class="param-hint">
            目录：{#each roots as r, i}{#if i}&nbsp;｜&nbsp;{/if}{r.source === 'builtin' ? '内置' : '用户'} {r.path}{/each}
          </div>
        {/if}
      {/if}


<style>
  /* 首个分组贴近「新建技能」，和 mcp / 定时任务页的首块对齐 */
  .sub-row + .group-label {
    margin-top: -10px;
  }
  .sub-row + .group-label + .list-box {
    margin-top: -14px;
  }
  /* —— 新建 / 编辑技能表单：与定时任务/MCP 同一套口径 —— */
  .skill-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .g-sec { display: flex; flex-direction: column; gap: 8px; }
  .g-sec-title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .g-box {
    /* 2026-12-08 用户：浅色下白框 → 统一控件口径 1px --settings-nav-line */
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    padding: 0 12px;
    background: transparent;
  }
  .f-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 10px 0;
  }
  .f-row + .f-row { border-top: 1px solid var(--settings-nav-line); }
  .f-label {
    flex: none;
    width: 84px;
    font-size: 13px;
    color: var(--g7);
  }
  .gh-hint {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
  }
  .inp-left {
    text-align: left !important;
  }
  .gh-scan-btn {
    flex: none;
    padding: 5px 12px !important;
    height: 32px;
    font-size: 12.5px !important;
  }
  .gh-src {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
    margin-left: 4px;
  }
  .gh-sel-all {
    border: 0;
    background: transparent;
    padding: 0;
    color: var(--tint-blue-fg);
    font: inherit;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }
  .gh-sel-all:hover {
    text-decoration: underline;
  }
  .gh-list {
    padding: 0;
    max-height: 260px;
    overflow-y: auto;
  }
  .gh-row {
    position: relative;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 12px;
    cursor: pointer;
  }
  .gh-row + .gh-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 10px;
    right: 10px;
    height: 1px;
    background: var(--divider-fade);
  }
  .gh-chk {
    appearance: none;
    -webkit-appearance: none;
    position: relative;
    flex: none;
    width: 15px;
    height: 15px;
    margin: 2px 0 0;
    border-radius: 4px;
    border: 1px solid var(--g4);
    background: transparent;
    cursor: pointer;
    transition: border-color 0.2s ease, box-shadow 0.2s ease;
  }
  .gh-chk:hover {
    border-color: var(--g5);
  }
  .gh-chk:checked {
    background: transparent;
    border-color: var(--tint-blue-fg);
  }
  .gh-chk:checked::after {
    content: "";
    position: absolute;
    left: 4px;
    top: 1px;
    width: 4px;
    height: 8px;
    border: solid var(--tint-blue-fg);
    border-width: 0 1.8px 1.8px 0;
    transform: rotate(45deg);
  }
  .gh-meta {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }
  .gh-head {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .gh-name {
    font-size: 13px;
    font-weight: 550;
    color: var(--g7);
  }
  .gh-tag {
    font-size: 11px;
    line-height: 1.4;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--g3);
    background-color: transparent;
    color: var(--g6);
  }
  .gh-tag.add {
    border-color: color-mix(in srgb, var(--tint-blue-fg) 42%, transparent) !important;
    color: var(--tint-blue-fg);
  }
  .gh-tag.warn {
    border-color: color-mix(in srgb, var(--tint-yellow-fg) 45%, transparent) !important;
    color: var(--tint-yellow-fg);
  }
  .gh-desc {
    font-size: 12px;
    color: var(--g5);
    line-height: 1.45;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .f-ctrl {
    flex: none;
    width: 200px;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }
  .f-ctrl.wide { width: 420px; }
  .inp {
    width: 100%;
    height: 32px;
    box-sizing: border-box;
    padding: 0 10px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 7px;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 12.5px;
    text-align: center;
    outline: none;
  }
  .inp:focus { border-color: var(--g5); }
  .inp:read-only { color: var(--g6); }
  .g-editor { padding: 10px 0 12px; }
  .ta {
    display: block;
    width: 100%;
    height: 360px;
    resize: vertical;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g6);
    font: 12.5px/1.7 Consolas, "Courier New", monospace;
    outline: none;
  }
  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
    padding-top: 4px;
  }
  /* 停用的技能行：整体降透明度，一眼看出被关掉（对齐插件页停用态） */
  .plug-row.off {
    opacity: 0.55;
  }
  .menu-empty {
    color: var(--g5);
    font-size: 12px;
    padding: 8px 10px;
  }
</style>
