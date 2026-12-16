import test from 'node:test';
import assert from 'node:assert/strict';
import {
  touchMapKey,
  pruneSessionMsgs,
  prunePreviewCache,
} from '../src/lib/session/memoryCache.js';

test('touchMapKey moves updated key to MRU tail', () => {
  const m = touchMapKey({ a: [1], b: [2], c: [3] }, 'a', [10]);
  assert.deepEqual(Object.keys(m), ['b', 'c', 'a']);
  assert.deepEqual(m.a, [10]);
});

test('pruneSessionMsgs evicts oldest unprotected sessions past limit', () => {
  const m = { s1: [1], s2: [2], s3: [3], s4: [4], s5: [5] };
  const pruned = pruneSessionMsgs(m, ['s1', '@new'], 3);
  assert.deepEqual(Object.keys(pruned), ['s1', 's4', 's5']);
});

test('prunePreviewCache keeps open tabs and editing drafts', () => {
  const m = {
    'a.js': { content: 'a', editing: false },
    'b.js': { content: 'b', editing: true },
    'c.js': { content: 'c', editing: false },
    'd.js': { content: 'd', editing: false },
    'e.js': { content: 'e', editing: false },
  };
  const pruned = prunePreviewCache(m, ['a.js'], 3);
  assert.deepEqual(Object.keys(pruned), ['a.js', 'b.js', 'e.js']);
});
