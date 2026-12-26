import test from 'node:test';
import assert from 'node:assert/strict';
import {
  createWebBrowserController,
  resolveWebModeFrom,
  normalizeWebDeviceMode,
  clampWebViewport,
  computeWebViewportRect,
  webViewportKeyOf,
  clampScrollDelta,
  mapShotClickCoords,
} from '../src/lib/panel/webBrowserController.js';

test('resolveWebModeFrom promotes idle headless state to shell inside Tauri', () => {
  assert.equal(resolveWebModeFrom({ mode: 'headless', running: false }, true), 'shell');
  assert.equal(resolveWebModeFrom({ mode: 'headless', running: true }, true), 'headless');
  assert.equal(resolveWebModeFrom({ mode: 'headless', running: false }, false), 'headless');
  assert.equal(resolveWebModeFrom({ mode: 'shell', running: true }, true), 'shell');
});

test('clampWebViewport and webViewportKeyOf normalize bounds and keys', () => {
  const r = clampWebViewport({ left: 10.4, top: 20.6, width: 100, height: 3000 });
  assert.deepEqual(r, { x: 10, y: 21, w: 200, h: 2400 });
  assert.equal(webViewportKeyOf('tab1', r), 'tab1|10,21|200x2400|auto');
  assert.equal(webViewportKeyOf('tab1', r, 'desktop'), 'tab1|10,21|200x2400|desktop');
});

test('computeWebViewportRect matches 4-mode narrow-sidebar scaling and wide centering', () => {
  assert.equal(normalizeWebDeviceMode('DESKTOP'), 'desktop');
  assert.equal(normalizeWebDeviceMode('invalid'), 'auto');

  const panel = { x: 800, y: 120, w: 420, h: 760 };
  const auto = computeWebViewportRect(panel, 'auto');
  assert.equal(auto.zoom, 1);
  assert.equal(auto.w, 420);

  const desk = computeWebViewportRect(panel, 'desktop');
  assert.equal(desk.x, 800);
  assert.equal(desk.w, 420);
  assert.equal(desk.logicalW, 1280);
  assert.ok(Math.abs(desk.zoom - 420 / 1280) < 1e-6);

  const tab = computeWebViewportRect(panel, 'tablet');
  assert.equal(tab.w, 420);
  assert.equal(tab.logicalW, 820);
  assert.ok(Math.abs(tab.zoom - 420 / 820) < 1e-6);

  const mob = computeWebViewportRect(panel, 'mobile');
  assert.equal(mob.x, 815);
  assert.equal(mob.w, 390);
  assert.equal(mob.zoom, 1);

  const mobNarrow = computeWebViewportRect({ x: 900, y: 120, w: 300, h: 700 }, 'mobile');
  assert.equal(mobNarrow.x, 900);
  assert.equal(mobNarrow.w, 300);
  assert.equal(mobNarrow.logicalW, 390);
  assert.ok(Math.abs(mobNarrow.zoom - 300 / 390) < 1e-6);

  const tabWide = computeWebViewportRect({ x: 100, y: 100, w: 1020, h: 900 }, 'tablet');
  assert.equal(tabWide.x, 200);
  assert.equal(tabWide.w, 820);
  assert.equal(tabWide.zoom, 1);
});

test('clampScrollDelta clamps wheel delta to [-800, 800]', () => {
  assert.equal(clampScrollDelta(1500), 800);
  assert.equal(clampScrollDelta(-1500), -800);
  assert.equal(clampScrollDelta(120), 120);
  assert.equal(clampScrollDelta(0), 0);
});

test('mapShotClickCoords scales screenshot click coordinates to natural size', () => {
  const pos = mapShotClickCoords({ left: 100, top: 50, width: 640, height: 450 }, 1280, 900, 420, 275);
  assert.deepEqual(pos, { x: 640, y: 450 });
});

test('webGo reuses existing blank tab via /navigate and only calls /new when no tab exists', async () => {
  const calls = [];
  let state = {
    webAddress: 'https://example.com',
    webBusy: false,
    webActive: { id: 'blank-1', url: 'about:blank' },
    webNative: true,
    webShotT: 0,
    currentSessionId: 's1',
  };
  const ctrl = createWebBrowserController({
    getState: () => state,
    setState: (patch) => { state = { ...state, ...patch }; },
    webApi: async (path, opts) => {
      calls.push({ path, body: JSON.parse(opts.body) });
      return path === '/api/browser/new' ? { id: 'new-1' } : { ok: true };
    },
    webCloseMenu: () => {},
    loadWebState: async () => {},
    webActivate: () => {},
  });

  // 已有空白页 → 原地导航，不新建标签页
  await ctrl.webGo();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, '/api/browser/navigate');
  assert.equal(calls[0].body.id, 'blank-1');
  assert.equal(calls[0].body.url, 'https://example.com');

  // 无任何标签页 → 新建标签页
  calls.length = 0;
  state.webActive = null;
  await ctrl.webGo();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, '/api/browser/new');
  assert.equal(calls[0].body.url, 'https://example.com');
});
