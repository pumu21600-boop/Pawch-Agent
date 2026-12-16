export const MAX_CACHED_SESSIONS = 6;
export const MAX_CACHED_PREVIEWS = 12;

export function touchMapKey(map, key, value) {
  const next = {};
  for (const k of Object.keys(map || {})) {
    if (k !== key) next[k] = map[k];
  }
  next[key] = value;
  return next;
}

export function pruneSessionMsgs(map, protectedKeys, maxKeep = MAX_CACHED_SESSIONS) {
  const keys = Object.keys(map || {});
  if (keys.length <= maxKeep) return map;
  const keepSet = new Set(protectedKeys || []);
  let toDrop = keys.length - maxKeep;
  const out = {};
  for (const k of keys) {
    if (toDrop > 0 && !keepSet.has(k)) {
      toDrop--;
      continue;
    }
    out[k] = map[k];
  }
  return out;
}

export function prunePreviewCache(map, openTabs, maxKeep = MAX_CACHED_PREVIEWS) {
  const keys = Object.keys(map || {});
  if (keys.length <= maxKeep) return map;
  const openSet = new Set(openTabs || []);
  let toDrop = keys.length - maxKeep;
  const out = {};
  for (const k of keys) {
    const entry = map[k];
    const isProtected = openSet.has(k) || !!(entry && entry.editing);
    if (toDrop > 0 && !isProtected) {
      toDrop--;
      continue;
    }
    out[k] = entry;
  }
  return out;
}
