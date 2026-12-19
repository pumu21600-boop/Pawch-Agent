import './lib/ui.css';
import { mount } from 'svelte';
import App from './App.svelte';

// 前端错误收集（2026-11-13）：未捕获异常 / 未处理的 Promise 拒绝 → POST /api/client-log，
// 服务端落 JSONL（event_type=error / kind=client），排障不再只靠用户口头描述。
// 防刷屏：同一错误 30 秒内只报一次；整页生命周期最多 30 条。上报本身失败静默吞掉。
const seen = new Map();
let reported = 0;
const MAX_REPORTS = 30;
const DEDUP_MS = 30000;

function reportClientError(payload) {
  if (reported >= MAX_REPORTS) return;
  const fingerprint = `${payload.message}|${payload.file}|${payload.line}`;
  const now = Date.now();
  if (now - (seen.get(fingerprint) || 0) < DEDUP_MS) return;
  seen.set(fingerprint, now);
  reported += 1;
  try {
    fetch('/api/client-log', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
      keepalive: true, // 页面关闭/刷新时也尽量把最后一条送出去
    }).catch(() => {});
  } catch {}
}

window.addEventListener('error', (e) => {
  // 资源加载失败（img/script 404）没有 message、target 不是 window，不归这里管
  if (!e.message) return;
  reportClientError({
    kind: 'error',
    level: 'error',
    message: e.message || '',
    stack: (e.error && e.error.stack) || '',
    file: e.filename || '',
    line: e.lineno || 0,
    col: e.colno || 0,
    url: location.href,
  });
});

window.addEventListener('unhandledrejection', (e) => {
  const reason = e.reason;
  const message =
    reason && typeof reason === 'object' ? reason.message || String(reason) : String(reason);
  reportClientError({
    kind: 'unhandledrejection',
    level: 'error',
    message,
    stack: (reason && reason.stack) || '',
    file: '',
    line: 0,
    col: 0,
    url: location.href,
  });
});

// 主线程卡顿哨兵（2026-11-25 改版）：用 Long Tasks API 直接监听 ≥300ms 的长任务。
// 旧实现是 200ms 一跳的计时器，靠「两跳间隔」判断——但 WebView2 在窗口被遮挡/不活跃时
// 会把计时器节流到 1s 一跳，于是每次都误报「卡顿 ~1000ms」（2026-11-25 实测一次页面
// 加载刷了 30 条，还白发了 30 个 POST）。真卡顿的本质就是一条长任务，浏览器给的
// longtask 条目不受计时器节流影响，判据更准，也不用常驻计时器。
let stallReported = 0;
if (typeof PerformanceObserver !== 'undefined') {
  try {
    const po = new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.duration < 300) continue;
        if (stallReported >= 30) break;
        stallReported += 1;
        const bucket = e.duration < 1200 ? '0.3-1.2s' : e.duration < 3000 ? '1.2-3s' : e.duration < 8000 ? '3-8s' : '>8s';
        reportClientError({
          kind: 'main-stall',
          level: 'warn',
          message: `主线程卡顿 ~${Math.round(e.duration)}ms（${bucket}）`,
          stack: '',
          file: 'main.js 主线程哨兵',
          line: 0,
          col: 0,
          url: location.href,
        });
      }
    });
    po.observe({ entryTypes: ['longtask'] });
  } catch (e) {
    /* 浏览器不支持 longtask：放弃这一层诊断，不影响应用 */
  }
}

// 软渲染 / 无 GPU 自动探测降级：仅在命中纯软件渲染器（虚拟机、RDP、驱动异常）时
// 挂载 body.low-gfx 关掉实时 backdrop-filter；正常核显/独显电脑完全走原样。
function detectLowGfx() {
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2') || canvas.getContext('webgl');
    if (!gl) return true;
    const ext = gl.getExtension('WEBGL_debug_renderer_info');
    const renderer = ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) || '') : '';
    const lose = gl.getExtension('WEBGL_lose_context');
    if (lose) lose.loseContext();
    return /swiftshader|microsoft basic render driver|llvmpipe|software/i.test(renderer);
  } catch {
    return false;
  }
}

// Svelte 5 入口：mount() 取代 Svelte 4 的 new App()（034 迁移轮）。
// 组件仍按 legacy 语法编译（无 runes），行为不变。
const app = mount(App, { target: document.getElementById('app') });
if (detectLowGfx() && document.body) {
  document.body.classList.add('low-gfx');
}

export default app;
