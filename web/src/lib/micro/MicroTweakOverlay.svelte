<script>
  import { glideIndicator } from '../glide.js';

  export let microPanel = null;
  export let microHexInput = () => {};
  export let microHexBlur = () => {};
  export let microPreview = () => {};
  export let useBgHost = () => {};
  export let setMicroState = () => {};
  export let applyMicro = () => {};
  export let resetMicro = () => {};
  export let cancelMicro = () => {};
</script>

{#if microPanel}
  <div
    class="micro-panel"
    style="left:{microPanel.x}px; top:{microPanel.y}px; max-height: calc(100vh - {microPanel.y}px - 10px);"
  >
    <div class="micro-head">
      <div class="micro-name">{microPanel.name}</div>
      {#if microPanel.sel}<div class="micro-sel">{microPanel.sel}</div>{/if}
    </div>
    {#if microPanel.unsupported}
      <!-- 跨源插件右击 iframe 本体：能力说明（旧桥插件不支持 / 提示去面板内容上右击） -->
      <div class="micro-body">
        <div class="micro-warn">{microPanel.msg}</div>
      </div>
      <div class="micro-foot">
        <div class="micro-actions">
          <button class="btn ghost" on:click={cancelMicro}>关闭</button>
        </div>
      </div>
    {:else}
    <div class="micro-body">
      <div class="micro-row">
        <label>文字色</label>
        <span class="micro-swatch" style="background:{microPanel.color}" aria-hidden="true"></span>
        <input class="micro-hex" type="text" value={microPanel.color}
          on:input={(e) => microHexInput('color', e)}
          on:change={(e) => microHexBlur('color', e)}
          on:keydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }}
          spellcheck="false" autocomplete="off" maxlength="7" aria-label="文字色十六进制值" />
      </div>
      <div class="micro-row">
        <label>背景色</label>
        <span class="micro-swatch" style="background:{microPanel.bg}" aria-hidden="true"></span>
        <input class="micro-hex" type="text" value={microPanel.bg}
          on:input={(e) => microHexInput('bg', e)}
          on:change={(e) => microHexBlur('bg', e)}
          on:keydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }}
          spellcheck="false" autocomplete="off" maxlength="7" aria-label="背景色十六进制值" />
        {#if microPanel.bgTransparent && !microPanel.bgDirty}<span class="micro-val">透明（不动）</span>{/if}
      </div>
      <div class="micro-row">
        <label>背景透明</label>
        <input type="range" min="0" max="100" data-m="bgOpacity" value={microPanel.bgOpacity} on:input={(e) => microPreview('bgOpacity', +e.target.value)} />
        <span class="micro-val">{microPanel.bgOpacity}%</span>
      </div>
      {#if !microPanel.bgTransparent && microPanel.bgOpacity < 40}
        <!-- 对比度陷阱：主按钮的文字色是配着橙底定的深色，底一透明深字就沉进深底里，
             看起来像"文字跟着背景一起消失"（2026-11-04 真机实测）。文字色其实没被改动 -->
        <div class="micro-warn">背景快全透明了：文字本身没被改动，但失去底色衬托可能看不清——要调就调上面的「文字色」。</div>
      {/if}
      {#if microPanel.bgHost}
        <div class="micro-warn">这个元素本身是透明的，你看到的底色其实由上级「{microPanel.bgHost.name || microPanel.bgHost.sel}」绘制。改本层背景不会有变化。</div>
        <div class="micro-actions" style="margin-top:0">
          <button class="btn primary" on:click={useBgHost}>改上级「{microPanel.bgHost.name || microPanel.bgHost.sel}」</button>
        </div>
      {/if}
      <div class="micro-row">
        <label>模糊</label>
        <!-- 2026-12-05 用户：模糊/圆角/描边都支持 0.5px 级微调 -->
        <input type="range" min="0" max="30" step="0.5" data-m="blur" value={microPanel.blur} on:input={(e) => microPreview('blur', +e.target.value)} />
        <span class="micro-val">{microPanel.blur}px</span>
      </div>
      {#if microPanel.blur > 0 && microPanel.bgOpacity >= 85 && !microPanel.bgTransparent}
        <div class="micro-warn">毛玻璃需要半透明底：模糊要透出下层，背景不透明度建议先降到 85% 以下，否则模糊不可见还会在弹窗下发灰。现在这条模糊不会被保存（半透明后可再加）。</div>
      {/if}
      <div class="micro-row">
        <label>圆角</label>
        <input type="range" min="0" max="40" step="0.5" data-m="radius" value={microPanel.radius} on:input={(e) => microPreview('radius', +e.target.value)} />
        <span class="micro-val">{microPanel.radius}px</span>
      </div>
      <div class="micro-row">
        <label>描边</label>
        <!-- 2026-12-05 用户：描边支持 0.5px 级微调（发丝线/半像素），其余行仍按 1px -->
        <input type="range" min="0" max="8" step="0.5" data-m="border" value={microPanel.border} on:input={(e) => microPreview('border', +e.target.value)} />
        <span class="micro-val">{microPanel.border}px</span>
      </div>
      <div class="micro-row">
        <label>描边色</label>
        <span class="micro-swatch" style="background:{microPanel.borderColor}" aria-hidden="true"></span>
        <input class="micro-hex" type="text" value={microPanel.borderColor}
          on:input={(e) => microHexInput('borderColor', e)}
          on:change={(e) => microHexBlur('borderColor', e)}
          on:keydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }}
          spellcheck="false" autocomplete="off" maxlength="7" aria-label="描边色十六进制值" />
      </div>
      <div class="micro-row">
        <label>字号</label>
        <input type="number" min="9" max="24" data-m="fontSize" value={microPanel.fontSize} on:input={(e) => microPreview('fontSize', +e.target.value)} />
        <span class="micro-val">{microPanel.fontSize}px</span>
      </div>
        <div class="micro-row">
          <label>状态</label>
          <div class="scope-opts glide-tabs" use:glideIndicator>
            <button class="scope-opt" class:active={microPanel.state !== 'hover'} on:click={() => setMicroState('normal')}>常态</button>
            <button class="scope-opt" class:active={microPanel.state === 'hover'} on:click={() => setMicroState('hover')}>悬停</button>
          </div>
        </div>
        <div class="micro-row">
          <label>作用范围</label>
          <div class="scope-opts glide-tabs" use:glideIndicator>
            <button
              class="scope-opt"
              class:active={microPanel.state !== 'hover' && microPanel.scope !== 'all'}
              disabled={microPanel.state === 'hover'}
              on:click={() => (microPanel = { ...microPanel, scope: 'only' })}>仅此元素</button
            >
            <button class="scope-opt" class:active={microPanel.state === 'hover' || microPanel.scope === 'all'} on:click={() => (microPanel = { ...microPanel, scope: 'all' })}>同类全部</button>
          </div>
        </div>
      <div class="micro-hint">改动实时预览；「应用」只保存你动过的属性。{microPanel.state === 'hover' ? '悬停态：预览按"一直显示"的效果看，应用后只在鼠标悬停时生效（悬停固定同类，不能只改一个）。' : '作用范围默认「同类全部」，同类元素一起变；只想改这一个就切「仅此元素」。'}生成的规则见下方 CSS 注入器里的只读预览，手写 CSS 永远优先。</div>
    </div>
    <div class="micro-foot">
      <div class="micro-actions">
        <button class="btn primary" on:click={applyMicro}>应用</button>
        <button class="btn" on:click={resetMicro}>重置此元素</button>
        <button class="btn ghost" on:click={cancelMicro}>取消</button>
      </div>
    </div>
    {/if}
  </div>
{/if}

<style>
  .micro-panel {
    position: fixed;
    /* 盖过设置弹窗、微调回执与记忆星图（z-300）等一切浮层 */
    z-index: 400;
    width: 270px;
    box-sizing: border-box; /* max-height 必须把 padding/border 一起算进去，否则底部会溢出视口 */
    background: var(--glass-float);
    border: 1px solid var(--g5);
    border-radius: 10px;
    padding: 10px;
    box-shadow: 0 8px 24px var(--overlay);
    font-size: 12px;
    /* 纵向弹性布局：头部与底部按钮固定，中间属性区滚动——
       面板比视口高时下面的「应用/重置/取消」也始终可见可点 */
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .micro-head {
    flex: none;
  }
  .micro-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding-right: 2px;
  }
  .micro-foot {
    flex: none;
    padding-top: 8px;
    margin-top: 4px;
    border-top: 1px solid var(--g3);
  }
  .micro-foot .micro-actions {
    margin-top: 0;
  }
  .micro-name {
    font-weight: 650;
    color: var(--g7);
    margin-bottom: 4px;
  }
  .micro-sel {
    font-family: Consolas, monospace;
    font-size: 10.5px;
    color: var(--g5);
    margin-bottom: 8px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .micro-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
  }
  .micro-row label {
    width: 52px;
    flex: none;
    color: var(--g5);
  }
  .micro-row input[type='color'] {
    width: 34px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--g3);
    border-radius: 5px;
    background: transparent;
    cursor: pointer;
  }
  .micro-row .micro-swatch {
    width: 34px;
    height: 24px;
    flex: none;
    border-radius: 5px;
    border: 1px solid var(--g3);
    background: var(--g2);
  }
  .micro-row .micro-hex {
    width: 82px;
    flex: none;
    background: var(--g1);
    color: var(--g7);
    border: 1px solid var(--g3);
    border-radius: 5px;
    padding: 3px 6px;
    font-family: Consolas, monospace;
    font-size: 11px;
    text-transform: none;
  }
  .micro-row .micro-hex:focus {
    outline: none;
    border-color: var(--g6);
  }
  .micro-row input[type='range'] {
    flex: 1;
    accent-color: var(--g6);
  }
  .micro-row input[type='number'] {
    width: 64px;
    background: var(--g1);
    color: var(--g7);
    border: 1px solid var(--g3);
    border-radius: 5px;
    padding: 3px 6px;
  }
  .micro-val {
    color: var(--g6);
    font-family: Consolas, monospace;
    font-size: 11px;
    min-width: 52px;
  }
  .micro-actions {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
  .micro-hint {
    margin-top: 6px;
    color: var(--g5);
    font-size: 11px;
    line-height: 1.5;
  }
  .micro-warn {
    margin: 6px 0;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--tint-yellow-bg);
    color: var(--tint-yellow-fg);
    font-size: 11px;
    line-height: 1.5;
  }
  .scope-opts {
    /* 2026-12-09：改用无大框+平移蓝标（与侧栏/设置导航同款） */
    display: inline-flex;
    flex: 1;
    gap: 4px;
  }
  .scope-opt {
    flex: 1;
    height: 24px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    transition: color 0.16s ease;
  }
  .scope-opt:hover {
    color: var(--g7);
  }
  .scope-opt:disabled {
    /* 悬停态强制同类：仅此元素不可选 */
    opacity: 0.45;
    cursor: default;
  }
  .scope-opt.active {
    background: transparent;
    color: #1d4ed8;
    font-weight: 600;
  }
  :global([data-theme='dark']) .scope-opt.active {
    color: #8cb6ff;
  }
</style>
