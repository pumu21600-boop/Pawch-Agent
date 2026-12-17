import test from 'node:test';
import assert from 'node:assert/strict';
import { ApiError, requestJson, apiGet, apiPost, apiDelete, apiFetchOk } from '../src/lib/api.ts';

function mockFetch(impl) {
  const prev = globalThis.fetch;
  globalThis.fetch = impl;
  return () => {
    globalThis.fetch = prev;
  };
}

test('requestJson parses JSON response and returns payload', async () => {
  const restore = mockFetch(async () => new Response(JSON.stringify({ ok: true, count: 3 }), { status: 200 }));
  try {
    const res = await apiGet('/api/test');
    assert.deepEqual(res, { ok: true, count: 3 });
  } finally {
    restore();
  }
});

test('apiPost sends JSON body and content-type header', async () => {
  let seen = null;
  const restore = mockFetch(async (url, init) => {
    seen = { url, method: init.method, body: init.body, ct: init.headers.get('Content-Type') };
    return new Response(JSON.stringify({ saved: true }), { status: 200 });
  });
  try {
    const res = await apiPost('/api/settings', { theme: 'dark' });
    assert.deepEqual(res, { saved: true });
    assert.equal(seen.method, 'POST');
    assert.equal(seen.ct, 'application/json');
    assert.equal(seen.body, '{"theme":"dark"}');
  } finally {
    restore();
  }
});

test('requestJson throws ApiError with server error message on non-ok JSON', async () => {
  const restore = mockFetch(async () => new Response(JSON.stringify({ error: '权限不足' }), { status: 403 }));
  try {
    await assert.rejects(() => apiDelete('/api/session?id=1'), (err) => {
      assert.ok(err instanceof ApiError);
      assert.equal(err.status, 403);
      assert.equal(err.message, '权限不足');
      return true;
    });
  } finally {
    restore();
  }
});

test('requestJson detects HTML SPA fallback as missing endpoint', async () => {
  const restore = mockFetch(async () => new Response('<!doctype html><html></html>', { status: 200 }));
  try {
    await assert.rejects(() => requestJson('/api/missing', {}, 'missing endpoint'), (err) => {
      assert.ok(err instanceof ApiError);
      assert.equal(err.message, 'missing endpoint');
      return true;
    });
  } finally {
    restore();
  }
});

test('apiFetchOk resolves on 2xx and throws ApiError on error status', async () => {
  const restore = mockFetch(async (url) =>
    url.includes('fail') ? new Response(JSON.stringify({ error: 'bad' }), { status: 400 }) : new Response(null, { status: 204 })
  );
  try {
    const ok = await apiFetchOk('/api/ok');
    assert.equal(ok.status, 204);
    await assert.rejects(() => apiFetchOk('/api/fail'), (err) => err instanceof ApiError && err.status === 400 && err.message === 'bad');
  } finally {
    restore();
  }
});
