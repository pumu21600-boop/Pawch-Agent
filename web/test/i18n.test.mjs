import test from 'node:test';
import assert from 'node:assert/strict';
import { translateMessage as t } from '../src/lib/i18n.js';

test('i18n dynamic messages: error prefixes and interpolation', () => {
  assert.equal(t('保存失败: 磁盘满'), 'Save failed: 磁盘满');
  assert.equal(t('切换项目失败：找不到目录'), 'Failed to switch project: 找不到目录');
  assert.equal(t('未找到技能「pdf」'), 'Skill "pdf" not found');
  assert.equal(t('compact_percent=120 不在 0–100'), 'compact_percent=120 is outside 0–100');
});

test('i18n dynamic messages: time/process/count', () => {
  assert.equal(t('已工作 7 秒'), 'Worked for 7 s');
  assert.equal(t('3 个工具'), '3 tools');
  assert.equal(t('刚刚'), 'just now');
  assert.equal(t('2 项'), '2 items');
  assert.equal(t('已选 2 / 5'), 'Selected 2 / 5');
});

test('i18n backend business errors map to English', () => {
  assert.equal(t('任务名称不能为空'), 'Task name cannot be empty');
  assert.equal(t('工作区目录不存在: D:/x'), 'Workspace directory not found: D:/x');
  assert.equal(t('入口页 ui.js 不在 files 里'), 'Entry page ui.js is not in files');
  assert.equal(t('MCP 调用超时（125s）'), 'MCP call timed out (125s)');
});

test('i18n backend endpoint errors map without losing details', () => {
  assert.equal(t('Host 不是本机地址: evil.test'), 'Host is not a local address: evil.test');
  assert.equal(t('插件名非法（仅字母数字与 - _ .，且不能是 . 或 ..）'), 'Invalid plugin name (letters, digits, and - _ . only; not . or ..).');
  assert.equal(t('工作区目录不存在: D:/x'), 'Workspace directory not found: D:/x');
});
