<script>
  // 记忆星图（2D 版）：项目 = 星座，会话 = 星点。
  // 数据/检索走 /api/memory/*；布局与绘制全在 2D canvas，坐标由 galaxy/atlas.js 决定。
  import { onMount, onDestroy, createEventDispatcher, tick } from 'svelte';
  import { apiGet, apiPost } from './lib/api';
  import { buildAtlas, mulberry32 } from './galaxy/atlas.js';

  const dispatch = createEventDispatcher();
  export let currentSessionId = '';

  const TAU = Math.PI * 2;
  const reduceMotion =
    typeof window !== 'undefined' && window.matchMedia
      ? window.matchMedia('(prefers-reduced-motion: reduce)').matches
      : false;

  // 纯黑夜空 + 蓝星（2026-12-04 用户）：背景不带色，只有星点发蓝白光晕
  const PAL = {
    core: '#e6f2ff',
    grid: 'rgba(200, 200, 200, 0.035)',
    lineAlpha: 0.3,
    vig: 'rgba(0, 0, 0, 0.62)',
    halo: 'rgba(0, 0, 0, 0)',
  };

  let hostEl;
  let uiCanvas;
  let ctx = null;

  let loading = true;
  let errMsg = '';
  let notice = '';
  let items = [];
  let autoEntries = [];
  let stats = null;
  // 自动记忆在星图里的星座名（与项目并列展示，但单独一组、排在项目列表下面）
  const AUTO_CLUSTER = '自动记忆';

  // 场景
  let clusters = [];
  let stars = [];
  let starById = new Map();
  let clusterByName = new Map();
  // 项目列表（不含自动记忆）+ 自动记忆单独一组（排在项目列表下面）
  let projClusters = [];
  let autoCluster = null;
  $: projClusters = clusters.filter((c) => c.name !== AUTO_CLUSTER);
  $: autoCluster = clusters.find((c) => c.name === AUTO_CLUSTER) || null;
  let bounds = { minX: 0, maxX: 0, minY: 0, maxY: 0 };
  let dust = [];
  let sprites = new Map();
  // 星点 sprite（2026-11-25 性能）：每个星点四层径向渐变 + 星芒在 30fps 下逐帧重建，
  // 会话一多（记忆库几百个会话）就把主线程和 GPU 都顶起来（本机 82 个会话实测
  // 渲染进程 ~7% + GPU ~10% 常驻）。星点外观不随时间变（只有透明度在呼吸），
  // 预渲染成小画布后每帧只 drawImage + globalAlpha，视觉一致、开销降到零头。
  let starSprites = new Map();

  // 视图
  let W = 0;
  let H = 0;
  let DPR = 1;
  let bgGrad = null;
  let haloGrad = null;
  let vigGrad = null;
  let grainPattern = null;
  const cam = { cx: 0, cy: 0, s: 1 };
  const camT = { cx: 0, cy: 0, s: 1 };
  let fitS = 1;
  let userMoved = false;
  let screenPos = new Map();
  let fitted = false;

  // 交互
  let hoverId = null;
  let selected = null;
  let dragging = false;
  let dragMoved = 0;
  let lastX = 0;
  let lastY = 0;

  // 检索
  let query = '';
  let searching = false;
  let searched = false;
  let results = [];
  let matchIds = null;
  let focusProj = null;
  let searchInfo = '';
  let searchNotice = '';

  let reindexing = false;
  let destroyed = false;
  let raf = 0;
  let lastDraw = 0;
  let lastFrameTs = 0;
  let dustBuckets = [];
  let dirty = true;

  function rgba(hex, a) {
    const h = hex.replace('#', '');
    const r = parseInt(h.slice(0, 2), 16);
    const g = parseInt(h.slice(2, 4), 16);
    const b = parseInt(h.slice(4, 6), 16);
    return `rgba(${r},${g},${b},${a})`;
  }

  function mixHex(a, b, t) {
    const pa = a.replace('#', '');
    const pb = b.replace('#', '');
    const mix = (i) =>
      Math.round(
        parseInt(pa.slice(i, i + 2), 16) + (parseInt(pb.slice(i, i + 2), 16) - parseInt(pa.slice(i, i + 2), 16)) * t,
      )
        .toString(16)
        .padStart(2, '0');
    return `#${mix(0)}${mix(2)}${mix(4)}`;
  }

  function clamp(v, lo, hi) {
    return Math.max(lo, Math.min(hi, v));
  }

  function relTime(iso) {
    if (!iso) return '';
    const t = Date.parse(iso);
    if (Number.isNaN(t)) return '';
    const m = Math.floor((Date.now() - t) / 60000);
    if (m < 1) return '刚刚';
    if (m < 60) return `${m} 分钟前`;
    const h = Math.floor(m / 60);
    if (h < 24) return `${h} 小时前`;
    const d = Math.floor(h / 24);
    if (d < 30) return `${d} 天前`;
    return new Date(t).toLocaleDateString();
  }

  function nodeById(id) {
    return starById.get(id) || null;
  }

  // —— 场景与视图 ——
  function rebuild() {
    const sc = buildAtlas(items);
    clusters = sc.clusters;
    stars = sc.stars;
    bounds = sc.bounds;
    starById = new Map(stars.map((s) => [s.id, s]));
    clusterByName = new Map(clusters.map((c) => [c.name, c]));
    for (const c of clusters) c.core = mixHex(PAL.core, c.color, 0.26);
    for (const s of stars) {
      const c = clusterByName.get(s.cluster);
      s.core = c ? c.core : PAL.core;
    }
    buildSprites();
    buildStarSprites();
    buildDust();
  }

  function buildSprites() {
    sprites = new Map();
    for (const c of clusters) {
      const cv = document.createElement('canvas');
      cv.width = 64;
      cv.height = 64;
      const g = cv.getContext('2d');
      const grad = g.createRadialGradient(32, 32, 0, 32, 32, 32);
      grad.addColorStop(0, rgba(c.color, 0.75));
      grad.addColorStop(0.28, rgba(c.color, 0.22));
      grad.addColorStop(1, rgba(c.color, 0));
      g.fillStyle = grad;
      g.fillRect(0, 0, 64, 64);
      sprites.set(c.color, cv);
    }
  }

  function buildDust() {
    const rnd = mulberry32(777);
    // 归一化屏幕空间视差星尘（[0,1)×[0,1) 平铺）：无论 0 个会话、1 个会话还是上千会话，
    // 无论窗口大小或缩放倍率，背景星点始终均匀铺满整块屏幕。
    const areaScale = Math.min(2.0, Math.max(1, ((W || 1440) * (H || 900)) / (1280 * 720)));
    const dotCount = Math.round(520 * areaScale);
    const sparkCount = Math.round(72 * areaScale);
    dust = [];
    dustBuckets = [
      { phase: 0, dots: [], sparks: [] },
      { phase: TAU / 3, dots: [], sparks: [] },
      { phase: (TAU * 2) / 3, dots: [], sparks: [] },
    ];
    for (let i = 0; i < dotCount; i++) {
      const p = {
        u: rnd(),
        v: rnd(),
        r: 0.55 + rnd() * 0.85,
        a: 0.14 + rnd() * 0.28,
        phase: rnd() * TAU,
      };
      dust.push(p);
      dustBuckets[i % 3].dots.push(p);
    }
    for (let i = 0; i < sparkCount; i++) {
      const p = {
        u: rnd(),
        v: rnd(),
        r: 1.0 + rnd() * 0.9,
        a: 0.42 + rnd() * 0.35,
        phase: rnd() * TAU,
        spark: true,
      };
      dust.push(p);
      dustBuckets[i % 3].sparks.push(p);
    }
  }

  // 纵深三层：近层大而暖、远层细而暗
  const tierScaleOf = (s) => (s.tier === 'near' ? 1.18 : s.tier === 'mid' ? 0.95 : 0.72);

  /// 把一颗星点的固定外观（宽晕/中晕/花芯/白热/星芒/远层失焦晕）画到任意 2D 上下文，
  /// 以 (0,0) 为圆心、按透明度 a 混合。主画布和 sprite 预渲染共用这一份，视觉不漂。
  function paintStar(g, s, r, a) {
    const wideR = r * 8.5;
    const gw = g.createRadialGradient(0, 0, 0, 0, 0, wideR);
    gw.addColorStop(0, rgba(s.color, 0.16 * a));
    gw.addColorStop(0.35, rgba(s.color, 0.06 * a));
    gw.addColorStop(1, rgba(s.color, 0));
    g.fillStyle = gw;
    g.beginPath();
    g.arc(0, 0, wideR, 0, TAU);
    g.fill();

    const gm = g.createRadialGradient(0, 0, 0, 0, 0, r * 3.1);
    gm.addColorStop(0, rgba(s.core, 0.42 * a));
    gm.addColorStop(0.55, rgba(s.core, 0.13 * a));
    gm.addColorStop(1, rgba(s.core, 0));
    g.fillStyle = gm;
    g.beginPath();
    g.arc(0, 0, r * 3.1, 0, TAU);
    g.fill();

    const gc = g.createRadialGradient(0, 0, 0, 0, 0, r * 1.35);
    gc.addColorStop(0, '#ffffff');
    gc.addColorStop(0.4, s.core);
    gc.addColorStop(1, rgba(s.core, 0));
    g.fillStyle = gc;
    g.beginPath();
    g.arc(0, 0, r * 1.35, 0, TAU);
    g.fill();
    if (r > 2.4) {
      g.fillStyle = `rgba(230,242,255,${0.85 * a})`;
      g.beginPath();
      g.arc(0, 0, r * 0.42, 0, TAU);
      g.fill();
    }

    if (s.spike) drawSpikes(g, 0, 0, r, a, s.spike, s.core);
    // 远层补一点失焦晕
    if (s.tier === 'far') {
      const gb = g.createRadialGradient(0, 0, 0, 0, 0, r * 1.9);
      gb.addColorStop(0, rgba(s.core, 0.1 * a));
      gb.addColorStop(1, rgba(s.core, 0));
      g.fillStyle = gb;
      g.beginPath();
      g.arc(0, 0, r * 1.9, 0, TAU);
      g.fill();
    }
  }

  /// 星点 sprite：按基础半径（不含 hover/选中放大）烘焙一次，绘制时整体缩放。
  function buildStarSprites() {
    starSprites = new Map();
    if (typeof document === 'undefined') return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    for (const s of stars) {
      const rBase = s.size * tierScaleOf(s);
      if (!(rBase > 0)) continue;
      // 星芒最长 10.5r，留 2px 余量
      const half = Math.ceil(rBase * 10.5 + 2);
      const side = half * 2;
      const cv = document.createElement('canvas');
      cv.width = Math.max(1, Math.ceil(side * dpr));
      cv.height = cv.width;
      const g = cv.getContext('2d');
      if (!g) continue;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.translate(half, half);
      paintStar(g, s, rBase, 1);
      starSprites.set(s.id, { cv, half, side, rBase });
    }
  }

  function buildGradients() {
    if (!ctx || !W || !H) return;
    bgGrad = ctx.createRadialGradient(W * 0.5, H * 0.42, 0, W * 0.5, H * 0.42, Math.max(W, H) * 0.78);
    bgGrad.addColorStop(0, '#080808');
    bgGrad.addColorStop(1, '#000000');
    haloGrad = ctx.createRadialGradient(W * 0.52, H * 0.06, 0, W * 0.52, H * 0.06, H * 0.95);
    haloGrad.addColorStop(0, PAL.halo);
    haloGrad.addColorStop(1, 'rgba(0,0,0,0)');
    vigGrad = ctx.createRadialGradient(W * 0.5, H * 0.5, Math.min(W, H) * 0.32, W * 0.5, H * 0.5, Math.max(W, H) * 0.76);
    vigGrad.addColorStop(0, 'rgba(0,0,0,0)');
    vigGrad.addColorStop(1, PAL.vig);
  }

  function buildGrain() {
    if (!ctx) return;
    const size = 128;
    const cv = document.createElement('canvas');
    cv.width = size;
    cv.height = size;
    const g = cv.getContext('2d');
    const img = g.createImageData(size, size);
    const rnd = mulberry32(2026);
    for (let i = 0; i < img.data.length; i += 4) {
      if (rnd() > 0.72) {
        img.data[i] = 255;
        img.data[i + 1] = 255;
        img.data[i + 2] = 255;
        img.data[i + 3] = Math.floor(4 + rnd() * 12);
      }
    }
    g.putImageData(img, 0, 0);
    grainPattern = ctx.createPattern(cv, 'repeat');
  }

  function w2s(x, y) {
    return { x: (x - cam.cx) * cam.s + W / 2, y: (y - cam.cy) * cam.s + H / 2 };
  }

  /** 可视区（扣掉顶栏、左栏、底部提示），返回 { left, top, aw, ah } */
  function viewportBox() {
    const narrow = W < 760;
    const left = narrow ? 20 : 224;
    const right = 20;
    const top = narrow ? 118 : 82;
    const bottom = 66;
    return { left, top, aw: Math.max(80, W - left - right), ah: Math.max(80, H - top - bottom) };
  }

  function fit() {
    if (!W || !stars.length) return;
    const { left, top, aw, ah } = viewportBox();
    const bw = Math.max(120, bounds.maxX - bounds.minX) + 120;
    const bh = Math.max(120, bounds.maxY - bounds.minY) + 120;
    const maxS = stars.length === 1 ? 1.15 : 4;
    fitS = clamp(Math.min(aw / bw, ah / bh), 0.06, maxS);
    camT.s = fitS;
    camT.cx = (bounds.minX + bounds.maxX) / 2 - (left + aw / 2 - W / 2) / fitS;
    camT.cy = (bounds.minY + bounds.maxY) / 2 - (top + ah / 2 - H / 2) / fitS;
    cam.cx = camT.cx;
    cam.cy = camT.cy;
    cam.s = camT.s;
    userMoved = false;
  }

  function fitToStars(list, factor = 1.6) {
    if (!W || !list.length) return;
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const s of list) {
      minX = Math.min(minX, s.x);
      maxX = Math.max(maxX, s.x);
      minY = Math.min(minY, s.y);
      maxY = Math.max(maxY, s.y);
    }
    const { left, top, aw, ah } = viewportBox();
    const bw = Math.max(160, maxX - minX);
    const bh = Math.max(160, maxY - minY);
    const s = clamp(Math.min(aw / (bw * factor), ah / (bh * factor)), fitS * 0.55, fitS * 6);
    camT.s = s;
    camT.cx = (minX + maxX) / 2 - (left + aw / 2 - W / 2) / s;
    camT.cy = (minY + maxY) / 2 - (top + ah / 2 - H / 2) / s;
    userMoved = true;
  }

  function resetView() {
    selected = null;
    fit();
  }

  function resize() {
    if (!hostEl || !uiCanvas) return;
    const r = hostEl.getBoundingClientRect();
    W = Math.max(320, r.width);
    H = Math.max(240, r.height);
    const prevDPR = DPR;
    DPR = Math.min(2, window.devicePixelRatio || 1);
    uiCanvas.width = Math.round(W * DPR);
    uiCanvas.height = Math.round(H * DPR);
    uiCanvas.style.width = `${W}px`;
    uiCanvas.style.height = `${H}px`;
    // 跨屏拖动（不同缩放比例的显示器）后 sprite 分辨率要跟着换，否则星点发糊
    if (prevDPR !== DPR && starSprites.size) buildStarSprites();
    buildGradients();
    buildDust();
    if (!fitted && stars.length) {
      fitted = true;
      fit();
    } else if (!userMoved) {
      fit();
    }
    // 改画布尺寸会清空内容：当场补一帧，避免尺寸变化后闪一下空屏
    if (ctx) drawFrame(performance.now());
  }

  // —— 数据 ——
  const MODE_LABEL = (m, model) =>
    m === 'external' ? `向量检索 · ${model}` : m === 'local' ? '本地检索（未配置嵌入渠道）' : '关键词检索';

  // 自动记忆条目 → 星点：一条一个星，title 就是条目正文。
  // updated_at 用首次记录日期（星点亮度按「多新」走）；count 放 hits（卡片展示用）。
  function toAutoItem(e) {
    return {
      id: e.id,
      title: e.text,
      project: AUTO_CLUSTER,
      workspace: '',
      created_at: e.date,
      updated_at: e.date,
      count: e.hits || 1,
      chars: (e.text || '').length,
      snippet: e.text,
      pinned: false,
      auto: true,
      section: e.section || '',
      src: e.src || '',
      hits: e.hits || 1,
      status: e.status || '',
    };
  }

  async function load(force = false) {
    loading = true;
    errMsg = '';
    try {
      const d = force ? await apiPost('/api/memory/library/reindex') : await apiGet('/api/memory/library');
      if (destroyed) return;
      autoEntries = (d.auto_memory && d.auto_memory.entries) || [];
      items = [...(d.items || []), ...autoEntries.map(toAutoItem)];
      stats = d.stats || null;
      notice = d.notice || '';
      rebuild();
      await tick();
      if (destroyed) return;
      resize();
      resetView();
    } catch (e) {
      errMsg = `记忆库加载失败：${e}`;
    } finally {
      loading = false;
    }
  }

  async function doSearch() {
    const q = query.trim();
    if (!q) {
      clearSearch();
      return;
    }
    searching = true;
    searchNotice = '';
    try {
      const d = await apiPost('/api/memory/search', { query: q, top_k: 60 });
      if (destroyed) return;
      results = d.results || [];
      searchNotice = d.notice || '';
      matchIds = new Set(results.map((x) => x.id));
      focusProj = null;
      searched = true;
      selected = null;
      const label = MODE_LABEL(d.mode, d.model);
      searchInfo = `${results.length} 个星点 · ${label}`;
      if (d.mode === 'local') searchNotice = '设置 → 功能桥接 → 向量嵌入，可开启真语义检索';
      const pts = results.map((x) => nodeById(x.id)).filter(Boolean);
      if (pts.length) fitToStars(pts, 1.55);
      if (!results.length) searchInfo = `没有匹配「${q}」的会话 · ${label}`;
    } catch (e) {
      searchInfo = `检索失败：${e}`;
    } finally {
      searching = false;
    }
  }

  async function doSimilar() {
    if (!selected) return;
    const src = selected;
    searching = true;
    searchNotice = '';
    query = '';
    focusProj = null;
    try {
      const d = await apiPost('/api/memory/search', { like: src.id, top_k: 24 });
      if (destroyed) return;
      results = d.results || [];
      matchIds = new Set(results.map((x) => x.id));
      matchIds.add(src.id);
      searched = true;
      searchInfo = `与「${src.title}」相似的会话 · ${results.length} 个`;
      const pts = [...results.map((x) => nodeById(x.id)).filter(Boolean), src];
      if (pts.length > 1) fitToStars(pts, 1.55);
      if (!results.length) searchInfo = `没有找到与「${src.title}」相近的会话`;
    } catch (e) {
      searchInfo = `相似检索失败：${e}`;
    } finally {
      searching = false;
    }
  }

  function clearSearch() {
    query = '';
    searched = false;
    results = [];
    matchIds = null;
    focusProj = null;
    searchInfo = '';
    searchNotice = '';
    selected = null;
    resetView();
  }

  function focusProject(c) {
    matchIds = new Set(c.stars.map((s) => s.id));
    focusProj = c.name;
    searched = false;
    results = [];
    selected = null;
    searchInfo = c.name === AUTO_CLUSTER ? `${c.name} · ${c.count} 条` : `${c.name} · ${c.count} 个会话`;
    fitToStars(c.stars, 1.5);
  }

  function pickProject(c) {
    if (focusProj === c.name) clearSearch();
    else focusProject(c);
  }

  function focusResult(hit) {
    const s = nodeById(hit.id);
    if (!s) return;
    camT.cx = s.x;
    camT.cy = s.y;
    camT.s = Math.max(camT.s, fitS * 2.1);
    selected = s;
    hoverId = null;
  }

  function openNode(s) {
    dispatch('open', s.id);
  }

  // —— 亮度 ——
  function clusterAlpha(c) {
    let a = 1;
    if (focusProj && c.name !== focusProj) a *= 0.16;
    if (matchIds && !c.stars.some((s) => matchIds.has(s.id))) a *= 0.16;
    return a;
  }

  function starAlpha(s) {
    let a = s.bright;
    if (focusProj && s.cluster !== focusProj) a *= 0.14;
    if (matchIds) a *= matchIds.has(s.id) ? 1 : 0.14;
    return a;
  }

  // 羽化星芒：沿 0/90°（六芒再加 45/135°）画细长线性渐变，两端渐隐——不是硬线，
  // 当年去掉十字星芒是因为和星座连线打架；现在每项目只 1~2 颗、带渐变，读得出层次。
  function drawSpikes(g, x, y, r, a, level, tint) {
    const strong = level === 3;
    const thin = level === 1;
    const len = r * (strong ? 10.5 : 9.5) * (thin ? 0.78 : 1);
    const w = r * (strong ? 0.17 : 0.16) * (thin ? 0.72 : 1);
    const angs = strong ? [0, Math.PI / 2, Math.PI / 4, -Math.PI / 4] : [0, Math.PI / 2];
    const al = strong ? 0.9 : thin ? 0.5 : 0.7;
    for (const ang of angs) {
      const L = ang === Math.PI / 4 || ang === -Math.PI / 4 ? len * 0.62 : len;
      g.save();
      g.translate(x, y);
      g.rotate(ang);
      const lg = g.createLinearGradient(-L, 0, L, 0);
      lg.addColorStop(0, rgba(tint, 0));
      lg.addColorStop(0.38, rgba('#cfe4ff', al * 0.5 * a));
      lg.addColorStop(0.5, rgba('#ffffff', al * 0.85 * a));
      lg.addColorStop(0.62, rgba('#cfe4ff', al * 0.5 * a));
      lg.addColorStop(1, rgba(tint, 0));
      g.fillStyle = lg;
      g.fillRect(-L, -w, L * 2, w * 2);
      g.restore();
    }
    if (!thin) {
      g.strokeStyle = rgba('#b8d4ff', (strong ? 0.24 : 0.18) * a);
      g.lineWidth = 0.7;
      g.beginPath();
      g.arc(x, y, r * 2.1, 0, TAU);
      g.stroke();
    }
    if (strong) {
      const gb = g.createRadialGradient(x, y, 0, x, y, r * 6);
      gb.addColorStop(0, rgba('#8fb8ff', 0.1 * a));
      gb.addColorStop(1, rgba('#8fb8ff', 0));
      g.fillStyle = gb;
      g.beginPath();
      g.arc(x, y, r * 6, 0, TAU);
      g.fill();
    }
  }

  // —— 绘制 ——
  function drawFrame(now) {
    const t = reduceMotion ? 0 : now / 1000;
    ctx.setTransform(DPR, 0, 0, DPR, 0, 0);
    ctx.clearRect(0, 0, W, H);
    ctx.fillStyle = bgGrad;
    ctx.fillRect(0, 0, W, H);
    ctx.fillStyle = haloGrad;
    ctx.fillRect(0, 0, W, H);

    // 每个项目一团极淡的环境光，复用预渲染 sprites 画布，不再每帧新建径向渐变
    for (const c of clusters) {
      const ca = clusterAlpha(c);
      if (ca < 0.06) continue;
      const p = w2s(c.cx ?? c.x, c.cy ?? c.y);
      const rad = c.span * 0.95 * cam.s;
      if (rad < 24) continue;
      const sp = sprites.get(c.color);
      if (sp) {
        ctx.globalAlpha = 0.09 * ca;
        ctx.drawImage(sp, p.x - rad, p.y - rad, rad * 2, rad * 2);
        ctx.globalAlpha = 1;
      }
    }

    // 坐标环：以场景中心为极点，随星图平移缩放
    const ox = (bounds.minX + bounds.maxX) / 2;
    const oy = (bounds.minY + bounds.maxY) / 2;
    const o = w2s(ox, oy);
    ctx.strokeStyle = PAL.grid;
    ctx.lineWidth = 0.7;
    for (const r of [180, 360, 540, 720, 900, 1080, 1260, 1440]) {
      ctx.beginPath();
      ctx.arc(o.x, o.y, r * cam.s, 0, TAU);
      ctx.stroke();
    }
    for (let a = 0; a < 16; a++) {
      const ang = (a / 16) * TAU;
      ctx.beginPath();
      ctx.moveTo(o.x + Math.cos(ang) * 80 * cam.s, o.y + Math.sin(ang) * 80 * cam.s);
      ctx.lineTo(o.x + Math.cos(ang) * 1480 * cam.s, o.y + Math.sin(ang) * 1480 * cam.s);
      ctx.stroke();
    }

    if (grainPattern) {
      ctx.fillStyle = grainPattern;
      ctx.fillRect(0, 0, W, H);
    }

    // 背景细星：归一化屏幕空间视差平铺，分 3 桶批量绘制（始终铺满整块屏幕）
    const wrap = (v, m) => ((v % m) + m) % m;
    const pxOff = -cam.cx * cam.s * 0.08;
    const pyOff = -cam.cy * cam.s * 0.08;
    for (const b of dustBuckets) {
      const tw = reduceMotion ? 1 : 0.75 + 0.25 * Math.sin(t * 0.5 + b.phase);
      if (b.dots.length) {
        ctx.fillStyle = `rgba(200,220,255,${0.26 * tw})`;
        ctx.beginPath();
        for (const d of b.dots) {
          const x = wrap(d.u * W + pxOff, W);
          const y = wrap(d.v * H + pyOff, H);
          ctx.moveTo(x + d.r, y);
          ctx.arc(x, y, d.r, 0, TAU);
        }
        ctx.fill();
      }
      if (b.sparks.length) {
        ctx.fillStyle = `rgba(150,190,255,${0.10 * tw})`;
        ctx.beginPath();
        for (const d of b.sparks) {
          const x = wrap(d.u * W + pxOff, W);
          const y = wrap(d.v * H + pyOff, H);
          const hr = d.r * 2.8;
          ctx.moveTo(x + hr, y);
          ctx.arc(x, y, hr, 0, TAU);
        }
        ctx.fill();
        ctx.fillStyle = `rgba(200,220,255,${0.60 * tw})`;
        ctx.beginPath();
        for (const d of b.sparks) {
          const x = wrap(d.u * W + pxOff, W);
          const y = wrap(d.v * H + pyOff, H);
          ctx.moveTo(x + d.r, y);
          ctx.arc(x, y, d.r, 0, TAU);
        }
        ctx.fill();
      }
    }

    // 星座连线（按缩放分档：总览只连最重要的十几颗，放大后逐级补齐）
    const ratio = fitS ? cam.s / fitS : 1;
    const budget = ratio < 1.4 ? 14 : ratio < 2.0 ? 30 : 1e9;
    screenPos.clear();
    for (const c of clusters) {
      const ca = clusterAlpha(c);
      const edges = budget <= 14 ? c.topEdges : budget <= 30 ? c.midEdges : c.edges;
      const glow = 0.1 * ca;
      if (ca > 0.12 && glow > 0.004) {
        ctx.strokeStyle = rgba(c.color, glow);
        ctx.lineWidth = 4;
        ctx.beginPath();
        for (const e of edges) {
          const a = w2s(e[0].x, e[0].y);
          const b = w2s(e[1].x, e[1].y);
          ctx.moveTo(a.x, a.y);
          ctx.lineTo(b.x, b.y);
        }
        ctx.stroke();
      }
      if (ca > 0.12) {
        ctx.strokeStyle = rgba(c.color, PAL.lineAlpha * ca);
        ctx.lineWidth = 0.9;
        ctx.beginPath();
        for (const e of edges) {
          const a = w2s(e[0].x, e[0].y);
          const b = w2s(e[1].x, e[1].y);
          ctx.moveTo(a.x, a.y);
          ctx.lineTo(b.x, b.y);
        }
        ctx.stroke();
      }
    }

    // 星点：星等之外的会话只留一点淡尘，放大后才点亮
    for (const s of stars) {
      const p = w2s(s.x, s.y);
      if (p.x < -40 || p.x > W + 40 || p.y < -40 || p.y > H + 40) continue;
      let a = starAlpha(s);
      if (a < 0.02) continue;
      const hot =
        (matchIds && matchIds.has(s.id)) ||
        selected?.id === s.id ||
        hoverId === s.id ||
        s.id === currentSessionId;
      if (!(s.rank < budget) && !hot) {
        ctx.fillStyle = `rgba(200,220,255,${0.07 * a})`;
        ctx.beginPath();
        ctx.arc(p.x, p.y, 0.8, 0, TAU);
        ctx.fill();
        continue;
      }
      const tw = reduceMotion ? 1 : 0.86 + 0.14 * Math.sin(t * 0.9 + s.phase);
      a *= tw;
      const isHover = hoverId === s.id;
      const isSel = selected?.id === s.id;
      // 纵深三层：近层大而暖、远层细而暗
      const tierScale = tierScaleOf(s);
      const tierAlpha = s.tier === 'far' ? 0.64 : 1;
      a *= tierAlpha;
      const r = s.size * tierScale * (isHover ? 1.45 : 1) * (isSel ? 1.2 : 1);
      screenPos.set(s.id, { x: p.x, y: p.y, r });

      // 预渲染 sprite + 透明度呼吸：每帧只 drawImage，不再逐星重建径向渐变
      const sp = starSprites.get(s.id);
      if (sp) {
        const k = r / sp.rBase;
        ctx.globalAlpha = a;
        ctx.drawImage(sp.cv, p.x - sp.half * k, p.y - sp.half * k, sp.side * k, sp.side * k);
        ctx.globalAlpha = 1;
      } else {
        // 兜底（sprite 还没烘好）：直接画，行为与改版前一致
        ctx.save();
        ctx.translate(p.x, p.y);
        paintStar(ctx, s, r, a);
        ctx.restore();
      }

      if (isSel) {
        ctx.strokeStyle = rgba(s.color, 0.55);
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.arc(p.x, p.y, r + 7, 0, TAU);
        ctx.stroke();
        ctx.strokeStyle = rgba(s.color, 0.18);
        ctx.beginPath();
        ctx.arc(p.x, p.y, r + 11, 0, TAU);
        ctx.stroke();
      } else if (s.id === currentSessionId) {
        ctx.strokeStyle = rgba(s.color, 0.3);
        ctx.lineWidth = 0.9;
        ctx.beginPath();
        ctx.arc(p.x, p.y, r + 4, 0, TAU);
        ctx.stroke();
      }
    }

    // 暗角
    ctx.fillStyle = vigGrad;
    ctx.fillRect(0, 0, W, H);

  }

  function draw(now) {
    raf = requestAnimationFrame(draw);
    if (!now || !ctx) return;
    // 交互/镜头动画期间跟随原生 rAF（60/120Hz+ 全速丝滑）；
    // 真正完全静止时降到 12fps，星点呼吸是慢正弦看不出差别，常驻省电。
    const animCam =
      Math.abs(camT.cx - cam.cx) > 0.02 ||
      Math.abs(camT.cy - cam.cy) > 0.02 ||
      Math.abs(camT.s - cam.s) > 0.0004;
    const interactive = dragging || animCam || dirty;
    if (!interactive && now - lastDraw < 1000 / 12) return;
    const dt = lastFrameTs ? clamp((now - lastFrameTs) / 1000, 0.001, 0.05) : 1 / 60;
    lastFrameTs = now;
    lastDraw = now;
    dirty = false;
    if (animCam) {
      const k = 1 - Math.exp(-12 * dt);
      cam.cx += (camT.cx - cam.cx) * k;
      cam.cy += (camT.cy - cam.cy) * k;
      cam.s += (camT.s - cam.s) * k;
      if (Math.abs(camT.cx - cam.cx) < 0.02) cam.cx = camT.cx;
      if (Math.abs(camT.cy - cam.cy) < 0.02) cam.cy = camT.cy;
      if (Math.abs(camT.s - cam.s) < 0.0004) cam.s = camT.s;
    }
    drawFrame(now);
  }

  // —— 指针 ——
  function hitTest(clientX, clientY) {
    const rect = uiCanvas.getBoundingClientRect();
    const mx = clientX - rect.left;
    const my = clientY - rect.top;
    let best = null;
    let bestD = Infinity;
    for (const s of stars) {
      const p = screenPos.get(s.id);
      if (!p) continue;
      if (starAlpha(s) < 0.05) continue;
      const d = Math.hypot(p.x - mx, p.y - my);
      const lim = Math.max(12, p.r * 2.4);
      if (d < lim && d < bestD) {
        bestD = d;
        best = s;
      }
    }
    return best;
  }

  function pointerDown(e) {
    dragging = true;
    dragMoved = 0;
    lastX = e.clientX;
    lastY = e.clientY;
    uiCanvas.setPointerCapture?.(e.pointerId);
  }

  function pointerMove(e) {
    if (dragging) {
      const dx = e.clientX - lastX;
      const dy = e.clientY - lastY;
      lastX = e.clientX;
      lastY = e.clientY;
      dragMoved += Math.abs(dx) + Math.abs(dy);
      cam.cx -= dx / cam.s;
      cam.cy -= dy / cam.s;
      camT.cx = cam.cx;
      camT.cy = cam.cy;
      userMoved = true;
      hoverId = null;
      return;
    }
    const s = hitTest(e.clientX, e.clientY);
    const nextHover = s ? s.id : null;
    if (nextHover !== hoverId) {
      hoverId = nextHover;
      dirty = true;
    }
  }

  function pointerUp(e) {
    if (!dragging) return;
    dragging = false;
    uiCanvas.releasePointerCapture?.(e.pointerId);
    if (dragMoved < 6) {
      const s = hitTest(e.clientX, e.clientY);
      selected = s || null;
      dirty = true;
    }
  }

  function wheel(e) {
    e.preventDefault();
    const rect = uiCanvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const wx = camT.cx + (mx - W / 2) / camT.s;
    const wy = camT.cy + (my - H / 2) / camT.s;
    const next = clamp(camT.s * Math.exp(-e.deltaY * 0.0015), fitS * 0.45, fitS * 6);
    camT.s = next;
    camT.cx = wx - (mx - W / 2) / next;
    camT.cy = wy - (my - H / 2) / next;
    userMoved = true;
  }

  function onKey(e) {
    if (e.key === 'Escape') {
      if (selected) selected = null;
      else if (searched) clearSearch();
      else dispatch('close');
    }
  }

  $: modeLabel = stats
    ? (stats.mode === 'external' ? `嵌入 ${stats.model}` : '本地向量') +
      ` · 已索引 ${stats.indexed}/${stats.sessions}` +
      (stats.pending > 0 ? `（${stats.pending} 条待索引）` : '')
    : '';

  $: statusText = searchInfo || modeLabel;

  onMount(() => {
    ctx = uiCanvas.getContext('2d');
    buildGrain();
    resize();
    load();
    const onResize = () => resize();
    window.addEventListener('resize', onResize);
    raf = requestAnimationFrame(draw);
    return () => {
      window.removeEventListener('resize', onResize);
      cancelAnimationFrame(raf);
      destroyed = true;
    };
  });

  onDestroy(() => {
    destroyed = true;
    cancelAnimationFrame(raf);
  });
</script>

<svelte:window on:keydown={onKey} />

<div class="galaxy" bind:this={hostEl}>
  <canvas
    class="gx-canvas"
    class:hover={!!hoverId}
    bind:this={uiCanvas}
    on:pointerdown={pointerDown}
    on:pointermove={pointerMove}
    on:pointerup={pointerUp}
    on:pointerleave={() => (hoverId = null)}
    on:contextmenu|preventDefault={() => {}}
    on:wheel={wheel}
    on:dblclick={resetView}
    aria-label="记忆星图：每个项目是一组星座，每个会话是一颗星"
  ></canvas>

  <header class="gx-head">
    <div class="gx-title">
      <span class="gx-mark" aria-hidden="true"></span>
      <b>记忆库</b>
      <span class="gx-sub">{stats ? `${stats.sessions} 个会话 · ${stats.projects} 个项目` : ''}{autoEntries.length ? ` · ${autoEntries.length} 条自动记忆` : ''}</span>
    </div>
    <div class="gx-search">
      <input
        bind:value={query}
        on:keydown={(e) => e.key === 'Enter' && doSearch()}
        spellcheck="false"
      />
      <button class="gx-btn gx-search-btn" on:click={doSearch} disabled={searching} title={searching ? '检索中…' : '搜索'} aria-label="搜索">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-3.6-3.6" />
        </svg>
      </button>
      {#if searched}
        <button class="gx-btn ghost" on:click={clearSearch}>清除</button>
      {/if}
    </div>
    <div class="gx-tools">
      <button
        class="gx-btn"
        on:click={() => {
          reindexing = true;
          load(true).finally(() => (reindexing = false));
        }}
        disabled={reindexing}
      >
        {reindexing ? '重建中…' : '重新索引'}
      </button>
      <button class="gx-btn ghost" on:click={() => dispatch('close')} title="关闭（Esc）">✕</button>
    </div>
  </header>

  {#if projClusters.length || autoCluster}
    <aside class="gx-rail" aria-label="项目列表">
      <div class="gx-rail-head">
        <span>{projClusters.length ? '项目' : '记忆'}</span>
        {#if matchIds}
          <button class="gx-mini" on:click={clearSearch}>显示全部</button>
        {/if}
      </div>
      <div class="gx-rail-list">
        {#each projClusters as c (c.name)}
          <button class="gx-proj" class:on={focusProj === c.name} on:click={() => pickProject(c)} title={`只看「${c.name}」的会话`}>
            <span class="gx-dot" style="background:{c.color};box-shadow:0 0 8px {c.color}"></span>
            <span class="gx-proj-name">{c.name}</span>
            <span class="gx-count">{c.count}</span>
          </button>
        {/each}
        {#if autoCluster}
          {#if projClusters.length}<div class="gx-rail-sep"></div>{/if}
          <button
            class="gx-proj gx-auto"
            class:on={focusProj === autoCluster.name}
            on:click={() => pickProject(autoCluster)}
            title={`只看自动记忆（${autoCluster.count} 条，一条一个星点）`}
          >
            <span class="gx-dot" style="background:{autoCluster.color};box-shadow:0 0 8px {autoCluster.color}"></span>
            <span class="gx-proj-name">自动记忆</span>
            <span class="gx-count">{autoCluster.count}</span>
          </button>
        {/if}
      </div>
    </aside>
  {/if}

  <div class="gx-status" class:warn={!!notice}>
    {statusText}{#if notice}<span class="gx-warn"> · {notice}</span>{/if}
  </div>

  <div class="gx-hint">拖动平移 · 滚轮放大看更多星 · 双击复位 · 点星看详情</div>

  <div class="gx-side">
    {#if searched}
      <aside class="gx-results">
        <div class="gx-results-head">
          检索结果 <b>{results.length}</b>
          <span class="flex-sp"></span>
          <button class="gx-mini" on:click={clearSearch}>显示全部</button>
        </div>
        <div class="gx-results-body">
          {#each results as r, i (r.id)}
            {@const n = nodeById(r.id)}
            <button class="gx-hit" class:active={selected?.id === r.id} on:click={() => focusResult(r)} on:dblclick={() => n && openNode(n)}>
              <span class="gx-rank">{i + 1}</span>
              <span class="gx-hit-main">
                <span class="gx-hit-top">
                  <span class="gx-hit-title">{n ? n.title : r.id}</span>
                  <span class="gx-score" title={`综合 ${r.score.toFixed(2)} · 向量 ${r.vector.toFixed(2)} · 词元 ${r.lexical.toFixed(2)}`}>{Math.round(r.score * 100)}</span>
                </span>
                {#if n}
                  <span class="gx-hit-meta">
                    <span class="gx-hit-ws">{n.project}</span>
                    <span class="gx-hit-sep">·</span>
                    <span>{relTime(n.updated_at)}</span>
                    {#if n.count}<span class="gx-hit-sep">·</span><span>{n.count} 条消息</span>{/if}
                  </span>
                {/if}
                {#if r.snippet && (!n || r.snippet.trim() !== String(n.title || '').trim())}
                  <span class="gx-hit-snip">{r.snippet}</span>
                {/if}
              </span>
            </button>
          {:else}
            <div class="gx-empty">没有匹配的会话</div>
          {/each}
        </div>
      </aside>
    {/if}

    {#if selected}
      <aside class="gx-card">
        <div class="gx-card-title">{selected.title}</div>
        {#if selected.auto}
          <div class="gx-kv">
            <div class="gx-kv-row"><span class="gx-kv-k">分区</span><span class="gx-kv-v">{selected.section}</span></div>
            {#if selected.src}<div class="gx-kv-row"><span class="gx-kv-k">来源</span><span class="gx-kv-v">{selected.src}</span></div>{/if}
            {#if selected.date}<div class="gx-kv-row"><span class="gx-kv-k">日期</span><span class="gx-kv-v">{selected.date}</span></div>{/if}
            <div class="gx-kv-row"><span class="gx-kv-k">命中</span><span class="gx-kv-v">{selected.hits} 次</span></div>
            {#if selected.status}<div class="gx-kv-row"><span class="gx-kv-k">状态</span><span class="gx-kv-v">{selected.status}</span></div>{/if}
          </div>
          <div class="gx-card-actions">
            <button class="gx-btn ghost" on:click={() => (selected = null)}>关闭</button>
          </div>
        {:else}
          <div class="gx-kv">
            <div class="gx-kv-row"><span class="gx-kv-k">工作区</span><span class="gx-kv-v">{selected.project}</span></div>
            <div class="gx-kv-row"><span class="gx-kv-k">更新时间</span><span class="gx-kv-v">{relTime(selected.updated_at)}</span></div>
            <div class="gx-kv-row"><span class="gx-kv-k">消息数</span><span class="gx-kv-v">{selected.count} 条</span></div>
            {#if selected.archived}<div class="gx-kv-row"><span class="gx-kv-k">状态</span><span class="gx-kv-v">已归档</span></div>{/if}
          </div>
          {#if selected.snippet && selected.snippet.trim() !== selected.title.trim()}
            <div class="gx-card-sec">摘要</div>
            <div class="gx-card-snip">{selected.snippet}</div>
          {:else if !selected.snippet}
            <div class="gx-card-sec">摘要</div>
            <div class="gx-card-snip gx-card-snip-empty">（这条会话还没有摘要）</div>
          {/if}
          <div class="gx-card-actions">
            <button class="gx-btn primary" on:click={() => openNode(selected)}>打开会话</button>
            <button class="gx-btn" on:click={doSimilar} disabled={searching} title="用向量找和这条会话相近的记忆">相似会话</button>
            <button class="gx-btn ghost" on:click={() => (selected = null)}>关闭</button>
          </div>
        {/if}
      </aside>
    {/if}
  </div>


  {#if loading}
    <div class="gx-center">正在铺开星图…</div>
  {:else if errMsg}
    <div class="gx-center err">{errMsg}</div>
  {:else if !items.length}
    <div class="gx-center">还没有会话记录，去聊一句，它会成为星图里的一颗星</div>
  {/if}
</div>

<style>
  /* 记忆星图恒为纯黑夜空 + 蓝星（不随主题切换） */
  .galaxy {
    --gx-ink: #e6ecf5;
    --gx-dim: #9aa8b8;
    --gx-faint: #6f7b8a;
    --gx-line: rgba(200, 220, 255, 0.1);
    --gx-line-strong: rgba(200, 220, 255, 0.2);
    --gx-panel: rgba(12, 12, 12, 0.75);
    --gx-panel-solid: #121212;
    --gx-accent: #7aa6ff;
    --gx-accent-soft: rgba(122, 166, 255, 0.14);
    --gx-accent-line: rgba(122, 166, 255, 0.36);
    --divider-solid: rgba(255, 255, 255, 0.11);
    --divider-fade: linear-gradient(90deg, transparent 0%, rgba(255, 255, 255, 0.11) 22%, rgba(255, 255, 255, 0.11) 78%, transparent 100%);
    position: fixed;
    inset: 0;
    z-index: 300;
    background: #000000;
    overflow: hidden;
    user-select: none;
    -webkit-user-select: none;
    color: var(--gx-ink);
  }
  .gx-canvas {
    position: absolute;
    inset: 0;
    display: block;
    cursor: grab;
    touch-action: none;
  }
  .gx-canvas.hover {
    cursor: pointer;
  }
  .gx-canvas:active {
    cursor: grabbing;
  }
  .flex-sp {
    flex: 1;
  }

  .gx-head {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 64px;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 18px;
    /* 2026-12-08 用户：顶栏不铺深色渐变，星图直接透上来 */
    background: transparent;
    z-index: 4;
  }
  .gx-title {
    display: flex;
    align-items: center;
    gap: 9px;
    color: var(--gx-ink);
    font-size: 14.5px;
    letter-spacing: 0.06em;
    white-space: nowrap;
  }
  .gx-title b {
    font-weight: 500;
  }
  .gx-mark {
    width: 15px;
    height: 15px;
    border-radius: 50%;
    border: 1px solid var(--gx-accent-line);
    position: relative;
    flex: none;
  }
  .gx-mark::after {
    content: '';
    position: absolute;
    inset: 4px;
    border-radius: 50%;
    background: var(--gx-accent);
    box-shadow: 0 0 9px var(--gx-accent);
  }
  .gx-sub {
    color: var(--gx-faint);
    font-size: 11px;
    letter-spacing: 0;
  }
  .gx-search {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 1 380px;
    min-width: 0;
  }
  .gx-search input {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding: 0 10px;
    /* 2026-12-08 用户：输入框/按钮去实底，只留描边（星图背景透出） */
    background: transparent;
    border: 1px solid var(--gx-line);
    border-radius: 8px;
    color: var(--gx-ink);
    font-family: inherit;
    font-size: 12.5px;
    outline: none;
    transition: border-color 0.15s;
  }
  .gx-search input::placeholder {
    color: var(--gx-faint);
  }
  .gx-search input:focus {
    border-color: var(--gx-accent-line);
  }
  .gx-tools {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }
  .gx-btn.gx-search-btn {
    /* 2026-12-08 用户：搜索按钮改方框放大镜图标（与输入框同高，纯图标） */
    flex: none;
    width: 30px;
    height: 30px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 8px;
  }
  .gx-btn {
    height: 28px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid var(--gx-line);
    background: transparent;
    color: var(--gx-dim);
    font-family: inherit;
    font-size: 12px;
    cursor: pointer;
    transition: color 0.15s, border-color 0.15s;
  }
  .gx-btn:hover:not(:disabled) {
    color: var(--gx-ink);
    border-color: var(--gx-line-strong);
  }
  .gx-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .gx-btn.ghost {
    background: transparent;
    border-color: transparent;
  }
  .gx-btn.ghost:hover {
    background: transparent;
  }
  .gx-btn.primary {
    /* 文字高亮口径：蓝字 + 浅蓝描边，不铺底（同应用内选中态） */
    background: transparent;
    border-color: var(--gx-accent-line);
    color: var(--gx-accent);
  }

  .gx-rail {
    position: absolute;
    left: 18px;
    top: 80px;
    width: 194px;
    max-height: calc(100% - 160px);
    display: flex;
    flex-direction: column;
    padding: 10px 8px;
    border-radius: 12px;
    /* 2026-12-08 用户：面板不铺深色底，只留描边；背景模糊按用户要求归零 */
    background: transparent;
    border: 1px solid var(--gx-line);
    z-index: 3;
  }
  .gx-rail-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 8px 6px;
    font-size: 10px;
    letter-spacing: 0.18em;
    color: var(--gx-faint);
  }
  .gx-mini {
    background: transparent;
    border: 1px solid var(--gx-line);
    border-radius: 7px;
    color: var(--gx-dim);
    font-family: inherit;
    font-size: 11px;
    line-height: 1.35;
    letter-spacing: 0;
    cursor: pointer;
    padding: 2px 8px;
    margin-left: auto;
  }
  .gx-mini:hover {
    color: var(--gx-ink);
  }
  .gx-rail-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: auto;
  }
  /* 项目列表与「自动记忆」之间的分隔：一条极淡的线，不抢视觉 */
  .gx-rail-sep {
    height: 1px;
    margin: 6px 8px;
    background: var(--gx-line);
  }
  .gx-proj {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 30px;
    padding: 0 8px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--gx-dim);
    font-family: inherit;
    font-size: 12.5px;
    text-align: left;
    cursor: pointer;
  }
  .gx-proj:hover {
    background: transparent;
    color: var(--gx-ink);
  }
  .gx-proj.on {
    background: transparent;
    color: var(--gx-accent);
    font-weight: 600;
  }
  .gx-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
  }
  .gx-proj-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .gx-count {
    font-size: 11px;
    color: var(--gx-faint);
    font-variant-numeric: tabular-nums;
  }

  .gx-status {
    position: absolute;
    left: 18px;
    bottom: 16px;
    max-width: min(560px, 50vw);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11.5px;
    color: var(--gx-faint);
    z-index: 3;
  }
  .gx-status.warn {
    color: #e6c84a;
  }
  .gx-warn {
    color: #e6c84a;
  }
  .gx-hint {
    position: absolute;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    font-size: 11px;
    color: var(--gx-faint);
    white-space: nowrap;
    z-index: 3;
  }

  .gx-side {
    position: absolute;
    right: 18px;
    top: 80px;
    width: min(340px, 32vw);
    max-height: calc(100% - 150px);
    display: flex;
    flex-direction: column;
    gap: 10px;
    pointer-events: none;
    z-index: 3;
  }
  .gx-results,
  .gx-card {
    pointer-events: auto;
    background: transparent;
    border: 1px solid var(--gx-line);
    border-radius: 14px;
    /* 2026-12-08 用户：卡片背景模糊归零 */
    box-shadow: 0 18px 50px rgba(0, 0, 0, 0.35);
    min-height: 0;
  }
  .gx-results {
    flex: 1;
    max-height: min(64vh, 620px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .gx-results-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 11px 13px;
    color: var(--gx-dim);
    font-size: 12px;
    border-bottom: 1px solid var(--gx-line);
  }
  .gx-results-head b {
    color: var(--gx-accent);
    font-weight: 500;
  }
  .gx-results-body {
    overflow: auto;
    /* 2026-12-08 用户：条目不再各自套圆角框，改成整列行式清单（分隔线在条目内做内缩） */
    padding: 2px 0;
  }
  .gx-empty {
    padding: 16px 10px;
    text-align: center;
    font-size: 12px;
    color: var(--gx-faint);
  }
  .gx-hit {
    position: relative;
    display: flex;
    gap: 9px;
    width: 100%;
    padding: 10px 13px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  .gx-hit + .gx-hit::before {
    content: '';
    position: absolute;
    left: 13px;
    right: 13px;
    top: 0;
    height: 1px;
    background: var(--gx-line);
  }
  .gx-hit:hover,
  .gx-hit.active {
    background: transparent;
  }
  .gx-hit.active .gx-hit-title,
  .gx-hit.active .gx-rank,
  .gx-hit.active .gx-score {
    color: var(--gx-accent);
  }
  .gx-rank {
    flex: none;
    width: 18px;
    padding-top: 3px;
    color: var(--gx-faint);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .gx-hit-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .gx-hit-top {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .gx-hit-title {
    flex: 1;
    min-width: 0;
    color: var(--gx-ink);
    font-size: 13px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .gx-hit-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    color: var(--gx-faint);
    font-size: 10.5px;
    line-height: 1.4;
  }
  .gx-hit-ws {
    color: var(--gx-dim);
  }
  .gx-hit-sep {
    color: var(--gx-faint);
  }
  .gx-hit-snip {
    color: var(--gx-dim);
    font-size: 11.5px;
    line-height: 1.5;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .gx-score {
    flex: none;
    color: var(--gx-accent);
    font-size: 11.5px;
  }

  .gx-card {
    flex: none;
    max-height: min(46vh, 420px);
    overflow: auto;
    padding: 14px 15px;
  }
  .gx-card-title {
    font-size: 13.5px;
    font-weight: 500;
    line-height: 1.5;
  }
  /* 2026-12-08 用户：详情卡改成逐行 kv（工作区/更新时间/消息数…），行间内缩分隔线 */
  .gx-kv {
    margin-top: 10px;
  }
  .gx-kv-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 0;
    font-size: 11.5px;
    line-height: 1.5;
  }
  .gx-kv-row + .gx-kv-row {
    border-top: 1px solid var(--gx-line);
  }
  .gx-kv-k {
    flex: none;
    width: 52px;
    color: var(--gx-faint);
  }
  .gx-kv-v {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: right;
    color: var(--gx-dim);
  }
  .gx-card-sec {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--gx-line);
    color: var(--gx-faint);
    font-size: 10.5px;
    letter-spacing: 0.08em;
  }
  .gx-card-snip {
    margin-top: 5px;
    font-size: 11.8px;
    line-height: 1.7;
    color: var(--gx-dim);
    max-height: 132px;
    overflow: auto;
  }
  .gx-card-snip-empty {
    color: var(--gx-faint);
  }
  .gx-card-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--gx-line);
  }

  .gx-center {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    color: var(--gx-dim);
    font-size: 14px;
    text-align: center;
    line-height: 1.9;
    max-width: 460px;
    z-index: 2;
  }
  .gx-center.err {
    color: #ff9b9b;
  }

  @media (max-width: 760px) {
    .gx-sub {
      display: none;
    }
    .gx-search {
      flex: 1;
    }
    .gx-rail {
      left: 10px;
      right: 10px;
      top: 68px;
      width: auto;
      max-height: none;
      padding: 5px;
    }
    .gx-rail-head {
      display: none;
    }
    .gx-rail-list {
      flex-direction: row;
      flex-wrap: nowrap;
      gap: 2px;
      overflow-x: auto;
      overflow-y: hidden;
      scrollbar-width: none;
    }
    .gx-rail-list::-webkit-scrollbar {
      display: none;
    }
    .gx-proj {
      flex: none;
      width: auto;
      height: 26px;
      padding: 0 8px;
      font-size: 11.5px;
      white-space: nowrap;
    }
    .gx-proj-name {
      max-width: 148px;
    }
    .gx-count {
      display: none;
    }
    .gx-side {
      left: 10px;
      right: 10px;
      top: auto;
      bottom: 34px;
      width: auto;
      max-height: 52%;
    }
    .gx-results {
      max-height: 40vh;
    }
    .gx-hint {
      display: none;
    }
    .gx-status {
      left: 12px;
      bottom: 10px;
      max-width: calc(100% - 24px);
      font-size: 11px;
    }
  }
</style>
