import test from 'node:test';
import assert from 'node:assert/strict';
import {
  pluginAssetUrl,
  extTip,
  sandboxProbeTip,
  extInitPayloadOf,
} from '../src/lib/plugins/hostBridge.js';

test('pluginAssetUrl encodes plugin name and nested path segments', () => {
  assert.equal(
    pluginAssetUrl('my plugin', 'ui/my file.js'),
    '/plugins/my%20plugin/ui/my%20file.js'
  );
});

test('extTip formats version, dir, wasm tools, and host mount', () => {
  const tip = extTip({
    name: 'demo',
    version: '1.2.0',
    dir: 'plugins/demo',
    tools: [['run'], { name: 'list' }],
    mount: 'ui.js',
  });
  assert.equal(
    tip,
    'v1.2.0\nplugins/demo\n工具: wasm__demo__run、wasm__demo__list\n界面: host 模块 ui.js'
  );
});

test('sandboxProbeTip formats ok/fail markers with details', () => {
  const tip = sandboxProbeTip({
    results: [
      { ok: true, name: 'read', detail: '' },
      { ok: false, name: 'net', detail: 'blocked' },
    ],
  });
  assert.equal(tip, '✓ read\n✗ net：blocked');
});

test('extInitPayloadOf returns normalized host state with optional ext descriptor', () => {
  const payload = extInitPayloadOf(
    {
      appVersion: { version: '2.4.0', root: 'D:\\Pawch Agent' },
      theme: 'dark',
      themeMode: 'system',
      selStyle: 'hl',
      currentSessionId: 's1',
      displayTitle: 'Demo',
    },
    { name: 'foo', title: 'Foo' }
  );
  assert.deepEqual(payload, {
    version: '2.4.0',
    root: 'D:\\Pawch Agent',
    theme: 'dark',
    theme_mode: 'system',
    selStyle: 'hl',
    sessionId: 's1',
    title: 'Demo',
    ext: { name: 'foo', title: 'Foo' },
  });
  assert.equal(extInitPayloadOf({ theme: 'light' }, null).ext, null);
});
