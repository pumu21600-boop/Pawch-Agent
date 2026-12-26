import test from 'node:test';
import assert from 'node:assert/strict';
import { createThreadStateLedger } from '../src/lib/session/threadStateLedger.js';

test('reconcileSnapshot accepts fresh authoritative snapshot when no newer live write exists', () => {
  const ledger = createThreadStateLedger();
  const prev = [{ id: 'm1', role: 'user', content: 'hi' }];
  ledger.markLiveWrite('s1', prev, 1000);

  const server = [
    { id: 'srv-1', role: 'user', content: 'hi' },
    { id: 'srv-2', role: 'assistant', content: 'hello' },
  ];
  const res = ledger.reconcileSnapshot('s1', prev, server, 1500, { now: 1600 });
  assert.equal(res.applied, true);
  assert.equal(res.reason, 'authoritative');
  assert.deepEqual(res.messages, server);
});

test('reconcileSnapshot rejects stale snapshot that predates a live write (prevents message vanish)', () => {
  const ledger = createThreadStateLedger();
  const requestedAt = 1000;
  // 请求发出后，本地收到了用户新消息与流式结果
  const live = [
    { id: 'srv-1', role: 'user', content: 'q1' },
    { id: 'm-new', role: 'user', content: 'q2' },
  ];
  ledger.markLiveWrite('s1', live, 1200);

  // 延迟到达的旧快照只含 q1
  const staleServer = [{ id: 'srv-1', role: 'user', content: 'q1' }];
  const res = ledger.reconcileSnapshot('s1', live, staleServer, requestedAt, { now: 1300 });
  assert.equal(res.applied, false);
  assert.equal(res.reason, 'stale_snapshot');
  assert.deepEqual(res.messages, live);
});

test('reconcileSnapshot never overwrites while streaming is active', () => {
  const ledger = createThreadStateLedger();
  const live = [
    { id: 'u1', role: 'user', content: 'q' },
    { id: 'a1', role: 'assistant', content: 'partial...', streaming: true },
  ];
  const server = [{ id: 'srv-1', role: 'user', content: 'q' }];

  const res = ledger.reconcileSnapshot('s1', live, server, 5000, { streaming: true, now: 5100 });
  assert.equal(res.applied, false);
  assert.equal(res.reason, 'streaming');
  assert.deepEqual(res.messages, live);
});

test('reconcileSnapshot respects pendingReplacement window during edit-and-resend', () => {
  const ledger = createThreadStateLedger();
  const prev = [{ id: 'u1', role: 'user', content: 'edited' }];
  ledger.markPendingReplacement('s1', ['u1'], 10_000, 2000);

  const server = [{ id: 'srv-old', role: 'user', content: 'old' }];
  const blocked = ledger.reconcileSnapshot('s1', prev, server, 2100, { now: 2200 });
  assert.equal(blocked.applied, false);
  assert.equal(blocked.reason, 'pending_replacement');

  ledger.clearPendingReplacement('s1');
  const allowed = ledger.reconcileSnapshot('s1', prev, server, 2300, { now: 2400 });
  assert.equal(allowed.applied, true);
  assert.deepEqual(allowed.messages, server);
});

test('tombstones prevent in-flight snapshot from resurrecting explicitly deleted messages', () => {
  const ledger = createThreadStateLedger();
  const requestedAt = 1000;
  ledger.markTombstones('s1', ['srv-del'], 1100);

  const server = [
    { id: 'srv-keep', role: 'user', content: 'keep' },
    { id: 'srv-del', role: 'assistant', content: 'deleted' },
  ];
  // 显式强制重载也必须剔除 requestedAt 之后被立墓碑的条目
  const res = ledger.reconcileSnapshot('s1', [], server, requestedAt, { force: true, now: 1200 });
  assert.equal(res.applied, true);
  assert.deepEqual(res.messages, [{ id: 'srv-keep', role: 'user', content: 'keep' }]);
});

test('reconcileSnapshot preserves local queued bubbles and rekey transfers state', () => {
  const ledger = createThreadStateLedger();
  ledger.markLiveWrite('@new', [{ id: 'm1' }], 1000);
  ledger.rekey('@new', 'sid-42');
  assert.equal(ledger.lastLiveWriteAt('@new'), 0);
  assert.equal(ledger.lastLiveWriteAt('sid-42'), 1000);

  const prev = [
    { id: 'm1', role: 'user', content: 'q1' },
    { id: 'q-1', role: 'user', content: 'queued followup', queued: true },
  ];
  const server = [
    { id: 'srv-1', role: 'user', content: 'q1' },
    { id: 'srv-2', role: 'assistant', content: 'a1' },
  ];
  const res = ledger.reconcileSnapshot('sid-42', prev, server, 1500, { now: 1600 });
  assert.equal(res.applied, true);
  assert.equal(res.messages.length, 3);
  assert.equal(res.messages[2].id, 'q-1');
  assert.equal(res.messages[2].queued, true);
});
