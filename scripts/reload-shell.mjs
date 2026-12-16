#!/usr/bin/env node
// 让运行中的壳页面加载最新 web/dist（仅前端改动时用，避免重启壳）。
// 用法：node scripts/reload-shell.mjs
// 需要壳在跑（CDP 9223）。没有壳页面就非零退出，由调用方决定是否重启。

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

function readDataDirFromConfig(cfgPath) {
  try {
    const text = fs.readFileSync(cfgPath, 'utf8');
    const m = text.match(/^\s*data_dir\s*=\s*"([^"]+)"/m);
    return m ? m[1] : null;
  } catch {
    return null;
  }
}

function readPort(filename, fallback) {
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

const cdpPort = readPort('shell.cdp.port', 9223);
const svcPort = readPort('server.port', 5173);
const list = await fetch(`http://127.0.0.1:${cdpPort}/json/list`).then((r) => r.json());
const page = list.find((t) => t.type === 'page' && t.url.includes(`:${svcPort}`))
  || list.find((t) => t.type === 'page' && t.url.includes('127.0.0.1:'));
if (!page) {
  console.error(`[reload] no shell page on CDP ${cdpPort} (service ${svcPort})`);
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
