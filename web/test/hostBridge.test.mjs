import test from 'node:test';
import assert from 'node:assert/strict';
import {
  pluginAssetUrl,
  extTip,
  sandboxProbeTip,
  extInitPayloadOf,
  createHostBridge,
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

test('syncHostExtInstalls retries cleanly when re-entered during async import (Issue #2)', async () => {
  const prevDoc = globalThis.document;
  globalThis.document = {
    body: {},
    documentElement: { dataset: { theme: 'dark' } },
    head: { appendChild() {} },
    createElement() { return { style: {}, remove() {} }; },
    querySelector() { return null; },
  };
  try {
    let installCount = 0;
    let releaseFirst;
    let importCalls = 0;
    const bridge = createHostBridge({
      getState: () => ({
        extList: [{ name: 'demo', ok: true, enabled: true, install: 'install.js' }],
        currentSessionId: 's1',
        workspace: 'w1',
      }),
      setState: () => {},
      importModule: () => {
        importCalls += 1;
        if (importCalls === 1) {
          return new Promise((resolve) => {
            releaseFirst = () => resolve({ install: () => { installCount += 1; } });
          });
        }
        return Promise.resolve({ install: () => { installCount += 1; } });
      },
    });

    const p1 = bridge.syncHostExtInstalls();
    const p2 = bridge.syncHostExtInstalls();
    await p2;
    releaseFirst();
    await p1;
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(installCount, 1);
    assert.equal(bridge.hostExtInstalls.has('demo'), true);
  } finally {
    globalThis.document = prevDoc;
  }
});
