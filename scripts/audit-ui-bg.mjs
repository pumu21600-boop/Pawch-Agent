#!/usr/bin/env node
// 实测「界面元素有没有底」：连运行中的壳页面（CDP 9223），读 getComputedStyle。
//
// 为什么需要它：源码里 grep `background` 或拿静态预览页复刻都会骗人——级联覆盖、
// Svelte 作用域 hash、主题变量、父级铺底、元素只在特定状态存在，都不是静态扫描
// 能算对的（2026-12-08：报告把已透明的 .att-chip 和有 7% veil 的 .msg-att-file
// 混成一个「附件条」，还扫出了代码里根本不存在的「待合并引导条」）。
//
// 口径：alpha=0 且无 background-image = 透明；0<alpha<1 = 半透明（必须报 alpha）；
// alpha=1 = 实底。父级链里真正铺底的元素也会列出来。
//
// 用法：
//   node scripts/audit-ui-bg.mjs --all          # 全量：当前页所有真实铺底的元素（推荐）
//   node scripts/audit-ui-bg.mjs                # 内置选择器清单
//   node scripts/audit-ui-bg.mjs ".att-chip" ".tool-ico"
// 需要 Pawch 壳在跑（127.0.0.1:9223）。
// 选择器模式：不在当前 DOM 的标「未覆盖」——没渲染就没有 computed style，
// 任何工具都测不到；要覆盖就把对应面板/状态打开再跑，不许按 CSS 类名猜。

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const DEFAULT_SELECTORS = [
  '.composer-attachments', '.att-chip', '.msg-att-file',
  '.jump-bottom', '.tool-ico', '.error-bubble', '.steer-line-badge',
  '.md-table th', '.md-table .md-td', '.ctx-card', '.toast',
];

const argv = process.argv.slice(2);
const ALL = argv.includes('--all');
const selectors = argv.length && !ALL ? argv : DEFAULT_SELECTORS;

// 注入到页面里的公共函数：解析 background-color 的 alpha（支持 rgb/rgba/color()）
const PAGE_HELPERS = `
  const parseAlpha = (c) => {
    if (!c || c === 'transparent') return 0;
    if (c.startsWith('color(')) {
      const i = c.lastIndexOf('/');
      return i >= 0 ? parseFloat(c.slice(i + 1, -1)) : 1;
    }
    const m = c.match(/^rgba?\\(([^)]+)\\)$/);
    if (!m) return 1;
    const p = m[1].split(',').map((s) => parseFloat(s));
    return p.length === 4 ? p[3] : 1;
  };
  const cleanCls = (el) => (el.getAttribute('class') || '').replace(/\\s*svelte-[\\w-]+/g, '').trim();
  const pathOf = (el, up) => {
    const parts = [];
    let p = el, n = 0;
    while (p && p !== document.body && n < up) {
      const cls = cleanCls(p).split(/\\s+/).filter(Boolean).slice(0, 2).join('.');
      parts.unshift(p.tagName.toLowerCase() + (cls ? '.' + cls : ''));
      p = p.parentElement; n++;
    }
    return parts.join(' > ');
  };
`;

function buildSelectorExpr() {
  return `(() => {
    ${PAGE_HELPERS}
    const sels = ${JSON.stringify(selectors)};
    return sels.map((sel) => {
      const els = document.querySelectorAll(sel);
      if (!els.length) return { selector: sel, count: 0 };
      const el = els[0];
      const cs = getComputedStyle(el);
      const rect = el.getBoundingClientRect();
      const chain = [];
      let p = el.parentElement, depth = 0;
      while (p && depth < 8) {
        const pcs = getComputedStyle(p);
        const a = parseAlpha(pcs.backgroundColor);
        if (a > 0 || pcs.backgroundImage !== 'none') {
          chain.push({
            tag: p.tagName.toLowerCase(),
            cls: cleanCls(p).slice(0, 50),
            bg: pcs.backgroundColor,
          });
        }
        p = p.parentElement; depth++;
      }
      return {
        selector: sel, count: els.length,
        tag: el.tagName.toLowerCase(),
        cls: cleanCls(el).slice(0, 80),
        bg: cs.backgroundColor, alpha: parseAlpha(cs.backgroundColor),
        img: cs.backgroundImage !== 'none',
        rect: [Math.round(rect.width), Math.round(rect.height)],
        rendered: !!(el.offsetWidth || el.offsetHeight || el.getClientRects().length),
        path: pathOf(el, 4),
        chain,
      };
    });
  })()`;
}

function buildAllExpr() {
  return `(() => {
    ${PAGE_HELPERS}
    const groups = new Map();
    for (const el of document.querySelectorAll('body *')) {
      const rect = el.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) continue;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) continue;
      const alpha = parseAlpha(cs.backgroundColor);
      const img = cs.backgroundImage !== 'none';
      if (alpha <= 0 && !img) continue;
      const cls = cleanCls(el);
      const key = el.tagName.toLowerCase() + (cls ? '.' + cls.split(/\\s+/).join('.') : '');
      const area = rect.width * rect.height;
      if (!groups.has(key)) {
        groups.set(key, {
          tag: el.tagName.toLowerCase(), cls, key,
          alpha, img, bg: cs.backgroundColor,
          w: Math.round(rect.width), h: Math.round(rect.height), area,
          count: 1, path: pathOf(el, 4),
        });
      } else {
        const g = groups.get(key);
        g.count++;
        if (area > g.area) { g.area = area; g.w = Math.round(rect.width); g.h = Math.round(rect.height); g.path = pathOf(el, 4); }
      }
    }
    const rows = [...groups.values()].sort((a, b) => (b.alpha - a.alpha) || (b.area - a.area));
    return { total: rows.reduce((n, r) => n + r.count, 0), kinds: rows.length, rows: rows.slice(0, 80) };
  })()`;
}

function readDataDirFromConfig(cfgPath) {
  try {
    const text = fs.readFileSync(cfgPath, 'utf8');
    const m = text.match(/^\s*data_dir\s*=\s*"([^"]+)"/m);
    return m ? m[1] : null;
  } catch {
    return null;
  }
}

function readRuntimePort(filename, fallback) {
  const repoDir = path.resolve(import.meta.dirname, '..');
  const dirs = [
    process.env.PAWCH_AGENT_DATA_DIR,
    readDataDirFromConfig(path.join(repoDir, 'config.toml')),
    path.join(os.homedir(), '.pawch-agent'),
  ].filter(Boolean);
  for (const d of dirs) {
    try {
      const p = Number(fs.readFileSync(path.join(d, filename), 'utf8').trim());
      if (Number.isInteger(p) && p > 0 && p <= 65535) return p;
    } catch {}
  }
  return fallback;
}

async function main() {
  const cdpPort = readRuntimePort('shell.cdp.port', 9223);
  const svcPort = readRuntimePort('server.port', 5173);
  const list = await fetch(`http://127.0.0.1:${cdpPort}/json/list`).then((r) => r.json());
  const page = list.find((t) => t.type === 'page' && t.url.includes(`:${svcPort}`))
    || list.find((t) => t.type === 'page' && t.url.includes('127.0.0.1:'))
    || list[0];
  if (!page) throw new Error(`CDP ${cdpPort} 上找不到 Pawch 页面（壳没跑？）`);

  const expr = ALL ? buildAllExpr() : buildSelectorExpr();
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  const result = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('CDP evaluate 超时')), 8000);
    ws.onopen = () =>
      ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression: expr, returnByValue: true } }));
    ws.onmessage = (m) => {
      const d = JSON.parse(m.data);
      if (d.id !== 1) return;
      clearTimeout(timer);
      if (d.error || d.result?.exceptionDetails) reject(new Error(JSON.stringify(d.error || d.result.exceptionDetails)));
      else resolve(d.result.result.value);
    };
    ws.onerror = () => reject(new Error('CDP 连接失败'));
  });
  ws.close();
  if (ALL) printAll(result);
  else printSelectors(result);
}

function printAll(r) {
  console.log(`当前页真实铺底的元素：${r.total} 个 / ${r.kinds} 种（按 alpha 从高到低，最多列 80 种）`);
  for (const row of r.rows) {
    const a = row.alpha >= 1 ? '实底' : row.alpha <= 0 ? '仅背景图' : `半透明 ${(row.alpha * 100).toFixed(0)}%`;
    console.log(`- ${a.padEnd(10)} ${row.w}×${row.h} ×${row.count}  ${row.key}`);
    if (row.alpha > 0) console.log(`    background-color=${row.bg}`);
    console.log(`    位置: ${row.path}`);
  }
}

function verdict(r) {
  if (!r.count) return '未覆盖（当前 DOM 里没有）';
  if (!r.rendered) return '存在但未渲染（状态没出现）';
  if (r.alpha === 0 && !r.img) return '透明';
  if (r.alpha === 0 && r.img) return '有背景图';
  if (r.alpha >= 1) return '实底';
  return `半透明 alpha=${r.alpha}`;
}

function printSelectors(rows) {
  for (const r of rows) {
    console.log(`${r.selector}  ×${r.count ?? 0}  → ${verdict(r)}`);
    if (!r.count) continue;
    console.log(`    <${r.tag} class="${r.cls}"> ${r.rect?.[0]}×${r.rect?.[1]}  background-color=${r.bg}`);
    console.log(`    位置: ${r.path}`);
    for (const c of r.chain || []) console.log(`    父级 <${c.tag} class="${c.cls}"> bg=${c.bg}`);
  }
}

main().catch((e) => {
  console.error('audit-ui-bg:', e.message);
  process.exit(1);
});
