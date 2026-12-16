import test from 'node:test';
import assert from 'node:assert/strict';
import {
  resolveWebModeFrom,
  clampWebViewport,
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
  assert.equal(webViewportKeyOf('tab1', r), 'tab1|10,21|200x2400');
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
