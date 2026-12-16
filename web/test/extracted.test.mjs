import test from 'node:test';
import assert from 'node:assert/strict';
import {
  CSS_RULES_KIND,
  buildCssRulesPayload,
  parseCssRulesText,
  summarizeCssRules,
} from '../src/lib/cssRules.js';
import { fitImageBounds, inferAttachmentMime } from '../src/lib/attachments.js';

test('cssRules parses full payload, legacy map, plain css, and rejects broken json', () => {
  const payload = buildCssRulesPayload({
    customCss: '.app { color: red; }',
    microTweaks: { a: { sel: '.btn', props: {} }, bad: { noSel: true } },
  });
  assert.equal(payload.type, CSS_RULES_KIND);
  assert.equal(summarizeCssRules(payload), '微调 2 条 + 手写 CSS');

  const full = parseCssRulesText(JSON.stringify(payload));
  assert.equal(full.error, undefined);
  assert.equal(full.overwriteMicro, true);
  assert.equal(full.count, 1);
  assert.equal(full.css, '.app { color: red; }');

  const legacy = parseCssRulesText(JSON.stringify({ k: { sel: '.chat' } }));
  assert.equal(legacy.overwriteMicro, true);
  assert.equal(legacy.count, 1);

  const plain = parseCssRulesText('.composer { border-radius: 16px; }');
  assert.equal(plain.overwriteMicro, false);
  assert.equal(plain.tweaks, null);

  const bad = parseCssRulesText('{bad json');
  assert.ok(bad.error);
});

test('attachments infers media mime and scales oversized image bounds', () => {
  assert.equal(inferAttachmentMime('clip.mp4', ''), 'video/mp4');
  assert.equal(inferAttachmentMime('voice.m4a', 'application/octet-stream'), 'audio/m4a');
  assert.equal(inferAttachmentMime('photo.png', 'image/png'), 'image/png');
  assert.equal(inferAttachmentMime('bin.dat', ''), 'application/octet-stream');

  assert.deepEqual(fitImageBounds(3072, 1536, 1536), { w: 1536, h: 768 });
  assert.deepEqual(fitImageBounds(800, 600, 1536), { w: 800, h: 600 });
});
