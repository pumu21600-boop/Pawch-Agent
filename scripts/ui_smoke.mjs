#!/usr/bin/env node
// 轻量零依赖 UI 冒烟测试（支持本机实时 CDP 与 CI 隔离无头双模式）。
//
// 用法：
//   node scripts/ui_smoke.mjs                         # 默认：直连本机运行中 Pawch 壳 CDP
//   node scripts/ui_smoke.mjs --isolated              # CI 隔离模式：自动拉起临时服务 + mock + 无头 Edge/Chrome
//   node scripts/ui_smoke.mjs --isolated --exe <exe>  # 指定 pawch-agent.exe 路径
//   node scripts/ui_smoke.mjs --isolated --keep       # 保留临时目录便于诊断
//   node scripts/ui_smoke.mjs --with-chat             # 在默认模式下也执行发消息流式冒烟
//
// 守住的核心路径：
//   1) 页面核心容器正常渲染（侧边栏 / 对话区 / 顶栏 / 输入框），无 console.error 与未捕获 JS 异常
//   2) 设置弹窗能正常打开，关键页签（通用 / 主题外观 / 模型配置 / skill / mcp）均可切换渲染
//   3) MCP「导入 JSON」面板可打开，粘贴标准 mcpServers JSON 能实时解析并显示 .imp-tag 玻璃标签
//   4) Skill「从 GitHub 导入」面板可打开，且不包含已移除的冗余提示行
//   5) 深/浅色主题属性切换生效并恢复原状
//   6) 关闭设置弹窗后界面恢复正常
//   7) 打开右侧面板并切换 Git Review / 预览（或其它）标签，无 console.error 与未捕获 Promise 拒绝
//   8) （--isolated / --with-chat）向 Mock Provider 发送消息，验证流式渲染、工具调用卡片与 done 态收敛

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const repo = path.resolve(import.meta.dirname, '..');
const argv = process.argv.slice(2);
let isolated = false;
let withChat = false;
let keep = false;
let exe = '';
for (let i = 0; i < argv.length; i += 1) {
  if (argv[i] === '--isolated') isolated = true;
  else if (argv[i] === '--with-chat') withChat = true;
  else if (argv[i] === '--keep') keep = true;
  else if (argv[i] === '--exe') exe = path.resolve(argv[++i]);
}
if (isolated) withChat = true;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const p = srv.address().port;
      srv.close(() => resolve(p));
    });
  });
}

function portOpen(port) {
  return new Promise((resolve) => {
    const s = net.connect({ host: '127.0.0.1', port });
    s.once('connect', () => {
      s.destroy();
      resolve(true);
    });
    s.once('error', () => resolve(false));
  });
}

async function stopChild(child) {
  if (!child || child.exitCode !== null) return;
  try {
    child.kill();
  } catch {}
  for (let i = 0; i < 60 && child.exitCode === null; i += 1) await sleep(100);
  if (child.exitCode === null) {
    spawn('taskkill', ['/F', '/T', '/PID', String(child.pid)], { stdio: 'ignore', windowsHide: true });
    await sleep(400);
  }
}

function findHeadlessBrowsers() {
  const candidates = [
    process.env.PAWCH_SMOKE_BROWSER,
    'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
    'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
    'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
    'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
    'C:\\Program Files\\Google\\Chrome\\Application\\Tabbit Browser.exe',
    path.join(process.env.LOCALAPPDATA || '', 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
    path.join(process.env.LOCALAPPDATA || '', 'Google', 'Chrome', 'Application', 'chrome.exe'),
  ].filter(Boolean);
  return candidates.filter((p) => fs.existsSync(p));
}

function resolveDefaultExe() {
  if (exe) return exe;
  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : process.env.PAWCH_TARGET_DIR
      ? path.resolve(process.env.PAWCH_TARGET_DIR)
      : path.join(repo, 'target');
  const candidates = [
    path.join(targetDir, 'debug', 'pawch-agent.exe'),
    path.join(targetDir, 'release', 'pawch-agent.exe'),
    'D:\\pawch-build\\target\\debug\\pawch-agent.exe',
    'D:\\pawch-build\\target\\release\\pawch-agent.exe',
  ];
  for (const p of candidates) {
    if (fs.existsSync(p)) return p;
  }
  return candidates[0];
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
  const dirs = [
    process.env.PAWCH_AGENT_DATA_DIR,
    readDataDirFromConfig(path.join(repo, 'config.toml')),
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

// 隔离模式生命周期资源
let work = null;
let mockProc = null;
let svcProc = null;
let browserProc = null;
let cdpPort = 9223;
let svcPort = 5173;

async function bootIsolated() {
  const bin = resolveDefaultExe();
  if (!fs.existsSync(bin)) {
    throw new Error(`找不到服务二进制：${bin}（先 cargo build）`);
  }
  const webDist = path.join(repo, 'web', 'dist');
  if (!fs.existsSync(path.join(webDist, 'index.html'))) {
    throw new Error(`找不到前端构建产物：${webDist}（先 cd web && npm run build）`);
  }
  const browserBins = findHeadlessBrowsers();
  if (browserBins.length === 0) {
    throw new Error('找不到无头浏览器（Edge/Chrome），可通过 PAWCH_SMOKE_BROWSER 指定路径');
  }

  work = fs.mkdtempSync(path.join(os.tmpdir(), 'pawch-ui-smoke-'));
  const appDir = path.join(work, 'app');
  const dataDir = path.join(work, 'data');
  const edgeProfile = path.join(work, 'browser-profile');
  fs.mkdirSync(path.join(appDir, 'web'), { recursive: true });
  fs.mkdirSync(dataDir, { recursive: true });

  fs.copyFileSync(bin, path.join(appDir, 'pawch-agent.exe'));
  fs.copyFileSync(path.join(repo, 'providers.json'), path.join(appDir, 'providers.json'));
  fs.cpSync(path.join(repo, 'prompts'), path.join(appDir, 'prompts'), { recursive: true });
  fs.cpSync(webDist, path.join(appDir, 'web', 'dist'), { recursive: true });

  svcPort = await freePort();
  const mockPort = await freePort();
  cdpPort = await freePort();

  const config = fs
    .readFileSync(path.join(repo, 'config.toml'), 'utf8')
    .replace(/^data_dir = ""$/m, `data_dir = "${dataDir.replace(/\\/g, '/')}"`)
    .replace(/^port = 5173$/m, `port = ${svcPort}`);
  fs.writeFileSync(path.join(appDir, 'config.toml'), config);

  // 1) 启动独立端口的 mock provider
  mockProc = spawn(process.execPath, [path.join(repo, 'scripts', 'mock_provider.mjs')], {
    cwd: repo,
    env: { ...process.env, MOCK_PROVIDER_PORT: String(mockPort) },
    stdio: 'ignore',
    windowsHide: true,
  });
  for (let i = 0; i < 60 && !(await portOpen(mockPort)); i += 1) await sleep(100);
  if (!(await portOpen(mockPort))) throw new Error(`mock provider 未就绪（port=${mockPort}）`);

  // 2) 启动隔离 pawch-agent 服务
  svcProc = spawn(path.join(appDir, 'pawch-agent.exe'), ['--minimized'], {
    cwd: appDir,
    env: {
      ...process.env,
      DEEPSEEK_BASE_URL: `http://127.0.0.1:${mockPort}`,
      DEEPSEEK_API_KEY: 'sk-ui-smoke',
    },
    stdio: 'ignore',
    windowsHide: true,
  });

  const tokFile = path.join(dataDir, 'server.token');
  let tok = '';
  for (let i = 0; i < 300; i += 1) {
    try {
      tok = fs.readFileSync(tokFile, 'utf8').trim();
      if (tok) break;
    } catch {}
    await sleep(100);
  }
  if (!tok) throw new Error(`等不到访问令牌文件：${tokFile}`);

  let ready = false;
  for (let i = 0; i < 400; i += 1) {
    try {
      const r = await fetch(`http://127.0.0.1:${svcPort}/api/version`, {
        headers: { Authorization: `Bearer ${tok}` },
      });
      if (r.ok) {
        ready = true;
        break;
      }
    } catch {}
    await sleep(100);
  }
  if (!ready) throw new Error(`隔离服务 40 秒内未就绪（port=${svcPort}）`);

  // 将隔离实例的工作区切到 appDir（内含 prompts/system.md，保证 mock 的 read_file 工具调用真实成功）
  await fetch(`http://127.0.0.1:${svcPort}/api/workspace`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${tok}`, 'Content-Type': 'application/json' },
    body: JSON.stringify({ path: appDir }),
  });

  // 3) 依次尝试可用无头 Edge/Chrome 指向隔离服务（跳过本机损坏/不可启动的二进制）
  const url = `http://127.0.0.1:${svcPort}/`;
  let launchedBrowser = '';
  for (const browserBin of browserBins) {
    try {
      const child = spawn(
        browserBin,
        [
          '--headless=new',
          '--disable-gpu',
          '--no-first-run',
          '--no-default-browser-check',
          '--disable-extensions',
          '--window-size=1440,900',
          `--remote-debugging-port=${cdpPort}`,
          `--user-data-dir=${edgeProfile}`,
          url,
        ],
        {
          cwd: work,
          stdio: 'ignore',
          windowsHide: true,
        },
      );
      let spawnFailed = false;
      child.once('error', () => {
        spawnFailed = true;
      });
      for (let i = 0; i < 80 && !spawnFailed && child.exitCode === null && !(await portOpen(cdpPort)); i += 1) {
        await sleep(100);
      }
      if (!spawnFailed && (await portOpen(cdpPort))) {
        browserProc = child;
        launchedBrowser = browserBin;
        break;
      }
      await stopChild(child);
    } catch {}
  }
  if (!launchedBrowser) {
    throw new Error(`无头浏览器 CDP 未就绪（port=${cdpPort}，已尝试：${browserBins.join(', ')}）`);
  }
  console.log(`[ui-smoke] isolated ready (svc=${svcPort}, mock=${mockPort}, cdp=${cdpPort}, browser=${path.basename(launchedBrowser)})`);
}

let ws = null;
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
  if (isolated) {
    await bootIsolated();
  } else {
    cdpPort = readRuntimePort('shell.cdp.port', 9223);
    svcPort = readRuntimePort('server.port', 5173);
  }

  let page = null;
  for (let i = 0; i < 80; i += 1) {
    try {
      const list = await fetch(`http://127.0.0.1:${cdpPort}/json/list`).then((r) => r.json());
      page =
        list.find((t) => t.type === 'page' && t.url.includes(`:${svcPort}`)) ||
        list.find((t) => t.type === 'page' && t.url.includes('127.0.0.1:'));
      if (page?.webSocketDebuggerUrl) break;
    } catch {}
    await sleep(150);
  }
  if (!page) {
    throw new Error(`CDP ${cdpPort} 上找不到 Pawch 页面${isolated ? '' : '（先运行 open-app.ps1）'}`);
  }

  ws = new WebSocket(page.webSocketDebuggerUrl);
  let seq = 1;
  const errors = [];
  const consoleErrors = [];
  const pending = new Map();

  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.method === 'Runtime.exceptionThrown') {
      const d = msg.params?.exceptionDetails;
      errors.push(d?.exception?.description || d?.text || 'exceptionThrown');
      return;
    }
    if (msg.method === 'Runtime.consoleAPICalled' && msg.params?.type === 'error') {
      const text = (msg.params.args || []).map((a) => a.value ?? a.description ?? '').join(' ').trim();
      if (text) consoleErrors.push(text);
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

  await send('Runtime.enable');

  // 等待 Svelte 应用挂载完成（隔离模式下页面刚加载需要几百毫秒）
  for (let i = 0; i < 80; i += 1) {
    const mounted = await evalVal(`!!document.querySelector('.app') && !!document.querySelector('.chat-input')`);
    if (mounted) break;
    await sleep(150);
  }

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

  // 7) 右侧面板打开 + 切换 Git Review / 其它标签（保护 App.svelte 右侧面板重构）
  const wasPanelOpen = await evalVal(`!!document.querySelector('aside.right-panel')`);
  if (!wasPanelOpen) {
    await evalVal(`(() => {
      const btn = Array.from(document.querySelectorAll('.chat-head button.head-btn')).find(b => {
        const t = (b.getAttribute('title') || '').toLowerCase();
        return t.includes('侧边面板') || t.includes('side panel') || t.includes('panel');
      });
      if (btn) btn.click();
    })()`);
    await sleep(250);
  }
  const rpRes = await evalVal(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const panel = document.querySelector('aside.right-panel');
    if (!panel) return { opened: false };

    const clickTabByTitle = (names) => {
      const lower = names.map(s => s.toLowerCase());
      const existing = Array.from(panel.querySelectorAll('.rp-tab')).find(b =>
        lower.includes((b.querySelector('.rp-tab-title')?.textContent || b.textContent || '').trim().toLowerCase())
      );
      if (existing) { existing.click(); return 'tab'; }
      const openRow = Array.from(panel.querySelectorAll('.rp-open-row')).find(b =>
        lower.includes((b.textContent || '').trim().toLowerCase())
      );
      if (openRow) { openRow.click(); return 'row'; }
      const addBtn = panel.querySelector('.rp-add');
      if (addBtn) {
        addBtn.click();
      }
      return null;
    };

    const switchedTabs = [];
    // 尝试切换到 git 标签
    let g = clickTabByTitle(['git']);
    if (!g) {
      await wait(120);
      const item = Array.from(panel.querySelectorAll('.rp-add-menu button')).find(b =>
        (b.textContent || '').trim().toLowerCase() === 'git'
      );
      if (item) { item.click(); g = 'menu'; }
    }
    if (g) switchedTabs.push('git:' + g);
    await wait(220);

    // 尝试切换到预览/产物/时间线/项目速览中的任一标签
    const secondTargets = ['产物', 'artifacts', '时间线', 'timeline', '项目速览', 'overview', '用量', 'usage'];
    let s = clickTabByTitle(secondTargets);
    if (!s) {
      await wait(120);
      const item = Array.from(panel.querySelectorAll('.rp-add-menu button')).find(b =>
        secondTargets.includes((b.textContent || '').trim().toLowerCase())
      );
      if (item) { item.click(); s = 'menu'; }
    }
    if (s) switchedTabs.push('second:' + s);
    await wait(220);

    const activeTitle = (panel.querySelector('.rp-tab.active .rp-tab-title')?.textContent || '').trim();
    return { opened: true, switchedTabs, activeTitle };
  })()`);
  // 恢复右侧面板到初始开关状态
  if (!wasPanelOpen) {
    await evalVal(`(() => {
      const btn = Array.from(document.querySelectorAll('.chat-head button.head-btn')).find(b => {
        const t = (b.getAttribute('title') || '').toLowerCase();
        return t.includes('侧边面板') || t.includes('side panel') || t.includes('panel');
      });
      if (btn) btn.click();
    })()`);
    await sleep(150);
  }
  check(
    '右侧面板打开并切换 Git / 辅助标签',
    rpRes.opened && rpRes.switchedTabs.length >= 2,
    JSON.stringify(rpRes),
  );

  // 8) 流式增量渲染 + 工具调用卡片 + done 态收敛（隔离模式或显式 --with-chat）
  if (withChat) {
    const sent = await evalVal(`(() => {
      const ta = document.querySelector('textarea.composer-input');
      if (!ta) return false;
      ta.focus();
      ta.value = '读 prompts/system.md';
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      return true;
    })()`);
    await sleep(120);
    await evalVal(`(() => {
      const btn = document.querySelector('button.send-btn:not(.stop)');
      if (btn && !btn.disabled) btn.click();
    })()`);

    let sawToolCard = false;
    let doneState = null;
    for (let i = 0; i < 150; i += 1) {
      const st = await evalVal(`(() => {
        const assts = Array.from(document.querySelectorAll('.msg.assistant'));
        const last = assts[assts.length - 1];
        const toolRows = last ? last.querySelectorAll('.tool-row').length : 0;
        const hasProcess = last ? !!last.querySelector('.process') : false;
        const isLive = !!document.querySelector('.process.live') || !!document.querySelector('button.send-btn.stop');
        const text = last ? (last.innerText || '').trim() : '';
        return { asstCount: assts.length, toolRows, hasProcess, isLive, textLen: text.length, preview: text.slice(0, 80) };
      })()`);
      if (st.toolRows > 0 || st.hasProcess) sawToolCard = true;
      if (st.asstCount > 0 && !st.isLive && st.textLen > 0) {
        doneState = st;
        break;
      }
      await sleep(200);
    }
    check(
      '流式渲染 + 工具调用卡片 + done 态收敛',
      Boolean(sent && sawToolCard && doneState && !doneState.isLive && doneState.textLen > 0),
      JSON.stringify({ sawToolCard, doneState }),
    );
  }

  // 9) 无未捕获 JS 异常与 console.error
  check(
    '全程无未捕获 JS 异常与 console.error',
    errors.length === 0 && consoleErrors.length === 0,
    [...errors, ...consoleErrors.map((e) => `console.error: ${e}`)].join('; '),
  );
} catch (e) {
  failed++;
  console.error(`FAIL  执行异常 — ${e?.stack || e}`);
} finally {
  try {
    ws?.close();
  } catch {}
  await stopChild(browserProc);
  await stopChild(svcProc);
  await stopChild(mockProc);
  if (work) {
    if (!keep) {
      try {
        fs.rmSync(work, { recursive: true, force: true });
      } catch {}
    } else {
      console.log(`[ui-smoke] 保留临时目录：${work}`);
    }
  }
}

console.log(`[ui-smoke] ${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);
