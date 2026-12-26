import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ownBadge, gitStatusLabel } from '../src/lib/format.js';
import { parseToolStats, settleToolPart, attachToolPreview } from '../src/lib/chat.js';

// 工具结果前缀 [pawch-diff +A -D]：前端画行尾 +A -D，预览文本去掉前缀
test('parseToolStats：解析前缀并剥离', () => {
  assert.deepEqual(parseToolStats('[pawch-diff +12 -3] 已编辑 src/a.txt：2 处替换'), {
    adds: 12,
    dels: 3,
    diffId: null,
    text: '已编辑 src/a.txt：2 处替换',
  });
  assert.deepEqual(parseToolStats('[pawch-diff +5 -2 #d_abc_1] 已写入 a.txt'), {
    adds: 5,
    dels: 2,
    diffId: 'd_abc_1',
    text: '已写入 a.txt',
  });
  assert.deepEqual(parseToolStats('普通结果'), { adds: null, dels: null, diffId: null, text: '普通结果' });
});

test('attachToolPreview：刷新回放时从 exit!=0 / 执行中断 / 错误前缀识别 fail 状态', () => {
  const base = [{ type: 'tool', id: 'c1', name: 'shell', args: '{}', status: 'ok', preview: '' }];
  const failedExit = attachToolPreview(base, 'c1', 'exit=1 timed_out=false\n--- stderr ---\n错误');
  assert.equal(failedExit[0].status, 'fail');
  const failedInterrupt = attachToolPreview(base, 'c1', '执行中断 [TOOL_OUTCOME_UNKNOWN]：已中断');
  assert.equal(failedInterrupt[0].status, 'fail');
  const failedTimeout = attachToolPreview(base, 'c1', '工具执行超时 [TOOL_TIMEOUT]：web_fetch 超过 45s 未返回');
  assert.equal(failedTimeout[0].status, 'fail');
  const failedTool = attachToolPreview(base, 'c1', '工具执行失败: 找不到路径');
  assert.equal(failedTool[0].status, 'fail');
  const failedErr = attachToolPreview(base, 'c1', '错误：找不到技能');
  assert.equal(failedErr[0].status, 'fail');
  const okOut = attachToolPreview(base, 'c1', 'exit=0 timed_out=false\n--- stdout ---\nok');
  assert.equal(okOut[0].status, 'ok');
});

test('settleToolPart：增删数写进工具段，预览不留前缀', () => {
  const parts = [{ type: 'tool', name: 'edit_file', status: 'running', preview: '' }];
  const out = settleToolPart(parts, 'edit_file', true, '[pawch-diff +2 -1] 已编辑 a.txt');
  assert.equal(out[0].adds, 2);
  assert.equal(out[0].dels, 1);
  assert.equal(out[0].preview, '已编辑 a.txt');
  assert.equal(out[0].status, 'ok');
});

test('settleToolPart：同名并行工具按 id 精确结算，不串段', () => {
  const parts = [
    { type: 'tool', id: 'c1', name: 'write_file', status: 'running', preview: '' },
    { type: 'tool', id: 'c2', name: 'write_file', status: 'running', preview: '' },
  ];
  const out = settleToolPart(parts, 'write_file', true, '已写入 random1.txt', 'c1');
  assert.equal(out[0].status, 'ok');
  assert.equal(out[0].preview, '已写入 random1.txt');
  assert.equal(out[1].status, 'running');
});

// git 面板逐行「提交归属」：未提交 > stash > 最近回滚 > 已提交 > 未跟踪
test('ownBadge：工作区未提交文件标未提交', () => {
  const dirty = new Set(['a.java', 'new.txt']);
  assert.equal(ownBadge(true, 'a.java', dirty, new Set(), new Set()), '未提交');
  assert.equal(ownBadge(false, 'new.txt', dirty, new Set(), new Set()), '未提交');
});

test('ownBadge：不在脏集合里按 HEAD 跟踪状态归类', () => {
  // 任务中新建后已在真仓库提交的文件：任务档清单里仍是 '?'，标已提交
  assert.equal(ownBadge(true, 'b.txt', new Set(), new Set(), new Set()), '已提交');
  // 被 ignore / 从未提交进 HEAD 的文件：不能冒充已提交
  assert.equal(ownBadge(false, 'c.txt', new Set(), new Set(), new Set()), '未跟踪');
  assert.equal(ownBadge(true, 'd.txt', new Set(), new Set(['d.txt']), new Set()), 'stash');
  assert.equal(ownBadge(true, 'e.txt', new Set(), new Set(), new Set(['e.txt'])), '回滚');
});

test('ownBadge：当前未提交压过 stash/回滚标签（可操作状态优先）', () => {
  const dirty = new Set(['x.txt']);
  assert.equal(ownBadge(true, 'x.txt', dirty, new Set(['x.txt']), new Set(['x.txt'])), '未提交');
});

test('gitStatusLabel 原有口径不变', () => {
  assert.equal(gitStatusLabel('??'), '未跟踪');
  assert.equal(gitStatusLabel('R100'), '重命名');
  assert.equal(gitStatusLabel(''), '改动');
});
