import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

registerHooks({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (e) {
      if (specifier.startsWith('.') && !/\.[a-z0-9]+$/i.test(specifier)) {
        return nextResolve(`${specifier}.ts`, context);
      }
      throw e;
    }
  },
});

const { createRightPanelController } = await import('../src/lib/panel/rightPanelController.ts');

function makePanelHarness(init = {}) {
  const state = {
    rpTabs: init.rpTabs ?? [
      { key: 'artifacts', kind: 'artifacts', title: '产物' },
      { key: 'git', kind: 'git', title: 'git' },
    ],
    rpTab: init.rpTab ?? 'artifacts',
    rightPanelOpen: init.rightPanelOpen ?? true,
    rpAddOpen: init.rpAddOpen ?? false,
    terminalOpen: false,
    rpWidth: 420,
    rpResizing: false,
    rpWebDragSnap: false,
    rpStripEl: null,
    rpPreviewCache: {},
    webNative: false,
    webActive: null,
    webShowShot: false,
    shellModalLive: false,
    webBodyEl: null,
    webShotT: 0,
    winApi: null,
    browserOn: init.browserOn ?? true,
    androidOn: init.androidOn ?? true,
    currentSessionId: 's1',
  };
  const noop = () => {};
  const ctrl = createRightPanelController({
    RP_BUILTIN: [],
    getState: () => state,
    setRpTabs: (v) => { state.rpTabs = v; },
    setRpTab: (v) => { state.rpTab = v; },
    setRpAddOpen: (v) => { state.rpAddOpen = v; },
    setRightPanelOpen: (v) => { state.rightPanelOpen = v; },
    setTerminalOpen: (v) => { state.terminalOpen = v; },
    setRpWidth: noop,
    setRpResizing: noop,
    setRpWebDragSnap: noop,
    setRpPreviewPath: noop,
    setRpPreviewCache: noop,
    setWebShotT: noop,
    setWebViewportKey: noop,
    webSyncViewport: noop,
    setRvBaseline: noop,
    setRvTaskEnd: noop,
    setRvOverview: noop,
    setRvCumBase: noop,
    setRvFiles: noop,
    setRvOpen: noop,
    setRvDiff: noop,
    setRvWarn: noop,
    setRpFiles: noop,
    setRpSelPath: noop,
    setArtMenu: noop,
    setRpArtifactsNote: noop,
    setRpBackfilled: noop,
    setRpWarn: noop,
    setManualBaseline: noop,
    setRpStale: noop,
    setRvStale: noop,
    setRpStaleClosed: noop,
    setRvStaleClosed: noop,
    setRpStaleErr: noop,
    setRvStaleErr: noop,
    tick: async () => {},
    loadArtifacts: noop,
    refreshGitPane: noop,
    loadWebState: noop,
    confirmAsk: async () => true,
    forgetPreviewDraft: noop,
    restorePreviewDraft: noop,
    touchMapKey: (m, k, v) => ({ ...m, [k]: v }),
    prunePreviewCache: (m) => m,
    previewKind: () => 'text',
    previewTruncated: () => false,
    rpOpenExtByName: noop,
  });
  return { state, ctrl };
}

test('closeRpTab keeps panel open and switches to neighbor when other tabs remain', async () => {
  const { state, ctrl } = makePanelHarness();
  await ctrl.closeRpTab('artifacts');
  assert.equal(state.rightPanelOpen, true);
  assert.equal(state.rpTab, 'git');
  assert.deepEqual(state.rpTabs.map((t) => t.key), ['git']);
});

test('closeRpTab auto-collapses right panel when closing the last tab', async () => {
  const { state, ctrl } = makePanelHarness({
    rpTabs: [{ key: 'git', kind: 'git', title: 'git' }],
    rpTab: 'git',
    rightPanelOpen: true,
    rpAddOpen: true,
  });
  await ctrl.closeRpTab('git');
  assert.equal(state.rpTabs.length, 0);
  assert.equal(state.rpTab, '');
  assert.equal(state.rpAddOpen, false);
  assert.equal(state.rightPanelOpen, false);
});

test('closeRpTab auto-collapses right panel when only disabled hidden tabs remain', async () => {
  const { state, ctrl } = makePanelHarness({
    rpTabs: [
      { key: 'web', kind: 'web', title: '浏览器' },
      { key: 'git', kind: 'git', title: 'git' },
    ],
    rpTab: 'git',
    browserOn: false,
    rightPanelOpen: true,
  });
  await ctrl.closeRpTab('git');
  assert.equal(state.rightPanelOpen, false);
  assert.equal(state.rpTab, '');
});
