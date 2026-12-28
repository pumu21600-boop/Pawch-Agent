<script>
  export let tab = '';
  // 插件分区的数据与动作都在 App 侧：extList/extMsg 与右侧栏 dock、"/"菜单、组件总线
  // 共用一份，动作函数（开关/转正/丢弃/删除/新建）改的也是那份根状态，这里只做界面半边
  export let extMsg = '';
  export let builtInExts = [];
  export let thirdPartyExts = [];
  export let extInfo = { builtin_dir: '', user_dir: '', app_dir: '', workspace_dir: '' };
  export let loadExt = () => {};
  export let openExt = () => {};
  export let extTip = () => '';
  export let extIcon = () => '';
  export let toggleExt = () => {};
  export let promoteExt = () => {};
  export let discardExt = () => {};
  export let removeExt = () => {};
  // 宿主能力：git 运行时 / 安卓模拟器本体 / 沙箱自检（2026-10-06 重整后不是插件，留在设置页）
  export let gitRuntime = null;
  export let gitSourceLabel = () => '';
  export let loadGitRuntime = () => {};
  export let androidRuntime = null;
  export let androidProbing = false;
  export let loadAndroidRuntime = () => {};
  export let sandboxInfo = null;
  export let sandboxProbe = null;
  export let sandboxProbeBusy = false;
  export let runSandboxProbe = () => {};
  export let sandboxProbeTip = () => '';
  // 「新建插件」= 宿主 Svelte 模态（2026-12-05 起不再走 plugin-maker 插件弹窗）
  export let openMaker = () => {};

  // emulator -version 的第一行形如「Android emulator version 37.3.10.0 (build_id …)」，
  // 行里只留版本号，完整原文放进悬停提示
  function androidVersion(v) {
    const m = /version\s+(\S+)/i.exec(v || '');
    return m ? m[1] : v || '';
  }
</script>

{#if tab === 'ext'}
  {#if extMsg}<div class="mcp-cmd">{extMsg}</div>{/if}

  <!-- 「新建插件」与技能/MCP 同款——表单默认收起，点开才占地方 -->
  <div class="sub-row">
    <button class="btn primary btn-plus" on:click={openMaker}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
      新建插件
    </button>
    <button class="icon-act" title="刷新" aria-label="刷新" on:click={() => loadExt()}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
    </button>
  </div>

  <!-- 2026-12-05 顺序：宿主能力 → 内置插件 → 第三方插件。
       宿主能力不是插件（Git / 安卓模拟器本体 / 沙箱）；内置插件只剩安卓模拟器（能力开关）；
       其余是用户自己装的第三方插件。 -->
  <div class="group-label">宿主能力</div>
  <div class="list-box">
  <div class="plug-row" title="git.exe 发现链：环境变量 PAWCH_AGENT_GIT_PATH（旧名 AGENT_GIT_PATH 兼容一个版本）→ PATH → 注册表 → 常见安装位置 → exe 同级 tools/git → 内置 zip 懒解压">
    <div class="plug-ico">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2.4"/><circle cx="6" cy="18" r="2.4"/><circle cx="18" cy="8" r="2.4"/><path d="M6 8.4v7.2M18 10.4c0 3-2.5 3.6-6 3.6"/></svg>
    </div>
    <div class="plug-meta">
      <div class="plug-title">Git 运行时</div>
      {#if gitRuntime && gitRuntime.ok}
        <div class="plug-desc">{gitSourceLabel(gitRuntime.source)}{gitRuntime.version ? ' ' + gitRuntime.version : ''} · {gitRuntime.path}</div>
      {:else if gitRuntime}
        <!-- 检测不到就一句话，用户自己决定装不装 -->
        <div class="plug-desc warn-text">git缺失 建议安装</div>
      {:else}
        <div class="plug-desc">读取中…</div>
      {/if}
    </div>
    <span class="flex-sp"></span>
    <button class="icon-act" disabled={!gitRuntime} on:click={() => loadGitRuntime(true)} title="重新检测：重新跑一遍 git.exe 发现链" aria-label="重新检测">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
    </button>
  </div>
  <div class="plug-row" title="安卓模拟器探测：android.sdk_path → PAWCH_AGENT_ANDROID_SDK / ANDROID_SDK_ROOT / ANDROID_HOME → 常见安装位；只查 emulator.exe / adb.exe / 版本 / AVD，不启动模拟器">
    <div class="plug-ico">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 18.7a9.5 9.5 0 0 1 19 0z"/><path d="M7.2 9.1 5.4 5.3"/><path d="M16.8 9.1 18.6 5.3"/><circle cx="7.8" cy="14.3" r="1.4" fill="currentColor" stroke="none"/><circle cx="16.2" cy="14.3" r="1.4" fill="currentColor" stroke="none"/></svg>
    </div>
    <div class="plug-meta">
      <div class="plug-title">安卓模拟器</div>
      {#if androidRuntime && androidRuntime.ok}
        <div class="plug-desc" title={`SDK：${androidRuntime.sdk}\n模拟器：${androidRuntime.version || '版本未知'}\n来源：${androidRuntime.source || '未知'}`}>
          {androidRuntime.sdk}{androidRuntime.version ? ` · ${androidVersion(androidRuntime.version)}` : ''}{androidRuntime.avds_error ? ' · AVD 读取失败' : androidRuntime.avds?.length ? ` · AVD ${androidRuntime.avds.length} 个` : ' · 无 AVD'}
        </div>
      {:else if androidRuntime}
        <div class="plug-desc warn-text" title={androidRuntime.error}>{androidRuntime.error || '未检测到 Android SDK'}</div>
      {:else}
        <div class="plug-desc">读取中…</div>
      {/if}
    </div>
    <span class="flex-sp"></span>
    <button class="icon-act" disabled={androidProbing} on:click={() => loadAndroidRuntime()} title="重新检测：重新解析 SDK / emulator.exe / adb.exe 和 AVD，不启动模拟器" aria-label="重新检测">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
    </button>
  </div>
  <div class="plug-row" title="沙箱执行机制归内核（Job Objects 整树击杀 + 受限 token）；这里看生效档位、跑自检">
    <div class="plug-ico">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l7 3v5c0 4.5-3 8.4-7 10-4-1.6-7-5.5-7-10V6z"/><path d="M9.2 12l2 2 3.6-3.8"/></svg>
    </div>
    <div class="plug-meta">
      <div class="plug-title">沙箱自检</div>
      {#if sandboxInfo}
        <div class="plug-desc">生效档位：{sandboxInfo.label || sandboxInfo.effective}{sandboxInfo.fallback_reason ? `（${sandboxInfo.fallback_reason}）` : ''}</div>
      {:else}
        <div class="plug-desc">读取中…</div>
      {/if}
    </div>
    <span class="flex-sp"></span>
    <button class="icon-act" disabled={sandboxProbeBusy} on:click={runSandboxProbe} title={sandboxProbeBusy ? '检测中…' : '检测：真拉起受限进程跑探针套件，验证隔离机制（Job Objects / 受限 token）'} aria-label="检测">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l7 3v5c0 4.5-3 8.4-7 10-4-1.6-7-5.5-7-10V6z"/><path d="M9.2 12l2 2 3.6-3.8"/></svg>
    </button>
    {#if sandboxProbe}
      {#if sandboxProbe.error}
        <span class="plug-chip warn" title={sandboxProbe.error}>检测失败</span>
      {:else}
        <span class="plug-chip" class:ok={sandboxProbe.ok} class:warn={!sandboxProbe.ok} title={sandboxProbeTip(sandboxProbe)}>{sandboxProbe.ok ? '通过' : '有失败'}</span>
      {/if}
    {/if}
  </div>
  </div>

  <div class="group-label">内置插件</div>

  <div class="list-box">
  {#each builtInExts as e}
    <div class="list-item">
    <div class="plug-row" title={extTip(e)}>
      <div class="plug-ico">
        {#if extIcon(e.name)}<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{@html extIcon(e.name)}</svg>{:else}<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/></svg>{/if}
      </div>
      <div class="plug-meta">
        <div class="plug-title">{e.title}</div>
        <div class="plug-desc">{e.description || e.dir}</div>
      </div>
      {#if e.draft}<span class="plug-chip warn">草稿</span>{/if}
      {#if e.origin === 'model_generated'}<span class="plug-chip">模型自产</span>{/if}
      {#if !e.ok}<span class="plug-chip warn">加载失败</span>{/if}
      <span class="flex-sp"></span>
      {#if e.draft}
        <button class="btn ghost" on:click={() => promoteExt(e)}>转正</button>
        <button class="btn ghost" on:click={() => discardExt(e)}>丢弃</button>
      {:else}
        {#if e.mount}<button class="icon-act" title="打开插件" aria-label="打开" on:click={() => openExt(e)} disabled={!e.ok || e.enabled === false}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4 10 14"/><path d="M20 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h5"/></svg></button>{/if}
        {#if e.origin === 'user'}
          <button class="icon-act danger" on:click={() => removeExt(e)} title="删除插件目录（不可恢复）" aria-label="删除">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
          </button>
        {/if}
        <button class="switch" class:on={e.feature ? e.feature_on === true : e.enabled !== false} role="switch" aria-checked={e.feature ? e.feature_on === true : e.enabled !== false} aria-label="{e.title} 启用/停用" on:click={() => toggleExt(e)}><span class="knob"></span></button>
      {/if}
    </div>
    {#if e.error}<div class="plug-sub">{e.error}</div>{/if}
    </div>
  {/each}
  </div>

  {#if thirdPartyExts.length}
    <div class="group-label">第三方插件</div>
    <div class="list-box">
    {#each thirdPartyExts as e}
      <div class="list-item">
      <div class="plug-row" title={extTip(e)}>
        <div class="plug-ico">
          {#if extIcon(e.name)}<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{@html extIcon(e.name)}</svg>{:else}<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/></svg>{/if}
        </div>
        <div class="plug-meta">
          <div class="plug-title">{e.title}</div>
          <div class="plug-desc">{e.description || e.dir}</div>
        </div>
        {#if e.draft}<span class="plug-chip warn">草稿</span>{/if}
        {#if e.origin === 'model_generated'}<span class="plug-chip">模型自产</span>{/if}
        {#if !e.ok}<span class="plug-chip warn">加载失败</span>{/if}
        <span class="flex-sp"></span>
        {#if e.draft}
          <button class="btn ghost" on:click={() => promoteExt(e)}>转正</button>
          <button class="btn ghost" on:click={() => discardExt(e)}>丢弃</button>
        {:else}
          {#if e.mount}<button class="icon-act" title="打开插件" aria-label="打开" on:click={() => openExt(e)} disabled={!e.ok || e.enabled === false}><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4 10 14"/><path d="M20 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h5"/></svg></button>{/if}
          {#if e.origin === 'user'}
            <button class="icon-act danger" on:click={() => removeExt(e)} title="删除插件目录，不可恢复" aria-label="删除">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
            </button>
          {/if}
          <button class="switch" class:on={e.feature ? e.feature_on === true : e.enabled !== false} role="switch" aria-checked={e.feature ? e.feature_on === true : e.enabled !== false} aria-label="{e.title} 启用/停用" on:click={() => toggleExt(e)}><span class="knob"></span></button>
        {/if}
      </div>
      {#if e.error}<div class="plug-sub">{e.error}</div>{/if}
      </div>
    {/each}
    </div>
  {/if}
  <div class="param-hint">
    插件目录：内置 <code>{extInfo.builtin_dir || '（读取中）'}</code> ｜ 用户 <code>{extInfo.user_dir || extInfo.app_dir || '（读取中）'}</code>
  </div>
{/if}

<style>
  /* 首个分组贴近「新建插件」，和 mcp / 定时任务页的首块对齐 */
  .sub-row + .group-label {
    margin-top: -10px;
  }
  .sub-row + .group-label + .list-box {
    margin-top: -14px;
  }
  .mcp-cmd {
    font-family: Consolas, monospace;
    font-size: 11px;
    color: var(--g5);
    margin: 6px 0;
    word-break: break-all;
  }
  /* 插件行描述里的警示色（宿主能力行缺 git 提示用，与 plug-chip.warn 同一只色） */
  .plug-desc.warn-text {
    color: var(--tint-orange-fg);
  }
</style>
