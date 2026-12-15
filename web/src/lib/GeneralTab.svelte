<script>
  // 通用设置（2026-12-05）：按功能区分组——小标题 + 一个整体外框，框内功能不再各自加框。
  // 三组：语言 / 行为 / 压缩。自动压缩开关与阈值从上下文卡片迁来。
  import { tick } from 'svelte';
  import Select from '../Select.svelte';

  export let tab = '';
  export let features = {};
  export let language = 'zh';
  export let compactEnabled = true;
  export let compactPercent = 85;
  export let askWaitForever = true;
  export let askTimeoutSecs = 300;
  export let browserReclaim = false;
  export let browserReclaimMinutes = 10;
  export let maxRetries = 5;
  export let subagentMaxConcurrent = 10;
  export let subagentTimeoutSecs = 0;
  export let onChange = () => {};
  export let onLanguage = () => {};
  export let onCompactEnabled = () => {};
  export let onCompactPercent = () => {};
  export let onAskWaitForever = () => {};
  export let onAskTimeout = () => {};
  export let onBrowserReclaim = () => {};
  export let onBrowserReclaimMinutes = () => {};
  export let onMaxRetries = () => {};
  export let onSubagentMaxConcurrent = () => {};
  export let onSubagentTimeout = () => {};

  const LANGS = [
    { value: 'zh', label: '简体中文' },
    { value: 'en', label: 'English' },
  ];
</script>

{#if tab === 'general'}
  <div class="general">
    <section class="g-sec">
      <div class="g-sec-title">语言</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">界面语言</span>
          <div class="g-ctrl g-ctrl-short">
            <Select value={language} options={LANGS} title="界面语言" on:change={(e) => onLanguage(e.detail)} />
          </div>
        </div>
      </div>
    </section>

    <section class="g-sec">
      <div class="g-sec-title">行为</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">允许Pawch调整自身界面和设置</span>
          <button
            class="switch"
            class:on={features.self_mod !== false}
            role="switch"
            aria-checked={features.self_mod !== false}
            aria-label="调整自身界面和设置开关"
            on:click={() => onChange('self_mod', features.self_mod === false)}
          >
            <span class="knob"></span>
          </button>
        </div>
        <div class="g-item">
          <span class="g-label">允许Pawch操控电脑</span>
          <button
            class="switch"
            class:on={features.computer !== false}
            role="switch"
            aria-checked={features.computer !== false}
            aria-label="电脑操作开关"
            on:click={() => onChange('computer', features.computer === false)}
          >
            <span class="knob"></span>
          </button>
        </div>
        <div class="g-item">
          <span class="g-label">网页断开时取消本轮任务</span>
          <button
            class="switch"
            class:on={!!features.cancel_on_disconnect}
            role="switch"
            aria-checked={!!features.cancel_on_disconnect}
            aria-label="断线取消开关"
            on:click={() => onChange('cancel_on_disconnect', !features.cancel_on_disconnect)}
          >
            <span class="knob"></span>
          </button>
        </div>
        <div class="g-item">
          <span class="g-label">浏览器空闲回收</span>
          <button
            class="switch"
            class:on={browserReclaim}
            role="switch"
            aria-checked={browserReclaim}
            aria-label="浏览器空闲回收开关"
            on:click={() => onBrowserReclaim(!browserReclaim)}
          >
            <span class="knob"></span>
          </button>
        </div>
        {#if browserReclaim}
          <div class="g-item">
            <span class="g-label">回收时间</span>
            <span class="g-threshold">
              <input
                type="number"
                min="1"
                max="1440"
                value={browserReclaimMinutes}
                title="分钟：空闲超过这个时间就回收浏览器；1–1440，默认 10（面板开着但一直没操作也算）"
                on:change={(e) => {
                  const el = e.currentTarget;
                  onBrowserReclaimMinutes(el.value);
                  // 越界/空值被夹回后，若夹出来的值与旧值相同，Svelte 不会重绘 input——手动对表
                  tick().then(() => { el.value = String(browserReclaimMinutes); });
                }}
              />
              <span class="pct">分钟</span>
            </span>
          </div>
        {/if}
        <div class="g-item">
          <span class="g-label">报错重试次数</span>
          <span class="g-threshold">
            <input
              type="number"
              min="0"
              max="20"
              value={maxRetries}
              title="遇到瞬态报错、429 限流或 5xx 时的自动重试次数（0 表示不重试，默认 5，范围 0–20）"
              on:change={(e) => {
                const el = e.currentTarget;
                onMaxRetries(el.value);
                tick().then(() => { el.value = String(maxRetries); });
              }}
            />
            <span class="pct">次</span>
          </span>
        </div>
        <div class="g-item">
          <span class="g-label">ask提问后是否一直等待</span>
          <div class="g-ctrl g-ctrl-short">
            <Select
              value={askWaitForever ? 'yes' : 'no'}
              options={[
                { value: 'yes', label: '是' },
                { value: 'no', label: '否' },
              ]}
              title="ask提问后是否一直等待"
              on:change={(e) => onAskWaitForever(e.detail === 'yes')}
            />
          </div>
        </div>
        {#if !askWaitForever}
          <div class="g-item">
            <span class="g-label">提问超时自动继续</span>
            <span class="g-threshold">
              <input
                type="number"
                min="10"
                max="86400"
                value={askTimeoutSecs}
                title="秒：到时用户还没回答，就按模型自己的最佳判断继续"
                on:change={(e) => onAskTimeout(e.currentTarget.value)}
              />
              <span class="pct">秒</span>
            </span>
          </div>
        {/if}
      </div>
    </section>

    <section class="g-sec">
      <div class="g-sec-title">子代理</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">运行数量上限</span>
          <span class="g-threshold">
            <input
              type="number"
              min="0"
              max="20"
              value={subagentMaxConcurrent}
              title="最多同时运行的子代理数量（超出自动排队等待，0 表示禁止派发，默认 10，范围 0–20）"
              on:change={(e) => {
                const el = e.currentTarget;
                onSubagentMaxConcurrent(el.value);
                tick().then(() => { el.value = String(subagentMaxConcurrent); });
              }}
            />
            <span class="pct">个</span>
          </span>
        </div>
        <div class="g-item">
          <div class="g-label-col">
            <span class="g-label">运行超时时间</span>
            <span class="g-sub-hint">0 即表示无超时限制</span>
          </div>
          <span class="g-threshold">
            <input
              type="number"
              min="0"
              max="86400"
              value={subagentTimeoutSecs}
              title="秒：单个子代理最长运行时间，0 表示无限制，范围 0–86400"
              on:change={(e) => {
                const el = e.currentTarget;
                onSubagentTimeout(el.value);
                tick().then(() => { el.value = String(subagentTimeoutSecs); });
              }}
            />
            <span class="pct">秒</span>
          </span>
        </div>
      </div>
    </section>

    <section class="g-sec">
      <div class="g-sec-title">压缩</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">自动压缩上下文</span>
          <button
            class="switch"
            class:on={compactEnabled !== false}
            role="switch"
            aria-checked={compactEnabled !== false}
            aria-label="自动压缩开关"
            on:click={onCompactEnabled}
          >
            <span class="knob"></span>
          </button>
        </div>
        <div class="g-item">
          <span class="g-label">上下文压缩阈值</span>
          <span class="g-threshold">
            <input
              type="number"
              min="0"
              max="100"
              value={compactPercent}
              title="上下文占到窗口这条线时，本轮结束后静默压缩；0–100，默认 85"
              on:change={(e) => onCompactPercent(e.currentTarget.value)}
            />
            <span class="pct">%</span>
          </span>
        </div>
      </div>
    </section>
  </div>
{/if}

<style>
  .general {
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
    color: var(--g6);
    font-weight: 600;
    letter-spacing: 0.02em;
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
  /* 同一个大框里的不同项目用分隔线隔开 */
  .g-item + .g-item {
    border-top: 1px solid var(--settings-nav-line);
  }
  .g-label {
    font-size: 13px;
    color: var(--g7);
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .g-label-col {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
    min-width: 0;
  }
  .g-label-col .g-label {
    flex: none;
  }
  .g-sub-hint {
    font-size: 11px;
    color: var(--g5);
    line-height: 1.3;
  }
  .g-ctrl {
    flex: none;
    width: 180px;
  }
  /* 是/否这种短选项不用跟语言/阈值一样占 180px */
  .g-ctrl-short {
    width: 90px;
  }
  .g-ctrl :global(.csel) {
    font-size: 12px;
    padding: 6px 8px;
  }
  /* 语言/是-否这类短选择框：文案居中（2026-12-06 用户） */
  .g-ctrl :global(.csel-label) {
    flex: 1;
    text-align: center;
  }
  .g-threshold {
    position: relative;
    display: block;
    flex: none;
    width: 90px;
    color: var(--g6);
    font-size: 12.5px;
  }
  .g-threshold input {
    width: 90px;
    box-sizing: border-box;
    padding: 5px 20px;
    border-radius: 6px;
    border: 1.5px solid var(--g3);
    background: transparent;
    color: var(--g7);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    text-align: center;
    outline: none;
  }
  .g-threshold input:focus {
    border-color: var(--g5);
  }
  .pct {
    position: absolute;
    right: 8px;
    top: 50%;
    transform: translateY(-50%);
    pointer-events: none;
    color: var(--g5);
  }
</style>
