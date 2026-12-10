<script>
  // 安卓模拟器面板（2026-12-05 从 plugins/android 的 iframe 页迁成宿主 Svelte 组件）。
  // 引擎/帧源仍在宿主与原生模拟器进程；面板直接调 /api/android/*（不再走桥）。
  import { onMount } from 'svelte';

  export let active = true;

  let running = false;
  let booted = false;
  let busy = false;
  let sdkError = '';
  let avd = '';
  let curSeq = null;
  let devW = 0;
  let devH = 0;
  let imgSrc = '';
  let msgText = '';
  let msgErr = false;

  function setMsg(text, err = false) {
    msgText = text || '';
    msgErr = !!err;
  }
  async function api(url, opts) {
    const r = await fetch(url, { cache: 'no-store', ...(opts || {}) });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
    return j;
  }
  function post(ep, payload) {
    return api('/api/android/' + ep, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload || {}),
    });
  }

  async function tickState() {
    if (!active) return;
    try {
      const s = await api('/api/android/state');
      avd = s.avd || '';
      sdkError = s.sdk_ok ? '' : String(s.sdk_error || '找不到 Android SDK');
      running = !!s.running;
      booted = !!s.booted;
      if (!running) {
        curSeq = null;
        imgSrc = '';
      }
    } catch (e) {
      setMsg('状态拿不到：' + (e.message || e), true);
    }
  }
  async function tickFrame() {
    if (!active || !running) return;
    try {
      const q = curSeq != null ? `?seq=${encodeURIComponent(curSeq)}` : '';
      const f = await api('/api/android/frame' + q);
      if (!f || f.seq == null) {
        curSeq = null;
        imgSrc = '';
        return;
      }
      if (f.seq === curSeq || f.png == null) return;
      curSeq = f.seq;
      devW = f.w || 0;
      devH = f.h || 0;
      imgSrc = 'data:image/png;base64,' + f.png;
    } catch {
      /* 模拟器刚关：下一轮 state 会跟上来 */
    }
  }

  async function act(ep, payload) {
    try {
      await post(ep, payload);
    } catch (e) {
      setMsg(e.message || String(e), true);
    }
  }
  async function slow(ep, note) {
    busy = true;
    setMsg(note || '');
    try {
      await post(ep, {});
      setMsg('');
    } catch (e) {
      setMsg(e.message || String(e), true);
    }
    busy = false;
    tickState();
    tickFrame();
  }

  function screenClick(e) {
    if (!devW) return;
    const r = e.currentTarget.getBoundingClientRect();
    const x = Math.round(((e.clientX - r.left) / r.width) * devW);
    const y = Math.round(((e.clientY - r.top) / r.height) * devH);
    act('touch', { x, y });
  }
  let lastWheel = 0;
  function screenWheel(e) {
    if (!devW) return;
    e.preventDefault();
    const now = Date.now();
    if (now - lastWheel < 250) return;
    lastWheel = now;
    const dy = e.deltaY;
    if (!dy) return;
    const cx = Math.round(devW / 2);
    const y0 = Math.round(devH * 0.68);
    act('touch', { x: cx, y: y0, x2: cx, y2: Math.max(60, y0 - dy * 2.5), duration_ms: 220 });
  }

  onMount(() => {
    tickState();
    tickFrame();
    const ts = setInterval(tickState, 2000);
    const tf = setInterval(tickFrame, 600);
    return () => {
      clearInterval(ts);
      clearInterval(tf);
    };
  });
  // 切回页签立即补一次（隐藏期间不轮询）
  $: if (active) {
    tickState();
    tickFrame();
  }

  $: status = running ? (booted ? `运行中 · ${avd}` : 'boot 中…（首次约 40s）') : sdkError ? '缺环境' : '未启动';
  $: genericMiss = sdkError === '找不到 Android SDK';
</script>

<div class="and-wrap">
  <div class="bar">
    {#if !running}<button class="btn primary" disabled={busy || !!sdkError} on:click={() => slow('start', '启动中…（首次约 40 秒）')}>启动</button>{/if}
    {#if running}<button class="btn" disabled={busy} on:click={() => slow('stop', '关闭中…')}>关闭</button>{/if}
    {#if running}
      <button class="btn and-nav" title="返回" disabled={busy || !booted} on:click={() => act('key', { keycode: 4 })}>◁</button>
      <button class="btn and-nav" title="HOME" disabled={busy || !booted} on:click={() => act('key', { keycode: 3 })}>○</button>
      <button class="btn and-nav" title="最近任务" disabled={busy || !booted} on:click={() => act('key', { keycode: 187 })}>□</button>
    {/if}
    {#if running}<span class="status">{status}</span>{/if}
  </div>
  <div class="msg" class:err={msgErr}>{msgText}</div>

  {#if running && curSeq}
    <div class="screen" on:wheel={screenWheel}>
      <img src={imgSrc} alt="安卓画面" draggable="false" on:click={screenClick} />
    </div>
  {:else if running}
    <div class="empty booting">
      <div class="spin"></div>
      <div>等第一帧画面…</div>
    </div>
  {:else if sdkError}
    <div class="empty">
      <div class="sdk-title">这台电脑还没有可用的 Android SDK</div>
      {#if !genericMiss}<div class="sdk-err">{sdkError}</div>{/if}
      <div class="sdk-sub">装好 SDK（platform-tools + emulator）后，把根目录写进 设置 android.sdk_path，或设环境变量 PAWCH_AGENT_ANDROID_SDK；也可以直接跟 agent 说「帮我装安卓模拟器环境」。</div>
    </div>
  {:else}
    <div class="empty"><div>模拟器没在跑。<br />点「启动」开机（首次冷启动约 40 秒）。</div></div>
  {/if}
</div>

<style>
  .and-wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    font-size: 13px;
  }
  .bar {
    display: flex;
    gap: 6px;
    align-items: center;
    flex-wrap: wrap;
    padding: 8px 10px;
    border-bottom: 1px solid var(--g3);
    flex: none;
  }
  :global(#app) .and-wrap .bar button.btn {
    height: 26px;
    font-size: 12px;
    padding: 0 10px;
    border-radius: 7px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
  }
  :global(#app) .and-wrap .bar button.btn.and-nav {
    min-width: 28px;
    padding: 0 8px;
  }
  .status {
    margin-left: auto;
    font-size: 12px;
    color: var(--g5);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .msg {
    font-size: 12px;
    padding: 4px 10px 0;
    min-height: 18px;
    flex: none;
  }
  .msg.err {
    color: var(--t-red-fg);
  }
  .screen {
    display: flex;
    justify-content: center;
    padding: 10px;
    min-height: 0;
    overflow: auto;
  }
  .screen img {
    width: 100%;
    max-width: 420px;
    height: auto;
    border-radius: 10px;
    cursor: crosshair;
    user-select: none;
    -webkit-user-drag: none;
    /* 2026-12-08 内容区不铺实底（与产物/网页预览一致） */
    background: transparent;
    border: 1px solid var(--g3);
  }
  .empty {
    /* 空态/未启动提示：占满剩余高度、上下居中（2026-12-09 用户） */
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.8;
    text-align: center;
    padding: 16px;
  }
  .empty .sdk-title {
    color: var(--g7);
    font-weight: 650;
    margin-bottom: 8px;
  }
  .empty .sdk-err {
    display: inline-block;
    text-align: left;
    max-width: 92%;
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 8px;
    padding: 8px 10px;
    font-size: 12px;
    color: var(--g6);
    white-space: pre-wrap;
    word-break: break-all;
    margin-bottom: 8px;
  }
  .empty .sdk-sub {
    text-align: left;
    max-width: 92%;
    display: inline-block;
  }
  .spin {
    width: 22px;
    height: 22px;
    margin: 0 auto 10px;
    border-radius: 50%;
    border: 2px solid var(--g4);
    border-top-color: var(--g6);
    animation: and-spin 0.9s linear infinite;
  }
  @keyframes and-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
