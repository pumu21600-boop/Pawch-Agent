import test from 'node:test';
import assert from 'node:assert/strict';
import {
  LIVE_STASH_KEY,
  fileDraftKeyOf,
  readStorageMap,
  writeStorageMap,
  pruneFileDrafts,
  computeFileDraftPatch,
  readLiveStashRecord,
  writeLiveStashRecord,
  clearLiveStashRecord,
} from '../src/lib/session/draftStorage.js';

function memStorage() {
  const m = new Map();
  return {
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => m.set(k, String(v)),
    removeItem: (k) => m.delete(k),
  };
}

test('fileDraftKeyOf scopes drafts by workspace and path', () => {
  assert.equal(fileDraftKeyOf('C:\\proj', 'src/a.js'), 'C:\\proj::src/a.js');
  assert.equal(fileDraftKeyOf('', 'README.md'), '::README.md');
});

test('readStorageMap / writeStorageMap handle corrupt JSON gracefully', () => {
  const s = memStorage();
  writeStorageMap(s, 'k', { a: 1 });
  assert.deepEqual(readStorageMap(s, 'k'), { a: 1 });
  s.setItem('k', '{bad');
  assert.deepEqual(readStorageMap(s, 'k'), {});
});

test('pruneFileDrafts keeps latest entry when exceeding budget', () => {
  const map = {
    old: { draft: 'a'.repeat(60), ts: 10 },
    new: { draft: 'b'.repeat(20), ts: 20 },
  };
  const pruned = pruneFileDrafts(map, 60);
  assert.deepEqual(Object.keys(pruned), ['new']);
  assert.deepEqual(pruneFileDrafts(map, 10), {});
});

test('computeFileDraftPatch handles none, matched, fresh restore, and stale restore', () => {
  assert.equal(computeFileDraftPatch(null, 'x').status, 'none');
  assert.equal(computeFileDraftPatch({ draft: 'same', base: 'same' }, 'same').status, 'matched');
  const fresh = computeFileDraftPatch({ draft: 'edited', base: 'orig' }, 'orig');
  assert.equal(fresh.status, 'restore');
  assert.equal(fresh.patch.editNote, '已恢复刷新前未保存的修改');
  const stale = computeFileDraftPatch({ draft: 'edited', base: 'orig' }, 'changed');
  assert.equal(stale.status, 'restore');
  assert.ok(stale.patch.editNote.includes('磁盘上的文件已变化'));
});

test('live stash roundtrip respects session id, TTL, size cap, and clear', () => {
  const s = memStorage();
  assert.equal(writeLiveStashRecord(s, { sid: 's1', ts: 1000, msgs: [{ id: 'm1' }] }), true);
  assert.equal(readLiveStashRecord(s, 's2', 1500), null);
  assert.equal(readLiveStashRecord(s, 's1', 1000 + 11 * 60 * 1000), null);
  assert.equal(readLiveStashRecord(s, 's1', 1500)?.sid, 's1');
  clearLiveStashRecord(s);
  assert.equal(s.getItem(LIVE_STASH_KEY), null);
  assert.equal(writeLiveStashRecord(s, { sid: 's1', ts: 1, msgs: ['x'.repeat(50)] }, 20), false);
});
