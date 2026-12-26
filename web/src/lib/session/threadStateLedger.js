// 会话消息状态对账账本（借鉴 yetone/alma `shared/lib/threadStateLedger.ts` 的 P0 不变量）。
//
// 根治经典竞态病根（"流式回复突然消失直到刷新" / "刚发出的消息被在飞的旧快照盖掉" /
// "编辑重发空窗期被后台重拉还原成旧消息"）：
//
// 核心不变量：
//   1. 任何异步拉回的服务端快照，必须在发起请求**之前**记录 `requestedAt`。
//   2. 若目标会话正在流式输出（`streaming === true`），非强制快照一律不得覆盖本地实时消息。
//   3. 若目标会话在 `requestedAt` 之后发生过本地实时写入（`lastLiveWriteAt > requestedAt`），
//      说明该快照已过时，一律拒绝整表覆盖（防止旧快照抹掉新发气泡或流式半截内容）。
//   4. 显式删除/回滚的消息记入 `tombstones`，在飞快照不得将其复活。
//   5. 编辑重发/重新生成空窗期登记 `pendingReplacements`，防止后台刷新抢跑覆盖。

const MAX_SESSIONS = 200;
const MAX_IDS_PER_SESSION = 1000;
const DEFAULT_REPLACEMENT_TTL_MS = 30_000;
const DEFAULT_TOMBSTONE_TTL_MS = 10 * 60_000;

/**
 * @template K, V
 * @param {Map<K, V>} map
 * @param {number} max
 */
function boundMap(map, max) {
  if (map.size <= max) return;
  let drop = map.size - max;
  for (const key of map.keys()) {
    map.delete(key);
    if (--drop <= 0) break;
  }
}

/**
 * 提取一条消息的稳定标识集合（id）；忽略空值。
 * @param {unknown} item
 * @returns {string | null}
 */
function idOf(item) {
  if (typeof item === 'string') return item || null;
  if (item && typeof item === 'object' && 'id' in item) {
    const id = /** @type {{ id?: unknown }} */ (item).id;
    if (typeof id === 'string' && id) return id;
    if (typeof id === 'number') return String(id);
  }
  return null;
}

/**
 * 创建会话消息状态对账账本实例。
 */
export function createThreadStateLedger() {
  /** @type {Map<string, { sessionAt: number, msgAt: Map<string, number> }>} */
  const liveWrites = new Map();
  /** @type {Map<string, Map<string, number>>} */
  const tombstones = new Map();
  /** @type {Map<string, { ids: Set<string>, until: number }>} */
  const pendingReplacements = new Map();

  /**
   * 登记本地实时写入（用户新发消息、SSE 流式增量、本地追加通知/错误/压缩行等）。
   * @param {string} sessionId
   * @param {Array<unknown>} [msgsOrIds]
   * @param {number} [now]
   */
  function markLiveWrite(sessionId, msgsOrIds = [], now = Date.now()) {
    if (!sessionId) return;
    let entry = liveWrites.get(sessionId);
    if (!entry) {
      entry = { sessionAt: now, msgAt: new Map() };
      liveWrites.set(sessionId, entry);
      boundMap(liveWrites, MAX_SESSIONS);
    } else if (now > entry.sessionAt) {
      entry.sessionAt = now;
    }
    if (Array.isArray(msgsOrIds)) {
      for (const item of msgsOrIds) {
        const id = idOf(item);
        if (id) entry.msgAt.set(id, now);
      }
      boundMap(entry.msgAt, MAX_IDS_PER_SESSION);
    }
  }

  /**
   * 查询某会话最近一次本地实时写入时间（ms epoch；从未写入返回 0）。
   * @param {string} sessionId
   * @returns {number}
   */
  function lastLiveWriteAt(sessionId) {
    return liveWrites.get(sessionId)?.sessionAt ?? 0;
  }

  /**
   * 登记显式删除/回滚的消息墓碑，防止在飞旧快照将其复活。
   * @param {string} sessionId
   * @param {Array<unknown>} msgsOrIds
   * @param {number} [now]
   */
  function markTombstones(sessionId, msgsOrIds = [], now = Date.now()) {
    if (!sessionId || !Array.isArray(msgsOrIds) || !msgsOrIds.length) return;
    let set = tombstones.get(sessionId);
    if (!set) {
      set = new Map();
      tombstones.set(sessionId, set);
      boundMap(tombstones, MAX_SESSIONS);
    }
    for (const item of msgsOrIds) {
      const id = idOf(item);
      if (id) set.set(id, now);
    }
    boundMap(set, MAX_IDS_PER_SESSION);
    // 显式删除本身也是一次本地状态变更：阻挡更早发起的旧快照回写
    markLiveWrite(sessionId, [], now);
  }

  /**
   * 登记编辑重发/重试空窗期，保护本地状态不被后台快照抢跑覆写。
   * @param {string} sessionId
   * @param {Array<unknown>} [msgsOrIds]
   * @param {number} [ttlMs]
   * @param {number} [now]
   */
  function markPendingReplacement(
    sessionId,
    msgsOrIds = [],
    ttlMs = DEFAULT_REPLACEMENT_TTL_MS,
    now = Date.now()
  ) {
    if (!sessionId) return;
    const ids = new Set();
    for (const item of msgsOrIds) {
      const id = idOf(item);
      if (id) ids.add(id);
    }
    pendingReplacements.set(sessionId, { ids, until: now + Math.max(1000, ttlMs) });
    boundMap(pendingReplacements, MAX_SESSIONS);
    markLiveWrite(sessionId, [], now);
  }

  /**
   * 解除编辑重发/重试空窗期。
   * @param {string} sessionId
   */
  function clearPendingReplacement(sessionId) {
    if (!sessionId) return;
    pendingReplacements.delete(sessionId);
  }

  /**
   * @param {string} sessionId
   * @param {number} now
   * @returns {boolean}
   */
  function hasPendingReplacement(sessionId, now) {
    const rec = pendingReplacements.get(sessionId);
    if (!rec) return false;
    if (now > rec.until) {
      pendingReplacements.delete(sessionId);
      return false;
    }
    return true;
  }

  /**
   * 会话临时键（如 `@new`）转正为真实 id 时迁移账本记录。
   * @param {string} from
   * @param {string} to
   */
  function rekey(from, to) {
    if (!from || !to || from === to) return;
    if (liveWrites.has(from)) {
      const src = liveWrites.get(from);
      liveWrites.delete(from);
      if (src) {
        const dst = liveWrites.get(to);
        if (!dst || src.sessionAt >= dst.sessionAt) {
          liveWrites.set(to, src);
        }
      }
    }
    if (tombstones.has(from)) {
      const src = tombstones.get(from);
      tombstones.delete(from);
      if (src) tombstones.set(to, src);
    }
    if (pendingReplacements.has(from)) {
      const src = pendingReplacements.get(from);
      pendingReplacements.delete(from);
      if (src) pendingReplacements.set(to, src);
    }
  }

  /**
   * 删除会话时清理账本。
   * @param {string} sessionId
   */
  function clearSession(sessionId) {
    if (!sessionId) return;
    liveWrites.delete(sessionId);
    tombstones.delete(sessionId);
    pendingReplacements.delete(sessionId);
  }

  /**
   * 过滤快照中在 `requestedAt` 之后被显式删掉的墓碑消息。
   * @template T
   * @param {string} sessionId
   * @param {T[]} serverMsgs
   * @param {number} requestedAt
   * @param {number} now
   * @returns {T[]}
   */
  function filterTombstones(sessionId, serverMsgs, requestedAt, now) {
    const set = tombstones.get(sessionId);
    if (!set || set.size === 0) return serverMsgs;
    for (const [id, ts] of set.entries()) {
      if (now - ts > DEFAULT_TOMBSTONE_TTL_MS) set.delete(id);
    }
    if (set.size === 0) return serverMsgs;
    return serverMsgs.filter((m) => {
      const id = idOf(m);
      if (!id) return true;
      const tombAt = set.get(id);
      // 仅过滤在本次请求发起后被删除的消息；更早删除的以服务端权威为准
      return tombAt === undefined || tombAt <= requestedAt;
    });
  }

  /**
   * 权威快照对账：所有服务端 `/api/session` 或 `/api/sessions/open` 返回的消息列表
   * 必须经本函数对账后再写回视图，绝不盲目覆盖实时流状态。
   *
   * @template {{ id?: string, queued?: boolean, streaming?: boolean, role?: string }} T
   * @param {string} sessionId
   * @param {T[]} prevMsgs 本地当前视图消息
   * @param {T[]} serverMsgs 服务端快照重建后的消息
   * @param {number} requestedAt 发起 fetch/apiGet **之前**记录的时间戳（ms epoch）
   * @param {{ streaming?: boolean, force?: boolean, now?: number }} [opts]
   * @returns {{ messages: T[], applied: boolean, reason: 'authoritative' | 'streaming' | 'stale_snapshot' | 'pending_replacement' }}
   */
  function reconcileSnapshot(sessionId, prevMsgs, serverMsgs, requestedAt, opts = {}) {
    const prev = Array.isArray(prevMsgs) ? prevMsgs : [];
    const incoming = Array.isArray(serverMsgs) ? serverMsgs : [];
    const now = typeof opts.now === 'number' ? opts.now : Date.now();
    const force = !!opts.force;
    const isStreaming = !!opts.streaming || prev.some((m) => m && m.streaming === true);

    // 规则 1：正在流式输出时，非强制快照绝不覆盖本地状态
    if (!force && isStreaming) {
      return { messages: prev, applied: false, reason: 'streaming' };
    }

    // 规则 2：编辑重发/重试空窗期内，阻挡后台快照抢跑覆写
    if (!force && hasPendingReplacement(sessionId, now)) {
      return { messages: prev, applied: false, reason: 'pending_replacement' };
    }

    // 规则 3：发起快照请求之后发生过本地实时写入 → 快照已过时，拒绝覆盖
    const lastLive = lastLiveWriteAt(sessionId);
    if (!force && prev.length > 0 && lastLive > requestedAt) {
      return { messages: prev, applied: false, reason: 'stale_snapshot' };
    }

    // 规则 4：快照为权威新视图，剥除请求期间新立的墓碑，并保留本地尚未出队的 queued 气泡
    const cleaned = filterTombstones(sessionId, incoming, requestedAt, now);
    const localQueued = prev.filter((m) => m && m.queued === true);
    if (localQueued.length > 0) {
      const merged = cleaned.slice();
      for (const q of localQueued) {
        const qid = idOf(q);
        if (!qid || !merged.some((m) => idOf(m) === qid)) {
          merged.push(q);
        }
      }
      return { messages: merged, applied: true, reason: 'authoritative' };
    }

    return { messages: cleaned, applied: true, reason: 'authoritative' };
  }

  return {
    markLiveWrite,
    lastLiveWriteAt,
    markTombstones,
    markPendingReplacement,
    clearPendingReplacement,
    rekey,
    clearSession,
    reconcileSnapshot,
  };
}

/** 全局默认单例：供 App.svelte / sessionController / streamController / messageActionsController 共用。 */
export const threadLedger = createThreadStateLedger();
