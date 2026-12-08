#!/usr/bin/env node
// 让运行中的壳页面加载最新 web/dist（仅前端改动时用，避免重启壳）。
// 用法：node scripts/reload-shell.mjs
// 需要壳在跑（CDP 9223）。没有壳页面就非零退出，由调用方决定是否重启。

const list = await fetch('http://127.0.0.1:9223/json/list').then((r) => r.json());
const page = list.find((t) => t.type === 'page' && t.url.includes('5173'));
if (!page) {
  console.error('[reload] no shell page on 9223');
  process.exit(1);
}
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error('reload timeout')), 8000);
  ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: 'Page.reload', params: { ignoreCache: true } }));
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.id === 1) { clearTimeout(timer); resolve(); }
  };
  ws.onerror = () => reject(new Error('ws error'));
});
ws.close();
console.log('[reload] ok');
