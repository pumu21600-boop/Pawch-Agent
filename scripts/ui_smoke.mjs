#!/usr/bin/env node
// 轻量零依赖 UI 冒烟测试（直连运行中 Pawch 壳的动态 CDP 端口，自动读 shell.cdp.port / server.port）。
// 用法：node scripts/ui_smoke.mjs
//
// 守住的核心路径：
//   1) 页面核心容器正常渲染（侧边栏 / 对话区 / 顶栏 / 输入框），无未捕获 JS 错误
//   2) 设置弹窗能正常打开，关键页签（通用 / 主题外观 / 模型配置 / skill / mcp）均可切换渲染
//   3) MCP「导入 JSON」面板可打开，粘贴标准 mcpServers JSON 能实时解析并显示 .imp-tag 玻璃标签
//   4) Skill「从 GitHub 导入」面板可打开，且不包含已移除的冗余提示行
//   5) 深/浅色主题属性切换生效并恢复原状
//   6) 关闭设置弹窗后界面恢复正常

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

const cdpPort = readRuntimePort('shell.cdp.port', 9223);
const svcPort = readRuntimePort('server.port', 5173);
const list = await fetch(`http://127.0.0.1:${cdpPort}/json/list`).then((r) => r.json());
const page =
  list.find((t) => t.type === 'page' && t.url.includes(`:${svcPort}`)) ||
  list.find((t) => t.type === 'page' && t.url.includes('127.0.0.1:'));
if (!page) {
  console.error(`[ui-smoke] CDP ${cdpPort} 上找不到 Pawch 页面（先运行 open-app.ps1）`);
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
let seq = 1;
const errors = [];
const pending = new Map();

ws.addEventListener('message', (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') {
    errors.push(msg.params?.exceptionDetails?.text || 'exceptionThrown');
    return;
  }
  if (msg.id && pending.has(msg.id)) {
    const { resolve, reject } = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) reject(new Error(JSON.stringify(msg.error)));
    else resolve(msg.result);
  }
});

await new Promise((resolve, reject) => {
  ws.addEventListener('open', resolve);
  ws.addEventListener('error', reject);
});

const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = seq++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evalVal = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.text || 'evaluate error');
  return r.result?.value;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

await send('Runtime.enable');

let passed = 0;
let failed = 0;
function check(name, ok, detail = '') {
  if (ok) {
    passed++;
    console.log(`PASS  ${name}${detail ? ` — ${detail}` : ''}`);
  } else {
    failed++;
    console.error(`FAIL  ${name}${detail ? ` — ${detail}` : ''}`);
  }
}

try {
  // 1) 核心布局
  const shell = await evalVal(`({
    hasApp: !!document.querySelector('.app'),
    hasSidebar: !!document.querySelector('.sidebar'),
    hasChat: !!document.querySelector('.chat'),
    hasChatHead: !!document.querySelector('.chat-head'),
    hasComposer: !!document.querySelector('.chat-input'),
  })`);
  check(
    '核心布局容器齐全',
    shell.hasApp && shell.hasSidebar && shell.hasChat && shell.hasChatHead && shell.hasComposer,
    JSON.stringify(shell),
  );

  // 2) 打开设置弹窗并切页签（兼容中/英界面文案）
  await evalVal(`(() => {
    const names = ['设置', 'settings'];
    const b = Array.from(document.querySelectorAll('button'))
      .find(x => names.includes((x.innerText || '').trim().toLowerCase()));
    if (b) b.click();
  })()`);
  await sleep(250);
  const modalOpen = await evalVal(`!!document.querySelector('.settings-modal')`);
  check('设置弹窗正常打开', modalOpen);

  const tabSpecs = [
    { label: '通用', names: ['通用', 'general'] },
    { label: '主题外观', names: ['主题外观', 'appearance'] },
    { label: '模型配置', names: ['模型配置', 'models', 'model'] },
    { label: 'skill', names: ['skill', 'skills'] },
    { label: 'mcp', names: ['mcp'] },
  ];
  for (const spec of tabSpecs) {
    const ok = await evalVal(`(() => {
      const targets = ${JSON.stringify(spec.names)};
      const nav = Array.from(document.querySelectorAll('.settings-modal button, .settings-modal .nav-item'))
        .find(x => targets.includes((x.innerText || '').trim().toLowerCase()));
      if (!nav) return false;
      nav.click();
      return true;
    })()`);
    await sleep(120);
    check(`切换设置页签：${spec.label}`, ok);
  }

  // 3) MCP 导入 JSON 解析与玻璃标签
  await evalVal(`(() => {
    const b = Array.from(document.querySelectorAll('.settings-modal button')).find(x => {
      const t = (x.innerText || '').toLowerCase();
      return t.includes('导入 json') || t.includes('import json');
    });
    if (b) b.click();
  })()`);
  await sleep(150);
  const mcpRes = await evalVal(`(() => {
    const ta = document.querySelector('textarea.ta-import');
    if (!ta) return { ok: false };
    ta.value = JSON.stringify({
      mcpServers: {
        smoke_test_mem: { command: 'npx', args: ['-y', '@modelcontextprotocol/server-memory'] }
      }
    }, null, 2);
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    return { ok: true };
  })()`);
  await sleep(150);
  const mcpCheck = await evalVal(`(() => {
    const tags = Array.from(document.querySelectorAll('.imp-tag'));
    const hasGlass = tags.length > 0 && tags.every(t => getComputedStyle(t).backgroundImage !== 'none');
    return { count: tags.length, hasGlass };
  })()`);
  check(
    'MCP JSON 导入解析与玻璃标签渲染',
    mcpRes.ok && mcpCheck.count >= 2 && mcpCheck.hasGlass,
    JSON.stringify(mcpCheck),
  );

  // 4) Skill 从 GitHub 导入面板（确认无冗余提示行，兼容中/英界面文案）
  await evalVal(`(() => {
    const nav = Array.from(document.querySelectorAll('.settings-modal button, .settings-modal .nav-item'))
      .find(x => ['skill', 'skills'].includes((x.innerText || '').trim().toLowerCase()));
    if (nav) nav.click();
  })()`);
  await sleep(150);
  await evalVal(`(() => {
    const b = Array.from(document.querySelectorAll('.settings-modal button')).find(x => {
      const t = (x.innerText || '').toLowerCase();
      return t.includes('从 github 导入') || t.includes('import from github');
    });
    if (b) b.click();
  })()`);
  await sleep(150);
  const skillCheck = await evalVal(`({
    hasUrlInput: !!document.querySelector('.settings-modal input[type="url"]'),
    hasScanBtn: !!document.querySelector('.settings-modal button.gh-scan-btn'),
    noRedundantHint: !document.body.innerText.includes('自动识别 plugin.json') && !document.body.innerText.toLowerCase().includes('auto-detect plugin.json'),
  })`);
  check(
    'Skill GitHub 导入面板与文案规范',
    skillCheck.hasUrlInput && skillCheck.hasScanBtn && skillCheck.noRedundantHint,
    JSON.stringify(skillCheck),
  );

  // 5) 主题切换与恢复
  const origTheme = await evalVal(`document.documentElement.getAttribute('data-theme') || 'dark'`);
  const altTheme = origTheme === 'light' ? 'dark' : 'light';
  const switched = await evalVal(`(() => {
    document.documentElement.setAttribute('data-theme', ${JSON.stringify(altTheme)});
    return document.documentElement.getAttribute('data-theme');
  })()`);
  await evalVal(`document.documentElement.setAttribute('data-theme', ${JSON.stringify(origTheme)})`);
  check('深浅色主题切换与恢复', switched === altTheme, `${origTheme} -> ${altTheme} -> ${origTheme}`);

  // 6) 关闭设置弹窗
  await evalVal(`(() => {
    const x = document.querySelector('.modal-x, .settings-close');
    if (x) x.click();
  })()`);
  await sleep(150);
  const closed = await evalVal(`!document.querySelector('.settings-modal')`);
  check('设置弹窗正常关闭', closed);

  // 7) 无未捕获异常
  check('全程无未捕获 JS 异常', errors.length === 0, errors.join('; '));
} finally {
  ws.close();
}

console.log(`[ui-smoke] ${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);
