<script>
  import { onDestroy } from 'svelte';

  export let tab;
  export let version = '';

  let checking = false;
  let info = null;
  let err = '';
  let msg = '';
  let dl = null;
  let timer = 0;
  let installing = false;
  let canceling = false;
  let probing = false;
  let probeErr = '';
  let mirrorLines = [];
  let selectedLine = '';

  const GITHUB_URL = 'https://github.com/pumu21600-boop/Pawch-Agent';
  const WEBSITE_URL = 'https://pawchagent.top';

  // 壳里走系统默认浏览器（webview 自己的新窗口会被 on_new_window 拒掉）；
  // 普通浏览器打开时保留 target=_blank 的原生行为。
  function openExternal(e, url) {
    if (window.agentWinApi && window.agentWinApi.openExternal) {
      e.preventDefault();
      window.agentWinApi.openExternal(url);
    }
  }

  const fmtBytes = (n) => {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024) return `${(v / 1024 / 1024).toFixed(1)} MB`;
    if (v >= 1024) return `${(v / 1024).toFixed(0)} KB`;
    return `${v} B`;
  };
  // 必须用响应式声明：模板里的 {pct()} 是函数调用，编译器只看得到函数名、
  // 看不到函数体里的 dl，dl 轮询更新时百分比会一直停在上一次的值（实测卡 0%）
  let pct = 0;
  $: pct = dl && dl.total ? Math.min(100, Math.round((dl.bytes / dl.total) * 100)) : 0;

  async function api(path, body) {
    const res = await fetch(path, body === undefined ? {} : {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    const j = await res.json().catch(() => ({}));
    if (!res.ok || j.error) throw new Error(j.error || `HTTP ${res.status}`);
    return j;
  }

  async function check() {
    checking = true;
    err = '';
    msg = '';
    try {
      info = await api('/api/update/check');
      mirrorLines = [];
      selectedLine = '';
      // 不自动测速：测速要向十几个镜像站各发一个请求，等用户点「测速」再跑
    } catch (e) {
      err = e.message || String(e);
    } finally {
      checking = false;
    }
  }
  async function probe() {
    probing = true;
    probeErr = '';
    try {
      const r = await api('/api/update/probe');
      mirrorLines = r.mirrors || [];
      const still = mirrorLines.find((l) => l.id === selectedLine && l.available);
      const best = mirrorLines.find((l) => l.available);
      selectedLine = (still || best)?.id || '';
    } catch (e) {
      probeErr = e.message || String(e);
    } finally {
      probing = false;
    }
  }
  function fmtSpeed(n) {
    const v = Number(n) || 0;
    if (!v) return '—';
    if (v >= 1024 * 1024) return `${(v / 1024 / 1024).toFixed(1)} MB/s`;
    if (v >= 1024) return `${(v / 1024).toFixed(0)} KB/s`;
    return `${v} B/s`;
  }

  function stopPoll() {
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
  }
  async function poll() {
    try {
      dl = await api('/api/update/progress');
      if (!dl.running) stopPoll();
    } catch {}
  }
  async function download() {
    err = '';
    msg = '';
    try {
      await api('/api/update/download', { mirror: selectedLine || 'direct' });
      dl = { running: true, bytes: 0, total: info?.asset_size || 0 };
      stopPoll();
      timer = setInterval(poll, 500);
    } catch (e) {
      err = e.message || String(e);
    }
  }
  async function install() {
    err = '';
    try {
      await api('/api/update/install', {});
      installing = true;
      msg = '正在安装，应用会自动重启…';
    } catch (e) {
      err = e.message || String(e);
    }
  }
  async function cancelDownload() {
    if (canceling) return;
    canceling = true;
    err = '';
    try {
      await api('/api/update/cancel', {});
      stopPoll();
      dl = null;
      msg = '下载已取消';
    } catch (e) {
      err = e.message || String(e);
    } finally {
      canceling = false;
    }
  }

  onDestroy(stopPoll);
</script>

{#if tab === 'about'}
  <div class="about-page">
    <div class="brand">
      <img class="app-icon" src="/pawch-icon.svg" alt="Pawch Agent" />
      <div class="brand-text">
        <div class="app-name">Pawch Agent</div>
      </div>
    </div>

    <section class="g-sec">
      <div class="g-sec-title">项目链接</div>
      <div class="g-box">
        <a
          class="g-item url-row"
          href={WEBSITE_URL}
          target="_blank"
          rel="noreferrer"
          title="在默认浏览器中打开"
          on:click={(e) => openExternal(e, WEBSITE_URL)}
        >
          <span class="g-label">官网</span>
          <span class="url-link">
            <span class="url-text">{WEBSITE_URL}</span>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 4h6v6"/><path d="M20 4l-8.5 8.5"/><path d="M18 13.5V19a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5.5"/></svg>
          </span>
        </a>
        <a
          class="g-item url-row"
          href={GITHUB_URL}
          target="_blank"
          rel="noreferrer"
          title="在默认浏览器中打开"
          on:click={(e) => openExternal(e, GITHUB_URL)}
        >
          <span class="g-label">GitHub</span>
          <span class="url-link">
            <span class="url-text">{GITHUB_URL}</span>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 4h6v6"/><path d="M20 4l-8.5 8.5"/><path d="M18 13.5V19a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5.5"/></svg>
          </span>
        </a>
      </div>
    </section>

    <section class="g-sec">
      <div class="g-sec-title">版本更新</div>
      <div class="g-box">
        <div class="g-item">
          <span class="g-label">当前版本 v{version || '—'}</span>
          <div class="update-ctl">
            {#if info && !info.has_update}<span class="upd-status">已是最新版本</span>{/if}
            <button class="btn primary" disabled={checking || installing} on:click={check}>
              {checking ? '检查中…' : '检查更新'}
            </button>
          </div>
        </div>

        {#if info && info.has_update}
          <div class="g-item">
            <span class="g-label">
              发现新版本 <b>v{info.latest}</b>
              {#if info.via_mirror}<span class="upd-sub">（镜像检查）</span>{/if}
            </span>
            <div class="update-actions">
              {#if !dl || (!dl.running && !dl.done)}
                <button class="btn" disabled={probing} on:click={download}>{probing ? '测速中…' : '下载更新'}</button>
              {/if}
              <a
                class="btn page-link"
                href={info.page_url}
                target="_blank"
                rel="noreferrer"
                on:click={(e) => openExternal(e, info.page_url)}
              >查看发布页</a>
            </div>
          </div>

          {#if dl && (dl.running || dl.done)}
            <div class="g-item">
              <span class="g-label">{dl.done ? '下载完成' : '下载进度'}</span>
              <span class="dl-status">
                {pct}% · 已下载 {fmtBytes(dl.bytes)} / {fmtBytes(dl.total)}
                {#if dl.used_mirror} · 镜像{/if}
              </span>
              {#if dl.running}
                <button class="btn" disabled={canceling} on:click={cancelDownload}>{canceling ? '取消中…' : '取消下载'}</button>
              {/if}
            </div>
            <div class="g-progress" class:is-running={dl.running} class:is-done={dl.done}>
              <div class="seek">
                <div class="seek-track"><div class="seek-fill" style={`width:${pct}%`}></div></div>
              </div>
            </div>
          {/if}

          {#if info.notes}
            <div class="g-notes-block">
              <div class="g-notes-title">更新说明</div>
              <pre class="notes">{info.notes}</pre>
            </div>
          {/if}

          {#if dl && dl.done && !installing}
            <div class="g-item sep-top">
              <span class="g-label">安装</span>
              <button class="btn" on:click={install}>安装并重启</button>
            </div>
          {/if}

          {#if dl && dl.error}
            <div class="g-error-block">{dl.error}</div>
          {/if}
        {/if}
      </div>
    </section>

    {#if info && info.has_update}
      <section class="g-sec">
        <div class="g-sec-title">下载线路</div>
        <div class="g-box">
          <div class="g-item">
            <span class="g-label">选择下载源</span>
            <div class="update-actions">
              <span class="upd-status">{probing ? '测速中…' : mirrorLines.length ? '已测速' : '尚未测速，默认直连'}</span>
              <button class="btn" disabled={probing || (dl && dl.running)} on:click={probe}>
                {probing ? '测速中…' : mirrorLines.length ? '重新测速' : '测速'}
              </button>
            </div>
          </div>
          {#each mirrorLines as l (l.id)}
            <button
              class="mirror-row"
              class:sel={selectedLine === l.id}
              disabled={!l.available}
              title={`${l.url}${l.error ? `\n${l.error}` : ''}`}
              on:click={() => (selectedLine = l.id)}
            >
              <span class="mirror-dot" class:ok={l.available}></span>
              <span class="mirror-name">{l.label}</span>
              <span class="mirror-lat">{l.available ? `${l.latency_ms} ms` : '不可用'}</span>
              <span class="mirror-speed">{l.available ? fmtSpeed(l.speed_bps) : ''}</span>
            </button>
          {/each}
          {#if probeErr}<div class="mirror-err">{probeErr}</div>{/if}
        </div>
      </section>
    {/if}

    {#if msg}<div class="about-msg">{msg}</div>{/if}
    {#if err}<div class="about-msg err">{err}</div>{/if}
  </div>
{/if}

<style>
  .about-page {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 2px 0 6px;
  }
  .app-icon {
    width: 56px;
    height: 56px;
    border-radius: 14px;
    flex: none;
    display: block;
  }
  .app-name {
    font-size: 19px;
    font-weight: 650;
    line-height: 1.3;
    letter-spacing: 0.2px;
    color: var(--g7);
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
    gap: 6px;
    font-size: 13px;
    color: var(--g7);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .url-row {
    color: inherit;
    text-decoration: none;
  }
  .url-link {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    max-width: 70%;
    color: var(--g6);
  }
  .url-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .url-link svg {
    width: 14px;
    height: 14px;
    flex: none;
    color: var(--g5);
  }
  .url-row:hover .url-link {
    color: var(--g7);
  }
  .update-ctl {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
  }
  .update-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .upd-status,
  .upd-sub {
    font-size: 11.5px;
    color: var(--g5);
  }
  .upd-sub {
    font-weight: 400;
  }
  .page-link {
    display: inline-flex;
    align-items: center;
    text-decoration: none;
  }
  .dl-status {
    font-size: 11.5px;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .g-progress {
    padding: 4px 0 14px;
    overflow: visible;
  }
  .seek {
    position: relative;
    height: 10px;
    display: flex;
    align-items: center;
  }
  /* 玻璃凹槽轨道 + 立体光泽填充 + 运行中柔和扫光 */
  .seek-track {
    width: 100%;
    height: 6px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--g4) 24%, transparent);
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.18),
      0 1px 0 rgba(255, 255, 255, 0.14);
    overflow: hidden;
  }
  .seek-fill {
    position: relative;
    height: 100%;
    border-radius: inherit;
    background: linear-gradient(90deg, #648de0 0%, #89aff5 55%, #b2ccff 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.55),
      0 0 8px rgba(100, 141, 224, 0.35);
    transition: width 0.32s cubic-bezier(0.22, 1, 0.36, 1);
    overflow: hidden;
  }
  .g-progress.is-running .seek-fill::after {
    content: '';
    position: absolute;
    inset: 0;
    background: linear-gradient(
      90deg,
      transparent 0%,
      rgba(255, 255, 255, 0.45) 50%,
      transparent 100%
    );
    transform: translateX(-100%);
    animation: prog-sheen 1.8s ease-in-out infinite;
  }
  .g-progress.is-done .seek-fill {
    background: linear-gradient(90deg, #4f85e6 0%, #7aa5f8 100%);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.5);
  }
  @keyframes prog-sheen {
    0% { transform: translateX(-100%); }
    100% { transform: translateX(160%); }
  }
  .g-notes-block {
    padding: 12px 0;
    border-top: 1px solid var(--settings-nav-line);
  }
  .g-notes-title {
    margin-bottom: 6px;
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .notes {
    margin: 0;
    max-height: 190px;
    overflow: auto;
    white-space: pre-wrap;
    word-break: break-word;
    font: inherit;
    font-size: 12px;
    line-height: 1.7;
    color: var(--g6);
  }
  .sep-top {
    border-top: 1px solid var(--settings-nav-line);
  }
  .g-error-block {
    padding: 10px 0 12px;
    border-top: 1px solid var(--settings-nav-line);
    color: var(--tint-red-fg);
    font-size: 12px;
    line-height: 1.6;
    overflow-wrap: anywhere;
  }
  .mirror-row {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px 12px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
    position: relative;
  }
  .mirror-row:hover {
    background: transparent;
    color: var(--g7);
  }
  .mirror-row.sel {
    color: var(--sel-fg);
    font-weight: 600;
  }
  .mirror-row:disabled {
    cursor: default;
    opacity: 0.65;
  }
  .mirror-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--g4);
    flex: none;
  }
  .mirror-dot.ok {
    background: var(--tint-green-fg);
  }
  .mirror-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mirror-lat {
    flex: none;
    width: 58px;
    text-align: right;
    color: var(--g6);
    font-variant-numeric: tabular-nums;
  }
  .mirror-speed {
    flex: none;
    width: 92px;
    text-align: right;
    color: var(--g5);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mirror-row:disabled .mirror-speed {
    color: var(--tint-red-fg);
  }
  .mirror-err {
    padding: 8px 12px;
    color: var(--tint-red-fg);
    font-size: 12px;
    line-height: 1.6;
  }
  .about-msg {
    margin-top: -6px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--g5);
    overflow-wrap: anywhere;
  }
  .about-msg.err {
    color: var(--danger, #d9534f);
  }
</style>
