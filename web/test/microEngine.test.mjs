import test from 'node:test';
import assert from 'node:assert/strict';
import {
  normalizeHex,
  isStableMicroSelector,
  microRuleSaveKey,
  collectFrameMicroRules,
  autoClassTarget,
} from '../src/lib/micro/microEngine.js';

test('normalizeHex normalizes 3/6 digit hex and rejects invalid values', () => {
  assert.equal(normalizeHex('#ABC'), '#aabbcc');
  assert.equal(normalizeHex('f09'), '#ff0099');
  assert.equal(normalizeHex(' #123456 '), '#123456');
  assert.equal(normalizeHex('#12345'), '');
  assert.equal(normalizeHex('red'), '');
});

test('isStableMicroSelector accepts class/id selectors and rejects tag/child chains', () => {
  assert.equal(isStableMicroSelector('.btn.primary'), true);
  assert.equal(isStableMicroSelector('#app'), true);
  assert.equal(isStableMicroSelector('div:nth-of-type(2)'), false);
  assert.equal(isStableMicroSelector('.a > .b'), false);
  assert.equal(isStableMicroSelector(''), false);
});

test('microRuleSaveKey toggles hover suffix idempotently', () => {
  assert.equal(microRuleSaveKey('发送按钮', 'normal'), '发送按钮');
  assert.equal(microRuleSaveKey('发送按钮', 'hover'), '发送按钮 ::hover');
  assert.equal(microRuleSaveKey('发送按钮 ::hover', 'hover'), '发送按钮 ::hover');
  assert.equal(microRuleSaveKey('发送按钮 ::hover', 'normal'), '发送按钮');
});

test('collectFrameMicroRules groups frame-prefixed rules by path', () => {
  const grouped = collectFrameMicroRules({
    normal: { sel: '.a' },
    'frame:/usage.html|卡': { sel: '.card' },
    'frame:/usage.html|字': { sel: '.txt' },
    'frame:/timeline.html|行': { sel: '.row' },
    'frame:bad-no-bar': { sel: '.skip' },
  });
  assert.deepEqual(Object.keys(grouped), ['/usage.html', '/timeline.html']);
  assert.deepEqual(Object.keys(grouped['/usage.html']), ['frame:/usage.html|卡', 'frame:/usage.html|字']);
});

test('autoClassTarget prefers semantic hyphenated class and filters svelte/generic classes', () => {
  const el = { className: 'svelte-abc123 btn primary term-head active' };
  const hit = autoClassTarget(el);
  assert.ok(hit);
  assert.equal(hit.name, 'term-head');
  assert.equal(hit.sel, '.term-head.btn.primary.active');
  assert.equal(autoClassTarget({ className: 'svelte-xyz active row' }), null);
});
