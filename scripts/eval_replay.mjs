#!/usr/bin/env node
// 确定性 eval 回放驱动（零外部 API Key，CI 友好）：
//
// 自动拉起隔离实例（临时目录 + 随机端口 pawch-agent.exe + 独立端口 mock_provider.mjs），
// 再调用仓库自带的黑盒评测器 `eval.exe` 回放 5 个高信号确定性任务：
//   1) hello-file              —— write_file 新建文件闭环
//   2) edit-existing-file      —— edit_file 局部修改且不破坏上下文
//   3) csv-clean               —— 多步工具串联（read_file → write_file）+ auto 审批不弹窗
//   4) plan-mode-write-guard   —— plan_mode=true 下拦截写工具调用，保持工作区零改动
//   5) plan-approve-execute    —— 两轮对话：plan_proposal → 批准后 write_file 执行闭环
//
// 用法（仓库根目录）：
//   node scripts/eval_replay.mjs
//   node scripts/eval_replay.mjs --exe <pawch-agent.exe> --eval-exe <eval.exe>
//   node scripts/eval_replay.mjs --keep
//   node scripts/eval_replay.mjs hello-file edit-existing-file   # 仅跑指定任务

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const DEFAULT_TASKS = [
  'hello-file',
  'edit-existing-file',
  'csv-clean',
  'plan-mode-write-guard',
  'plan-approve-execute',
];

const repo = path.resolve(import.meta.dirname, '..');
const argv = process.argv.slice(2);
let exe = '';
let evalExe = '';
let keep = false;
const tasks = [];

for (let i = 0; i < argv.length; i += 1) {
  if (argv[i] === '--exe') exe = path.resolve(argv[++i]);
  else if (argv[i] === '--eval-exe') evalExe = path.resolve(argv[++i]);
  else if (argv[i] === '--keep') keep = true;
  else tasks.push(argv[i]);
}
const runTasks = tasks.length > 0 ? tasks : DEFAULT_TASKS;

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

function resolveBin(name, explicit) {
  if (explicit) return explicit;
  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : process.env.PAWCH_TARGET_DIR
      ? path.resolve(process.env.PAWCH_TARGET_DIR)
      : path.join(repo, 'target');
  const candidates = [
    path.join(targetDir, 'debug', name),
    path.join(targetDir, 'release', name),
    path.join('D:\\pawch-build\\target\\debug', name),
    path.join('D:\\pawch-build\\target\\release', name),
  ];
  for (const p of candidates) {
    if (fs.existsSync(p)) return p;
  }
  return candidates[0];
}

const serverBin = resolveBin('pawch-agent.exe', exe);
const evalBin = resolveBin('eval.exe', evalExe);
if (!fs.existsSync(serverBin)) {
  console.error(`[eval-replay] 找不到服务二进制：${serverBin}（先 cargo build --bins）`);
  process.exit(1);
}
if (!fs.existsSync(evalBin)) {
  console.error(`[eval-replay] 找不到评测二进制：${evalBin}（先 cargo build --bins）`);
  process.exit(1);
}

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'pawch-eval-replay-'));
const appDir = path.join(work, 'app');
const dataDir = path.join(work, 'data');
fs.mkdirSync(appDir, { recursive: true });
fs.mkdirSync(dataDir, { recursive: true });
fs.copyFileSync(serverBin, path.join(appDir, 'pawch-agent.exe'));
fs.copyFileSync(path.join(repo, 'providers.json'), path.join(appDir, 'providers.json'));
fs.cpSync(path.join(repo, 'prompts'), path.join(appDir, 'prompts'), { recursive: true });

const svcPort = await freePort();
const mockPort = await freePort();
const config = fs
  .readFileSync(path.join(repo, 'config.toml'), 'utf8')
  .replace(/^data_dir = ""$/m, `data_dir = "${dataDir.replace(/\\/g, '/')}"`)
  .replace(/^port = 5173$/m, `port = ${svcPort}`);
fs.writeFileSync(path.join(appDir, 'config.toml'), config);

let mockProc = null;
let svcProc = null;
let exitCode = 1;

try {
  // 1) 启动独立端口 mock provider
  mockProc = spawn(process.execPath, [path.join(repo, 'scripts', 'mock_provider.mjs')], {
    cwd: repo,
    env: { ...process.env, MOCK_PROVIDER_PORT: String(mockPort) },
    stdio: 'ignore',
    windowsHide: true,
  });
  for (let i = 0; i < 60 && !(await portOpen(mockPort)); i += 1) await sleep(100);
  if (!(await portOpen(mockPort))) throw new Error(`mock provider 未就绪（port=${mockPort}）`);

  // 2) 启动隔离服务
  svcProc = spawn(path.join(appDir, 'pawch-agent.exe'), ['--minimized'], {
    cwd: appDir,
    env: {
      ...process.env,
      DEEPSEEK_BASE_URL: `http://127.0.0.1:${mockPort}`,
      DEEPSEEK_API_KEY: 'sk-eval-replay',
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

  console.log(`[eval-replay] isolated ready (svc=${svcPort}, mock=${mockPort}), tasks=${runTasks.join(', ')}`);

  // 3) 运行 eval.exe 回放选定的确定性任务
  const evalArgs = ['--base', `http://127.0.0.1:${svcPort}`, ...runTasks];
  if (keep) evalArgs.push('--keep');

  exitCode = await new Promise((resolve) => {
    const child = spawn(evalBin, evalArgs, {
      cwd: repo,
      env: {
        ...process.env,
        PAWCH_AGENT_TOKEN: tok,
        PAWCH_AGENT_DATA_DIR: dataDir,
      },
      stdio: 'inherit',
      windowsHide: true,
    });
    child.on('exit', (code) => resolve(code ?? 1));
    child.on('error', (err) => {
      console.error('[eval-replay] 启动 eval.exe 失败：', err);
      resolve(1);
    });
  });
} catch (e) {
  console.error('[eval-replay] 异常：', e);
  exitCode = 1;
} finally {
  await stopChild(svcProc);
  await stopChild(mockProc);
  if (!keep) {
    try {
      fs.rmSync(work, { recursive: true, force: true });
    } catch {}
  } else {
    console.log(`[eval-replay] 保留临时目录：${work}`);
  }
}

process.exit(exitCode);
