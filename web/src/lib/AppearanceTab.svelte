<script>
  import { microCss } from '../lib/dom.js';
  import Select from '../Select.svelte';

  export let tab = '';
  // 主题/壁纸/CSS 注入器/微调引擎的状态本体在 App 侧（侧栏主题按钮、壁纸背景层、
  // 微调引擎的全局右键都挂在根上），这里只做设置分区的界面半边
  export let themeMode = 'light';
  export let applyThemeMode = () => {};
  // 选中态口径（2026-11-12 用户拍板）：hl=文字高亮（默认）/ bg=背景高亮。
  // 全部选中态样式只引用 --sel-fg/--sel-bg，这里切换根元素 data-sel
  export let selStyle = 'hl';
  export let applySelStyle = () => {};
  export let wallpaper = '';
  export let wallpaperOpacity = 30;
  export let floatOpacity = 80;
  export let wallpaperEnabled = true;
  export let onToggleWallpaper = () => {};
  export let wallpaperMsg = '';
  export let onWallpaperPick = () => {};
  export let clearWallpaper = () => {};
  // features.css_tool：内置功能开关（css-ui 工具）关掉时收起注入器与微调模式两卡
  export let cssTool = true;
  export let customCss = '';
  // 规则文件路径（主动注入 CSS 与微调规则目前同一份 ui-prefs.json；不同则两行都标）
  export let cssRulesPath = '';
  export let microRulesPath = '';
  export let applyCustomCss = () => {};
  export let microTweaks = {};
  export let clearAllMicro = () => {};
  export let editMode = false;
  export let exportCssRules = () => {};
  export let onImportCssRules = () => {};
  let cssImportInput;
  let themeCtrlEl;
  let wallpaperInput;
  const THEME_OPTS = [
    { value: 'dark', label: '深色' },
    { value: 'light', label: '浅色' },
    { value: 'system', label: '跟随系统' },
  ];
  function pickTheme(m) {
    const r = themeCtrlEl ? themeCtrlEl.getBoundingClientRect() : null;
    applyThemeMode(m, r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : undefined);
  }
  function setWallpaperOpacity(v) {
    const n = Math.round(Number(v));
    wallpaperOpacity = Math.max(0, Math.min(100, Number.isFinite(n) ? n : 0));
  }
  function setFloatOpacity(v) {
    const n = Math.round(Number(v));
    floatOpacity = Math.max(0, Math.min(100, Number.isFinite(n) ? n : 80));
  }
</script>

{#if tab === 'appearance'}
  <div class="appearance">
    <section class="g-sec">
      <div class="g-sec-title">基础</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">主题颜色</span>
          <div class="g-ctrl" bind:this={themeCtrlEl}>
            <Select value={themeMode} options={THEME_OPTS} title="主题颜色" on:change={(e) => pickTheme(e.detail)} />
          </div>
        </div>
        <div class="g-item">
          <span class="g-label">全局透明度</span>
          <div class="ws-slider">
            <div class="slider" style={`--p:${floatOpacity / 100}`}>
              <div class="track"><div class="fill"></div></div>
              <div class="thumb"></div>
              <input
                type="range"
                min="0"
                max="100"
                value={floatOpacity}
                aria-label="全局透明度"
                on:input={(e) => setFloatOpacity(e.currentTarget.value)}
              />
            </div>
            <b>{floatOpacity}%</b>
          </div>
        </div>
        <div class="g-item">
          <span class="g-label">背景壁纸</span>
          <div class="wall-ctrl">
            <button
              class="switch"
              class:on={wallpaperEnabled}
              role="switch"
              aria-checked={wallpaperEnabled}
              aria-label="背景壁纸"
              title={wallpaperEnabled ? '关闭壁纸（保留当前选择）' : '打开壁纸（使用上次选择）'}
              on:click={() => onToggleWallpaper(!wallpaperEnabled)}
            ><span class="knob"></span></button>
            {#if wallpaper}
              <span class="wall-name">{wallpaperEnabled ? '已设置' : '已关闭'}</span>
              <button class="btn" disabled={!wallpaperEnabled} on:click={() => wallpaperInput && wallpaperInput.click()}>更换</button>
              <button class="btn" on:click={clearWallpaper}>清除</button>
            {:else}
              <button class="btn primary" disabled={!wallpaperEnabled} on:click={() => wallpaperInput && wallpaperInput.click()}>选择媒体</button>
            {/if}
          </div>
        </div>
        <div class="g-item">
          <span class="g-label">不透明度</span>
          <div class="ws-slider">
            <div class="slider" style={`--p:${wallpaperOpacity / 100}`}>
              <div class="track"><div class="fill"></div></div>
              <div class="thumb"></div>
              <input
                type="range"
                min="0"
                max="100"
                value={wallpaperOpacity}
                aria-label="壁纸不透明度"
                disabled={!wallpaperEnabled}
                on:input={(e) => setWallpaperOpacity(e.currentTarget.value)}
              />
            </div>
            <b>{wallpaperOpacity}%</b>
          </div>
        </div>
      </div>
      {#if wallpaperMsg}<div class="param-hint wp-msg">{wallpaperMsg}</div>{/if}
      <input
        class="file-hidden"
        type="file"
        accept="image/*,video/mp4,video/webm,video/quicktime"
        bind:this={wallpaperInput}
        on:change={onWallpaperPick}
      />
    </section>

    {#if cssTool}
      <section class="g-sec">
        <div class="g-sec-title">高级</div>
        <div class="g-box">
          <div class="g-item">
            <span class="g-label">CSS 注入</span>
            <div class="actions">
              <button class="btn" on:click={exportCssRules}>导出规则</button>
              <button class="btn" title="导入会覆盖现有规则" on:click={() => cssImportInput && cssImportInput.click()}>导入规则</button>
              <input
                class="css-rules-file"
                type="file"
                accept=".json,.css,.txt,application/json,text/css,text/plain"
                bind:this={cssImportInput}
                on:change={onImportCssRules}
              />
            </div>
          </div>
          <div class="g-editor">
            <textarea
              class="code"
              rows="8"
              spellcheck="false"
              bind:value={customCss}
              on:input={(e) => applyCustomCss(e.currentTarget.value)}
              placeholder={'直接写 CSS 规则，实时生效并记住。例如：\n.composer { border-radius: 24px; }\n.chat-head { display: none; }'}
            ></textarea>
          </div>
          {#if microCss(microTweaks)}
            <div class="g-item">
              <span class="g-label">微调生成的规则</span>
              <div class="actions">
                <button class="btn" on:click={clearAllMicro}>清空全部微调规则</button>
              </div>
            </div>
            <div class="g-editor">
              <textarea class="code readonly" rows="5" spellcheck="false" readonly value={microCss(microTweaks)}></textarea>
            </div>
          {/if}
          <div class="g-item">
            <span class="g-label">界面微调模式<span class="exp-chip">实验性</span></span>
            <button class="switch" class:on={editMode} role="switch" aria-checked={editMode} aria-label="界面微调模式" on:click={() => (editMode = !editMode)}>
              <span class="knob"></span>
            </button>
          </div>
        </div>
        <div class="param-hint">
          规则文件：<code>{cssRulesPath || '（读取中）'}</code>
          {#if microRulesPath && microRulesPath !== cssRulesPath} ｜ 微调规则：<code>{microRulesPath}</code>{/if}
        </div>
      </section>
    {/if}
  </div>
{/if}

<style>
  .appearance {
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .g-sec {
    display: flex;
    flex-direction: column;
    gap: 9px;
  }
  .g-sec-title {
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .g-box {
    border: 1.5px solid var(--g3);
    border-radius: 10px;
    padding: 0 12px;
    background: transparent;
  }
  .g-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 10px 0;
  }
  .g-item + .g-item {
    border-top: 1px solid var(--settings-nav-line);
  }
  .g-label {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--g7);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .g-ctrl {
    flex: none;
    width: 90px;
  }
  .g-ctrl :global(.csel) {
    font-size: 12px;
    padding: 6px 8px;
  }
  .g-ctrl :global(.csel-label) {
    flex: 1;
    text-align: center;
  }
  /* 主题下拉和壁纸按钮都收窄到 90，靠右和下面「导入规则」左边缘对齐（2026-12-06 用户画线） */
  .wall-ctrl {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    flex: none;
  }
  .wall-ctrl .btn {
    flex: none;
    width: 90px;
    min-width: 0;
  }
  .wall-name {
    max-width: 170px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--g5);
  }
  .ws-slider {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
  }
  .slider {
    position: relative;
    width: 180px;
    height: 16px;
    flex: none;
    --p: 0.3;
  }
  .slider .track {
    position: absolute;
    left: 0;
    right: 0;
    top: 6px;
    height: 4px;
    border-radius: 999px;
    background: rgba(15, 23, 42, 0.13);
    overflow: hidden;
  }
  :global([data-theme='dark']) .slider .track {
    background: rgba(255, 255, 255, 0.11);
  }
  .slider .fill {
    height: 100%;
    width: calc(var(--p) * 100%);
    border-radius: 999px;
    background: rgba(47, 95, 208, 0.72);
  }
  :global([data-theme='dark']) .slider .fill {
    background: rgba(143, 183, 255, 0.74);
  }
  .slider .thumb {
    position: absolute;
    top: 1px;
    left: calc(var(--p) * (100% - 14px));
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: linear-gradient(180deg, #3b72e8 0%, #2456c8 100%);
    border: 1px solid rgba(255, 255, 255, 0.7);
    box-shadow: 0 1px 4px rgba(36, 86, 200, 0.42);
    pointer-events: none;
    transition: transform 0.16s cubic-bezier(0.34, 1.4, 0.64, 1), box-shadow 0.18s ease;
  }
  :global([data-theme='dark']) .slider .thumb {
    background: linear-gradient(180deg, #ffffff 0%, #dce8ff 100%);
    border-color: rgba(143, 183, 255, 0.6);
    box-shadow: 0 1px 4px rgba(10, 28, 68, 0.6), 0 0 8px rgba(143, 183, 255, 0.45);
  }
  .slider:hover .thumb {
    transform: scale(1.12);
  }
  .slider:active .thumb {
    transform: scale(1.18);
  }
  .slider input[type='range'] {
    position: absolute;
    inset: -4px 0;
    width: 100%;
    height: 24px;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  .ws-slider b {
    min-width: 30px;
    text-align: right;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--g7);
    font-variant-numeric: tabular-nums;
  }
  .g-editor {
    padding: 10px 0 12px;
    border-top: 1px solid var(--settings-nav-line);
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .code {
    display: block;
    width: 100%;
    height: 170px;
    resize: vertical;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--g6);
    font-family: Consolas, 'Courier New', monospace;
    font-size: 12px;
    line-height: 1.75;
    outline: none;
  }
  .code.readonly {
    color: var(--g5);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .file-hidden,
  .css-rules-file {
    display: none;
  }
  /* 「实验性」跟在标签后面：蓝字加括号（2026-12-07 由描边胶囊改来；括号用伪元素，
     文本节点保持纯「实验性」才能被英文模式字典命中） */
  .exp-chip {
    flex: none;
    margin-left: -8px;
    color: var(--ref-fg);
    font-weight: 600;
  }
  .exp-chip::before {
    content: '（';
  }
  .exp-chip::after {
    content: '）';
  }
  :global(html[lang='en']) .exp-chip {
    margin-left: -2px;
  }
  :global(html[lang='en']) .exp-chip::before {
    content: '(';
  }
  :global(html[lang='en']) .exp-chip::after {
    content: ')';
  }
  .wp-msg {
    margin-top: 4px;
  }
  .param-hint code {
    font-family: Consolas, 'Courier New', monospace;
    font-size: 11px;
    color: var(--g5);
  }
</style>
