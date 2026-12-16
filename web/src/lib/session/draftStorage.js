export const LIVE_STASH_KEY = 'pawchLiveStash';
export const LIVE_SID_KEY = 'pawchLiveSid';
export const COMPOSER_KEY = 'pawchComposerDrafts';
export const FILE_DRAFT_KEY = 'pawchFileDrafts';
export const MAX_STORAGE_BYTES = 2_000_000;
export const LIVE_STASH_TTL_MS = 10 * 60 * 1000;

export function fileDraftKeyOf(workspace, path) {
  return `${workspace || ''}::${path}`;
}

export function readStorageMap(storage, key) {
  try {
    const m = JSON.parse(storage.getItem(key) || '{}');
    return m && typeof m === 'object' ? m : {};
  } catch {
    return {};
  }
}

export function writeStorageMap(storage, key, map) {
  try {
    storage.setItem(key, JSON.stringify(map));
  } catch {
    /* 配额满：本次不落盘 */
  }
}

export function pruneFileDrafts(map, maxLen = MAX_STORAGE_BYTES) {
  const raw = JSON.stringify(map);
  if (raw.length <= maxLen) return map;
  const latest = Object.entries(map).sort((a, b) => (b[1].ts || 0) - (a[1].ts || 0))[0];
  const trimmed = latest ? { [latest[0]]: latest[1] } : {};
  return JSON.stringify(trimmed).length <= maxLen ? trimmed : {};
}

export function computeFileDraftPatch(entry, content) {
  if (!entry || typeof entry.draft !== 'string') return { status: 'none' };
  if (entry.draft === content) return { status: 'matched' };
  const stale = typeof entry.base === 'string' && entry.base !== content;
  return {
    status: 'restore',
    patch: {
      editing: true,
      draft: entry.draft,
      base: content,
      editNote: stale
        ? '磁盘上的文件已变化；这是刷新前未保存的草稿，保存会覆盖磁盘上的新内容'
        : '已恢复刷新前未保存的修改',
    },
  };
}

export function readLiveStashRecord(storage, id, now = Date.now(), ttlMs = LIVE_STASH_TTL_MS) {
  try {
    const raw = storage.getItem(LIVE_STASH_KEY);
    if (!raw) return null;
    const d = JSON.parse(raw);
    if (!d || d.sid !== id || !Array.isArray(d.msgs) || !d.msgs.length) return null;
    if (now - (d.ts || 0) > ttlMs) return null;
    return d;
  } catch {
    return null;
  }
}

export function writeLiveStashRecord(storage, payload, maxLen = MAX_STORAGE_BYTES) {
  try {
    const raw = JSON.stringify(payload);
    if (raw.length > maxLen) return false;
    storage.setItem(LIVE_STASH_KEY, raw);
    return true;
  } catch {
    return false;
  }
}

export function clearLiveStashRecord(storage) {
  try {
    storage.removeItem(LIVE_STASH_KEY);
  } catch {}
}
