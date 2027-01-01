<script>
  // 使用统计面板（2026-12-05 从 plugins/usage 的 iframe 页迁成宿主 Svelte 组件）。
  // 三段：本次对话用量 / 各模型占比圆环 / 价格表（元 / 百万 token）。
  // 数据直接取 /api/usage 与 /api/usage/prices（宿主同源，不再走桥）。
  import { onMount } from 'svelte';
  import { requestJson } from '../api';
  import { glideIndicator } from '../glide.js';
  import { scrollFade } from '../scrollFade.js';

  export let sessionId = '';

  let booted = false;
  let usage = null;
  let usageErr = '';
  let ringRows = [];
  let ringView = 'tokens';
  let detailView = 'main'; // 'main' | 'media' | 'compact' | 'subagent'
  let ringErr = '';
  let channels = [];
  let priceRows = [];
  let priceMsg = '';
  let priceOk = false;
  let priceDirty = false; // 有未保存的价格改动时才显示保存按钮
  let openPrice = {}; // 每个模型自己的价格编辑区是否展开（按 index）
  let picker = null; // { i, x, top, w, maxH }
  let openGroup = '';
  let manualModel = '';

  // 圆环/图例 12 色：原 5 个暖色（陶土/赭石/珊瑚/棕褐/灰褐）2026-12-06 换成蓝系，其余不动
  const RING_COLORS = ['#4f8be6', '#93c6f7', '#9aa86f', '#6f97a8', '#a97ea8', '#3f5bb8', '#8d8bb0', '#7f9b86', '#5fc6e0', '#7c8fa6', '#8f9cf0', '#93a38b'];

  const num = (n) => (n ?? 0).toLocaleString('zh-CN');
  const money = (v) => '¥' + (v ?? 0).toFixed(4);
  function shortNum(n) {
    if (n >= 1e8) return (n / 1e8).toFixed(2) + '亿';
    if (n >= 1e4) return (n / 1e4).toFixed(2) + '万';
    return num(n);
  }
  const api = (url, opts) => requestJson(url, { cache: 'no-store', ...(opts || {}) });

  async function refreshUsage() {
    try {
      if (!sessionId) {
        const p = await api('/api/usage/prices');
        usage = {
          totals: { prompt_tokens: 0, cached_tokens: 0, completion_tokens: 0, requests: 0, errors: 0, cost_usd: 0 },
          totals_main: null,
          spend_total_usd: p.spend_total_usd || 0,
        };
      } else {
        usage = await api(`/api/usage?group=model&range=all&session=${encodeURIComponent(sessionId)}`);
      }
      usageErr = '';
    } catch (e) {
      usageErr = String(e.message || e);
    }
  }
  async function refreshModels() {
    try {
      const r = await api('/api/usage?group=model&range=all');
      ringRows = r.rows || [];
      ringErr = '';
    } catch (e) {
      ringErr = String(e.message || e);
    }
  }
  async function loadPrices() {
    try {
      const d = await api('/api/usage/prices');
      channels = d.channels || [];
      priceRows = (d.prices || []).map((p) => ({ ...p }));
      openPrice = {}; // 重新载入后全部收起，按模型自己再展开
      priceDirty = false;
      priceMsg = '';
    } catch (e) {
      priceMsg = String(e.message || e);
      priceOk = false;
    }
  }

  onMount(() => {
    booted = true;
    loadPrices();
    refreshUsage();
    refreshModels();
    let tick = 0;
    const t = setInterval(() => {
      refreshUsage();
      if (++tick % 3 === 0) refreshModels();
    }, 5000);
    return () => clearInterval(t);
  });
  $: if (booted) {
    void sessionId;
    refreshUsage();
  }

  // —— 用量（本次对话：按 主对话 / 媒体理解 / 压缩 / 子代理 拆分）——
  $: totals = (usage && usage.totals) || {};
  $: totalsOnlyMain = (usage && usage.totals_only_main) || (usage && usage.totals_main) || totals;
  $: totalsMedia = (usage && usage.totals_media) || {};
  $: totalsCompact = (usage && usage.totals_compact) || {};
  $: totalsSubagent = (usage && usage.totals_subagent) || {};
  $: hasAnyUsage =
    (totals.requests || 0) > 0 ||
    (totalsOnlyMain.requests || 0) > 0 ||
    (totalsMedia.requests || 0) > 0 ||
    (totalsCompact.requests || 0) > 0 ||
    (totalsSubagent.requests || 0) > 0;
  $: activeStats =
    detailView === 'media'
      ? totalsMedia
      : detailView === 'compact'
        ? totalsCompact
        : detailView === 'subagent'
          ? totalsSubagent
          : totalsOnlyMain;
  $: inputTotal = activeStats.prompt_tokens || 0;
  $: hitRate =
    inputTotal > 0 && activeStats.cached_tokens != null
      ? ((activeStats.cached_tokens / inputTotal) * 100).toFixed(1) + '%'
      : '—';

  // —— 占比圆环 ——
  $: ringSorted = ringRows.map((r) => ({ ...r, v: ringView === 'tokens' ? (r.prompt_tokens || 0) + (r.completion_tokens || 0) : r.cost_usd || 0 })).sort((a, b) => b.v - a.v);
  $: ringActive = ringSorted.filter((r) => r.v > 0);
  $: ringZero = ringSorted.length - ringActive.length;
  $: ringTotal = ringActive.reduce((s, r) => s + r.v, 0);
  $: slices = (() => {
    const C = 2 * Math.PI * 46;
    let acc = 0;
    // 只有一项时画满整圈，否则 100% 的那一圈会在顶部留一个 1.5px 的缺口
    const single = ringActive.length === 1;
    return ringActive.map((r, i) => {
      const len = (r.v / ringTotal) * C;
      const dash = single ? C : Math.max(len - Math.min(1.5, len * 0.25), 0.2);
      const s = { color: RING_COLORS[i % RING_COLORS.length], dash: `${dash.toFixed(3)} ${(C - dash).toFixed(3)}`, off: (-acc).toFixed(3) };
      acc += len;
      return s;
    });
  })();

  // —— 价格表 ——
  function chanOf(host) {
    return channels.find((c) => c.host === host);
  }
  function pickerLabel(r) {
    if (!r.provider) return '选择渠道 · 模型';
    const c = chanOf(r.provider);
    return (c ? c.name + ' · ' : r.provider + ' · ') + (r.model || '（未选模型）');
  }
  function openPicker(e, i) {
    const rect = e.currentTarget.getBoundingClientRect();
    // 上弹优先（与历史行为一致）：下方不足 240 且上方空间更大就往上弹；
    // 上弹用 bottom 锚定，菜单比最大高度短也不会错位。
    const below = window.innerHeight - rect.bottom - 10;
    const above = rect.top - 10;
    const up = below < 240 && above > below;
    const maxH = Math.max(120, Math.min(420, up ? above : below));
    const x = Math.max(4, Math.min(rect.left, window.innerWidth - 324));
    const w = Math.max(220, Math.min(320, rect.width));
    const style = up
      ? `left:${Math.round(x)}px; bottom:${Math.round(window.innerHeight - rect.top + 4)}px; width:${Math.round(w)}px; max-height:${Math.round(maxH)}px;`
      : `left:${Math.round(x)}px; top:${Math.round(rect.bottom + 4)}px; width:${Math.round(w)}px; max-height:${Math.round(maxH)}px;`;
    picker = { i, style };
    openGroup = priceRows[i] && priceRows[i].provider ? priceRows[i].provider : '';
    manualModel = (priceRows[i] && priceRows[i].model) || '';
  }
  function setPair(host, model) {
    if (!picker) return;
    priceRows[picker.i].provider = host;
    priceRows[picker.i].model = model;
    priceRows = priceRows.slice();
    priceDirty = true;
    picker = null;
  }
  function applyManual() {
    if (!picker) return;
    const mid = (manualModel || '').trim();
    const row = priceRows[picker.i];
    if (!mid || !row.provider) return;
    row.model = mid;
    priceRows = priceRows.slice();
    priceDirty = true;
    picker = null;
  }
  function togglePrice(i) {
    openPrice = { ...openPrice, [i]: !openPrice[i] };
  }
  function addRow() {
    const i = priceRows.length;
    priceRows = [...priceRows, { provider: '', model: '', prompt: 0, cached: 0, completion: 0 }];
    openPrice = { ...openPrice, [i]: true }; // 新行直接展开，省一次点击
    priceDirty = true;
  }
  async function delRow(i) {
    const prevRows = priceRows;
    const prevOpen = openPrice;
    const removed = priceRows[i];
    priceRows = priceRows.filter((_, x) => x !== i);
    // index 会前移：把展开态一起搬过去，别让后面的行串位
    const next = {};
    for (const [k, v] of Object.entries(openPrice)) {
      const n = Number(k);
      if (n < i) next[n] = v;
      else if (n > i) next[n - 1] = v;
    }
    openPrice = next;
    // 删掉的只是刚添加、未填完的空草稿行：无需打服务端
    if (!removed || !String(removed.provider || '').trim() || !String(removed.model || '').trim()) {
      return;
    }
    // 删掉已配置的价格行：立即持久化，避免用户未再点「保存」就刷新导致被删行复生
    const drafts = [];
    const valid = [];
    for (const r of priceRows) {
      const prov = String(r.provider || '').trim();
      const mod = String(r.model || '').trim();
      if (!prov || !mod) {
        drafts.push(r);
      } else {
        valid.push({
          provider: prov,
          model: mod,
          prompt: Number(r.prompt) || 0,
          cached: Number(r.cached) || 0,
          completion: Number(r.completion) || 0,
        });
      }
    }
    try {
      const r = await api('/api/usage/prices', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ prices: valid, currency: 'CNY', usd_cny_rate: 1 }),
      });
      const echoed = Array.isArray(r.prices) ? r.prices : [];
      const mismatch = echoed.length !== valid.length || valid.some((row, idx) => !samePrice(row, echoed[idx]));
      await loadPrices();
      if (drafts.length) {
        priceRows = [...priceRows, ...drafts];
        priceDirty = true;
      }
      await refreshUsage();
      await refreshModels();
      if (mismatch) {
        priceMsg = '保存后读回的价格与提交的不一致：服务端可能没有写入，请重试；反复出现请重启服务';
        priceOk = false;
        return;
      }
      priceMsg = r.recomputed ? `已删除并重算历史 ${r.recomputed.records} 条` : '已删除';
      priceOk = true;
    } catch (e) {
      priceRows = prevRows;
      openPrice = prevOpen;
      priceMsg = String(e.message || e);
      priceOk = false;
    }
  }
  function samePrice(a, b) {
    return !!a && !!b && a.provider === b.provider && a.model === b.model
      && Math.abs((a.prompt || 0) - (b.prompt || 0)) < 1e-9
      && Math.abs((a.cached || 0) - (b.cached || 0)) < 1e-9
      && Math.abs((a.completion || 0) - (b.completion || 0)) < 1e-9;
  }
  async function savePrices() {
    const sent = priceRows.map((r) => ({
      provider: String(r.provider || '').trim(),
      model: String(r.model || '').trim(),
      prompt: Number(r.prompt) || 0,
      cached: Number(r.cached) || 0,
      completion: Number(r.completion) || 0,
    }));
    if (sent.some((r) => !r.provider || !r.model)) {
      priceMsg = '有行的渠道或模型 id 是空的——补上或删掉该行';
      priceOk = false;
      return;
    }
    try {
      const r = await api('/api/usage/prices', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ prices: sent, currency: 'CNY', usd_cny_rate: 1 }),
      });
      const echoed = Array.isArray(r.prices) ? r.prices : [];
      const mismatch = echoed.length !== sent.length || sent.some((row, i) => !samePrice(row, echoed[i]));
      await loadPrices();
      await refreshUsage();
      await refreshModels();
      if (mismatch) {
        priceMsg = '保存后读回的价格与提交的不一致：服务端可能没有写入，请重试；反复出现请重启服务';
        priceOk = false;
        return;
      }
      priceMsg = r.recomputed ? `已保存，历史 ${r.recomputed.records} 条已按新价重算（仍有 ${r.recomputed.unpriced} 条未匹配到价格）` : '已保存';
      priceOk = true;
    } catch (e) {
      priceMsg = String(e.message || e);
      priceOk = false;
    }
  }
</script>

<svelte:window on:scroll={() => (picker = null)} on:resize={() => (picker = null)} />

<div class="usage-wrap">
  <div class="usage-sec">
    <div class="sec-title">
      <span>本对话数据</span>
      <span class="seg glide-tabs sec-tabs" use:glideIndicator={'.on'}>
        <button class:on={detailView === 'main'} on:click={() => (detailView = 'main')}>主对话</button>
        <button class:on={detailView === 'media'} on:click={() => (detailView = 'media')}>媒体理解</button>
        <button class:on={detailView === 'compact'} on:click={() => (detailView = 'compact')}>压缩</button>
        <button class:on={detailView === 'subagent'} on:click={() => (detailView = 'subagent')}>子代理</button>
      </span>
    </div>
    {#if usageErr}
      <div class="box"><div class="err">{usageErr}</div></div>
    {:else if !usage}
      <div class="box"><div class="empty">读取中…</div></div>
    {:else if !hasAnyUsage}
      <div class="box"><div class="empty">本次对话还没有模型调用。</div></div>
    {:else}
      <div class="box data-grid">
        <div class="data-cell"><span class="dk">输入</span><span class="dv">{num(activeStats.prompt_tokens || 0)} token</span></div>
        <div class="data-cell"><span class="dk">请求次数</span><span class="dv">{num(activeStats.requests || 0)}</span></div>
        <div class="data-cell"><span class="dk">输出</span><span class="dv">{num(activeStats.completion_tokens || 0)} token</span></div>
        <div class="data-cell"><span class="dk">平均首 token 延迟</span><span class="dv">{activeStats.avg_ttft_ms != null ? num(activeStats.avg_ttft_ms) + ' ms' : '—'}</span></div>
        <div class="data-cell"><span class="dk">缓存输入</span><span class="dv">{num(activeStats.cached_tokens || 0)} token</span></div>
        <div class="data-cell"><span class="dk">平均输出速度</span><span class="dv">{activeStats.avg_out_tps != null ? activeStats.avg_out_tps.toFixed(1) + ' tps' : '—'}</span></div>
        <div class="data-cell"><span class="dk">费用</span><span class="dv">{money(activeStats.cost_usd || 0)}</span></div>
        <div class="data-cell"><span class="dk">平均缓存命中率</span><span class="dv">{hitRate}</span></div>
      </div>
    {/if}
  </div>

  <div class="usage-sec">
    <div class="sec-title">
      <span>各模型占比</span>
      <span class="seg glide-tabs sec-tabs" use:glideIndicator={'.on'}>
        <button class:on={ringView === 'tokens'} on:click={() => (ringView = 'tokens')}>Token</button>
        <button class:on={ringView === 'cost'} on:click={() => (ringView = 'cost')}>费用</button>
      </span>
    </div>
    <div class="box ring-card">
      <div class="ring-body">
        <div class="donut-box">
          <svg class="donut" viewBox="0 0 120 120" aria-hidden="true">
            <circle class="track" cx="60" cy="60" r="46"></circle>
            {#each slices as s (s.off)}
              <circle class="slice" cx="60" cy="60" r="46" stroke={s.color} stroke-dasharray={s.dash} stroke-dashoffset={s.off}></circle>
            {/each}
          </svg>
          <div class="donut-center">
            <div class="dc-v">{ringTotal ? (ringView === 'cost' ? money(ringTotal) : shortNum(ringTotal)) : ringView === 'cost' ? money(0) : '0'}</div>
            <div class="dc-k">全部对话</div>
          </div>
        </div>
        <div class="legend scroll-fade" use:scrollFade>
          {#if ringErr}
            <div class="err">{ringErr}</div>
          {:else if !ringTotal}
            <div class="empty">{ringRows.length ? '这些模型在价格表里还没配价（切到 Token 看用量占比）' : '还没有历史记录。'}</div>
          {:else}
            {#each ringActive as r, i (r.key)}
              <div class="lg-row" title={r.key + ((r.unpriced_requests || 0) > 0 && (r.unpriced_requests || 0) < (r.requests || 0) ? `（其中 ${r.unpriced_requests} 次请求未计价，金额未计入）` : '')}>
                <span class="lg-dot" style="background:{RING_COLORS[i % RING_COLORS.length]}"></span>
                <span class="lg-name">{r.key}</span>
                <span class="lg-pct">{((r.v / ringTotal) * 100).toFixed(2)}%</span>
                <span class="lg-val">{ringView === 'cost' ? money(r.cost_usd) : shortNum(r.v)}</span>
              </div>
            {/each}
            {#if ringView === 'cost' && ringZero > 0}
              <div class="lg-note">另有 {ringZero} 个模型未计价，未计入费用占比</div>
            {/if}
          {/if}
        </div>
      </div>
    </div>
  </div>

  <div class="usage-sec price-sec">
    <div class="sec-title">
      价格设置
      <span class="sec-hint">元 / 百万 token</span>
      <span class="sec-actions">
        {#if priceDirty}
          <button class="save" on:click={savePrices}>保存</button>
        {/if}
        <button class="add-row" title="添加一行" aria-label="添加一行" on:click={addRow}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
        </button>
      </span>
    </div>
    <div class="box price-box">
      <div class="price-list-scroll scroll-fade" use:scrollFade>
      {#if !priceRows.length}
        <div class="price-empty">还没有设置价格</div>
      {/if}
      {#each priceRows as r, i (i)}
        <div class="price-item">
          <div class="price-summary-row">
            <button type="button" class="picker" on:click={(e) => openPicker(e, i)}>
              <span class="pk-label">{pickerLabel(r)}</span>
              <svg class="pk-caret" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
            </button>
            {#if !openPrice[i]}
              <span class="price-mini">输入 {r.prompt} · 缓存 {r.cached} · 输出 {r.completion}</span>
            {/if}
            <button
              class="price-toggle"
              class:open={openPrice[i]}
              title={openPrice[i] ? '收起价格' : '展开价格'}
              on:click={() => togglePrice(i)}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg>
            </button>
            <button class="trash" title="删除这一行" on:click={() => delRow(i)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
            </button>
          </div>
          {#if openPrice[i]}
            <div class="price-edit">
              <label>输入<input type="number" step="0.0001" min="0" bind:value={r.prompt} on:input={() => (priceDirty = true)} /></label>
              <label>缓存输入<input type="number" step="0.0001" min="0" bind:value={r.cached} on:input={() => (priceDirty = true)} /></label>
              <label>输出<input type="number" step="0.0001" min="0" bind:value={r.completion} on:input={() => (priceDirty = true)} /></label>
            </div>
          {/if}
        </div>
      {/each}
      </div>
    </div>
    {#if priceMsg}
      <div class="price-msg" class:ok={priceOk} class:err={!priceOk}>{priceMsg}</div>
    {/if}
  </div>
</div>

{#if picker}
  <div class="pk-back" role="presentation" on:click={() => (picker = null)}></div>
  <div class="pk-menu" style={picker.style}>
    {#each channels as c (c.host)}
      {@const isCur = priceRows[picker.i] && priceRows[picker.i].provider === c.host}
      <button type="button" class="pk-group" class:cur={isCur} on:click={() => (openGroup = openGroup === c.host ? '' : c.host)}>
        <span>{c.name}{#if isCur} · 当前{/if}</span>
        <svg class:open={openGroup === c.host} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg>
      </button>
      {#if openGroup === c.host}
        {#each c.models || [] as m (m)}
          <button type="button" class="pk-item" class:on={isCur && m === priceRows[picker.i].model} on:click={() => setPair(c.host, m)}>{m}</button>
        {/each}
      {/if}
    {/each}
    <div class="pk-sep"></div>
    <div class="pk-manual">
      <span class="pk-manual-k">模型 id</span>
      <input bind:value={manualModel} on:keydown={(e) => { if (e.key === 'Enter') { e.preventDefault(); applyManual(); } }} />
      <button type="button" on:click={applyManual}>确定</button>
    </div>
  </div>
{/if}

<style>
  /* 使用统计：撑满右栏视口，最后一块「价格设置」自适应剩余高度对齐下边缘且留出呼吸边距 */
  .usage-wrap {
    flex: 1 0 auto;
    height: 100%;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 2px 4px 0;
    font-size: 13px;
  }
  .usage-sec {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .usage-sec.price-sec {
    flex: 1 1 0%;
    min-height: 160px;
    padding-bottom: 10px;
    box-sizing: border-box;
  }
  .price-box {
    flex: 0 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .sec-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  /* 本对话数据：刷新贴这一行最右 */
  .usage-refresh {
    margin-left: auto;
    width: 24px;
    height: 24px;
    padding: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .usage-refresh:hover {
    color: var(--g7);
  }
  .usage-refresh .refresh-glyph {
    font-size: 14px;
    line-height: 1;
  }
  .sec-hint {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
  }
  .sec-tabs {
    margin-left: auto;
  }
  .sec-actions {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .add-row {
    width: 26px;
    height: 26px;
    display: grid;
    place-items: center;
    border: 1px solid var(--settings-nav-line);
    border-radius: 7px;
    background: transparent;
    color: var(--g6);
    cursor: pointer;
  }
  .add-row:hover {
    border-color: var(--g4);
    color: var(--g7);
  }
  .add-row svg {
    width: 14px;
    height: 14px;
  }
  .box {
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    overflow: hidden;
    background: transparent;
  }
  .box > * + * {
    position: relative;
  }
  .box > * + *::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
    pointer-events: none;
  }

  /* 本对话数据：两列 × 五行，中间竖线、每行横线 */
  .data-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }
  .data-grid > * + *::before {
    display: none;
  }
  .data-cell {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    padding: 10px 12px;
  }
  .data-cell:nth-child(odd) {
    border-right: 1px solid var(--settings-nav-line);
  }
  .data-cell:nth-child(n+3) {
    border-top: 1px solid var(--settings-nav-line);
  }
  .dk {
    flex: none;
    font-size: 13px;
    color: var(--g7);
    white-space: nowrap;
  }
  .dv {
    margin-left: auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 13px;
    font-weight: 600;
    color: var(--g7);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .err {
    color: var(--tint-red-fg);
    font-size: 12px;
    padding: 8px 12px;
  }
  .empty {
    color: var(--g5);
    font-size: 12px;
    padding: 16px 12px;
    text-align: center;
  }

  /* 各模型占比 */
  .ring-card {
    display: flex;
    flex-direction: column;
  }
  .seg {
    box-sizing: border-box;
    margin-left: auto;
    display: inline-flex;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 8px;
    background: transparent;
  }
  .seg::before {
    display: none;
  }
  .seg :global(.glide-bar) {
    top: -1px;
  }
  .seg button {
    height: 24px;
    padding: 0 9px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    transition: color 0.16s ease;
  }
  .seg button:hover {
    color: var(--g7);
  }
  .seg button.on {
    background: transparent;
    color: #1d4ed8;
    font-weight: 600;
  }
  :global([data-theme='dark']) .seg button.on {
    color: #8cb6ff;
  }
  .ring-body {
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 10px 12px 12px;
  }
  .donut-box {
    position: relative;
    width: 132px;
    height: 132px;
    flex: none;
  }
  .donut {
    width: 132px;
    height: 132px;
    transform: rotate(-90deg);
  }
  .track {
    fill: none;
    stroke: var(--g3);
    stroke-width: 11;
  }
  .slice {
    fill: none;
    stroke-width: 11;
    transition: stroke-dasharray 0.25s, stroke-dashoffset 0.25s;
  }
  .donut-center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1px;
    pointer-events: none;
  }
  .dc-v {
    font-size: 15px;
    font-weight: 600;
    color: var(--g7);
    font-variant-numeric: tabular-nums;
  }
  .dc-k {
    font-size: 10.5px;
    color: var(--g5);
  }
  .legend {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    /* 圆环区限高：模型多时图例内部滚动 + 上下柔淡遮罩，不把整张卡撑到很长 */
    max-height: 212px;
    overflow-y: auto;
    overflow-x: hidden;
    padding-right: 2px;
    --fade-size: 24px;
  }
  .lg-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 28px;
    border-bottom: 1px solid var(--g2);
    font-size: 13px;
  }
  .lg-row:last-child {
    border-bottom: none;
  }
  .lg-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }
  .lg-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--g7);
  }
  .lg-pct {
    flex: none;
    width: 48px;
    text-align: right;
    font-size: 11.5px;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .lg-val {
    flex: none;
    width: 62px;
    text-align: right;
    color: var(--g7);
    font-variant-numeric: tabular-nums;
  }
  .lg-note {
    margin-top: 6px;
    font-size: 11px;
    color: var(--g5);
  }

  /* 价格设置：随剩余高度自适应滚动 + 上下柔淡遮罩；每个模型一行，价格编辑区可单独展开/收起 */
  .price-list-scroll {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    --fade-size: 28px;
  }
  .price-item {
    position: relative;
  }
  .price-summary-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
  }
  .picker {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }
  .picker .pk-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .picker .pk-caret {
    width: 14px;
    height: 14px;
    flex: none;
    color: var(--g5);
  }
  .price-mini {
    flex: none;
    max-width: 50%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--g5);
    font-variant-numeric: tabular-nums;
  }
  .price-toggle {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    flex: none;
    border: 0;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .price-toggle svg {
    width: 14px;
    height: 14px;
    transition: transform 0.15s;
  }
  .price-toggle.open svg {
    transform: rotate(90deg);
    color: var(--g7);
  }
  .trash {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    flex: none;
    border: 0;
    background: transparent;
    color: var(--tint-red-fg);
    cursor: pointer;
  }
  .trash svg {
    width: 15px;
    height: 15px;
  }
  .price-edit {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
    padding: 0 12px 10px;
  }
  .price-edit label {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 11.5px;
    color: var(--g5);
  }
  .price-edit input {
    width: 100%;
    box-sizing: border-box;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 6px;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: center;
    outline: none;
  }
  .price-edit input:focus {
    border-color: var(--g4);
  }
  /* 数字框不要原生上下箭头，保持与设计稿一致 */
  .price-edit input::-webkit-outer-spin-button,
  .price-edit input::-webkit-inner-spin-button {
    -webkit-appearance: none;
    margin: 0;
  }
  .price-edit input[type='number'] {
    -moz-appearance: textfield;
  }
  .price-empty {
    padding: 12px;
    text-align: center;
    font-size: 12px;
    color: var(--g5);
  }
  .save {
    height: 26px;
    padding: 0 12px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 7px;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }
  .save:hover {
    border-color: var(--g4);
  }
  .price-msg {
    font-size: 12px;
    padding: 0 2px;
  }
  .price-msg.ok {
    color: var(--tint-green-fg);
  }
  .price-msg.err {
    color: var(--tint-red-fg);
  }

  /* 渠道·模型选择菜单：沿用原玻璃浮层 */
  .pk-back {
    position: fixed;
    inset: 0;
    z-index: 70;
    background: transparent;
  }
  .pk-menu {
    box-sizing: border-box;
    position: fixed;
    z-index: 71;
    min-width: 200px;
    max-width: 320px;
    overflow-y: auto;
    background: var(--glass-float);
    border: 1px solid var(--g4);
    border-radius: 9px;
    padding: 4px;
    box-shadow: 0 10px 26px rgb(0 0 0 / 45%);
    overscroll-behavior: contain;
  }
  .pk-group {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    width: 100%;
    border: 0;
    background: transparent;
    text-align: left;
    padding: 6px 8px;
    border-radius: 6px;
    font-size: 13px;
    font-weight: 600;
    color: var(--g6);
    cursor: pointer;
  }
  .pk-group:hover {
    background: transparent;
    color: var(--g7);
  }
  .pk-group.cur {
    color: var(--g7);
  }
  .pk-group svg {
    width: 12px;
    height: 12px;
    flex: none;
    transition: transform 0.15s;
  }
  .pk-group svg.open {
    transform: rotate(90deg);
  }
  .pk-item {
    display: block;
    width: 100%;
    border: 0;
    background: transparent;
    text-align: left;
    padding: 5px 8px 5px 22px;
    border-radius: 6px;
    font-size: 13px;
    color: var(--g7);
    cursor: pointer;
  }
  .pk-item:hover {
    background: transparent;
  }
  .pk-item.on {
    color: var(--ref-fg);
    font-weight: 650;
  }
  .pk-sep {
    height: 1px;
    background: var(--g3);
    margin: 4px 2px;
  }
  .pk-manual {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px;
  }
  .pk-manual-k {
    flex: none;
    font-size: 11.5px;
    color: var(--g5);
  }
  .pk-manual input {
    flex: 1;
    min-width: 0;
    font: inherit;
    font-size: 12px;
    padding: 4px 6px;
    border: 1px solid var(--g4);
    border-radius: 5px;
    background: transparent;
    color: var(--g6);
    outline: none;
  }
</style>
