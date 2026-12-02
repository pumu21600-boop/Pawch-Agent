import test from 'node:test';
import assert from 'node:assert/strict';
import { cpIdOf, currentBaselineFrom } from '../src/lib/baseline.js';

test('cpIdOf：实时流对象与落盘字符串两种形态', () => {
  assert.equal(cpIdOf({ id: 'abc1234' }), 'abc1234');
  assert.equal(cpIdOf('abc1234'), 'abc1234');
  assert.equal(cpIdOf(null), '');
  assert.equal(cpIdOf({}), '');
});

test('当前轮用户消息上的 cp 直接采用', () => {
  const msgs = [
    { role: 'user', cp: 'old1111' },
    { role: 'assistant', content: 'done' },
    { role: 'user', cp: 'new2222' },
    { role: 'assistant', content: 'working', streaming: true },
  ];
  assert.equal(currentBaselineFrom(msgs), 'new2222');
});

test('新一轮还没拿到 cp 时不许退回上一轮的旧 cp（2026-12-02 实锤）', () => {
  const msgs = [
    { role: 'user', cp: 'old1111' },
    { role: 'assistant', content: 'done' },
    { role: 'user' }, // 本轮刚发，任务起点事件还没到
    { role: 'assistant', content: '', streaming: true },
  ];
  assert.equal(currentBaselineFrom(msgs), '', '旧 cp 属于上一轮，必须让调用方走 API 兜底');
});

test('收尾 summary 的 cp 消息在本轮用户消息之后，要采用', () => {
  const msgs = [
    { role: 'user', cp: 'old1111' },
    { role: 'assistant', content: 'done' },
    { role: 'user' }, // cp 还没挂上也没关系
    { role: 'assistant', content: 'done' },
    { role: 'cp', cp: { id: 'task3333', files: 2 } },
  ];
  assert.equal(currentBaselineFrom(msgs), 'task3333');
});

test('没有用户消息时保持老行为（扫全流）', () => {
  assert.equal(currentBaselineFrom([{ role: 'cp', cp: { id: 'x' } }]), 'x');
  assert.equal(currentBaselineFrom([]), '');
});
