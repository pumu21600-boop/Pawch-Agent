// 聊天展示层的纯逻辑：流式分段、历史合并、工具人话化。
//
// 为什么要单独成模块（2026-10-30 UI 轮）：
// - 一轮回复在事实源里是「一步一条 assistant」，前端展示是一条气泡；合并/分段规则
//   一错就会出现「重启后工具调用被拆成 N 个气泡」这类回归（10-30 已踩过一次）。
// - 本模块不碰 DOM，可直接用 Node 内置 test runner 单测（web/test/chat.test.mjs），
//   前端此前没有单测框架，这一层是最值得先钉死的纯逻辑。
//
// 数据形状（parts，按**真实发生顺序**）：
//   { type: 'thinking', text, ms, done }
//   { type: 'content', text }
//   { type: 'tool', toolIndex, id, name, args, status: 'running'|'ok'|'fail', preview }
// 旧消息没有 parts 时由 messageParts() 用 thinking/content/tools 兜底。

import { fileTypeIconSvg } from './fileIcons.js';
export { fileTypeIconSvg };

/// 「3 分 47 秒」/「27 秒」；不到 1 秒显示 1 秒（别给 0 秒这种怪数字）
export function fmtDurCn(ms) {
  const s = Math.max(1, Math.round((ms || 0) / 1000));
  if (s < 60) return `${s} 秒`;
  const m = Math.floor(s / 60);
  const r = s % 60;
  return r ? `${m} 分 ${r} 秒` : `${m} 分`;
}

/// 只有标点/空白/分隔符的「思考」分片。部分渠道会在正文后补一个 "." 的 reasoning
/// 分片，若当成新思考段会凭空多出一个空思考块（2026-10-30 真机实测截图）。
/// 注意只在**开新段**时丢弃；已有思考段里的小标点是句子的正常组成，照常拼接。
export function isNoiseThinking(text) {
  const t = String(text || '').trim();
  if (!t) return true;
  return /^[\p{P}\p{Z}\s]+$/u.test(t);
}

/// 思考分片：紧挨着同一段思考就续写，遇到正文/工具就开新段
export function appendThinking(parts, text) {
  if (!text) return parts || [];
  const arr = (parts || []).slice();
  const last = arr[arr.length - 1];
  if (last && last.type === 'thinking' && !last.done) {
    arr[arr.length - 1] = { ...last, text: last.text + text };
  } else if (!isNoiseThinking(text)) {
    arr.push({ type: 'thinking', text, ms: 0, done: false });
  }
  return arr;
}

/// 本段思考结束（正文到达 / 工具调用 / 轮收尾）：把阶段跨度记到这一段上
export function settleThinking(parts, ms) {
  if (!parts || !parts.length) return parts || [];
  let idx = -1;
  for (let i = parts.length - 1; i >= 0; i--) {
    if (parts[i].type === 'thinking' && !parts[i].done) {
      idx = i;
      break;
    }
  }
  if (idx < 0) return parts;
  const arr = parts.slice();
  arr[idx] = { ...arr[idx], ms: (arr[idx].ms || 0) + Math.max(0, ms || 0), done: true };
  return arr;
}

/// 正文分片：紧挨着同一段正文就续写（工具/思考之后是新的一段）
export function appendContent(parts, text) {
  if (!text) return parts || [];
  const arr = (parts || []).slice();
  const last = arr[arr.length - 1];
  if (last && last.type === 'content') {
    arr[arr.length - 1] = { ...last, text: last.text + text };
  } else {
    arr.push({ type: 'content', text });
  }
  return arr;
}

/// 新增一个工具段。toolIndex 与消息的 tools 数组下标一致（折叠状态沿用旧键）
export function addToolPart(parts, tool) {
  const arr = (parts || []).slice();
  arr.push({
    type: 'tool',
    toolIndex: tool.toolIndex ?? 0,
    id: tool.id || '',
    name: tool.name || '?',
    args: tool.args || '',
    status: tool.status || 'running',
    preview: tool.preview || '',
    adds: null,
    dels: null,
  });
  return arr;
}

/// 审批记录挂到工具段上（审批卡不钉在气泡顶部，已决定的
/// 记录回到时间线里它发生的位置——即触发它的那个工具卡下面）。
/// approval_request 紧跟 tool_call 到达：优先挂最后一个同名且没挂过审批的工具段，
/// 找不到再退最后一个没挂过的；都找不到就原样返回（调用方以返回值是否变化判断 inFlow）。
export function attachApprovalToToolPart(parts, appr) {
  if (!parts || !appr) return parts || [];
  const arr = parts.slice();
  for (let i = arr.length - 1; i >= 0; i--) {
    const p = arr[i];
    if (p.type === 'tool' && p.name === appr.tool && !p.approval) {
      arr[i] = { ...p, approval: appr };
      return arr;
    }
  }
  for (let i = arr.length - 1; i >= 0; i--) {
    if (arr[i].type === 'tool' && !arr[i].approval) {
      arr[i] = { ...arr[i], approval: appr };
      return arr;
    }
  }
  return parts;
}

/// 审批决定回填：按审批 id 更新工具段上的快照（没命中就原样返回，保持引用稳定）
export function settleApprovalOnParts(parts, id, decided) {
  if (!parts) return parts || [];
  let hit = false;
  const arr = parts.map((p) => {
    if (p.type === 'tool' && p.approval && p.approval.id === id) {
      hit = true;
      return { ...p, approval: { ...p.approval, decided } };
    }
    return p;
  });
  return hit ? arr : parts;
}

/// 工具参数收口：把执行前的完整参数同步到展示层 parts。
/// 流式 tool_call_args 有节流（新增 ≥32 字节或 ≥250ms 才发），末尾一小段可能从没发过；
/// 执行循环再发 ToolCall 时才是完整参数——只更新 m.tools 会让按参数解析的展示
/// （todo 清单卡）一直拿着半截 JSON 解析失败，直到重开会话才恢复（2026-11-03 真机实测）。
/// 优先按 toolIndex 精确匹配（并行同名调用不串段），没有就退最后一个同名 running 段。
export function settleToolArgs(parts, toolIndex, name, args) {
  if (!parts || !parts.length) return parts || [];
  const arr = parts.slice();
  let hit = -1;
  if (typeof toolIndex === 'number') {
    for (let i = arr.length - 1; i >= 0; i--) {
      const p = arr[i];
      if (p.type === 'tool' && p.toolIndex === toolIndex) { hit = i; break; }
    }
  }
  if (hit < 0) {
    for (let i = arr.length - 1; i >= 0; i--) {
      const p = arr[i];
      if (p.type === 'tool' && p.name === name && p.status === 'running') { hit = i; break; }
    }
  }
  if (hit < 0) return parts;
  arr[hit] = { ...arr[hit], args: args || '' };
  return arr;
}

/// 工具结果前缀 `[pawch-diff +A -D] ` 或 `[pawch-diff +A -D #id] `（write_file/edit_file 的结果）：
/// 前端画行尾 +A -D，并在点击时按 diffId 展示该步真实改动；预览文本去掉前缀；老会话没有前缀就不显示。
const DIFF_PREFIX = /^\[pawch-diff \+(\d+) -(\d+)(?: #([a-zA-Z0-9_-]+))?\] /;
export function parseToolStats(text) {
  const s = String(text || '');
  const m = DIFF_PREFIX.exec(s);
  if (!m) return { adds: null, dels: null, diffId: null, text: s };
  return { adds: Number(m[1]), dels: Number(m[2]), diffId: m[3] || null, text: s.slice(m[0].length) };
}

/// 工具结果到达：优先按 call_id 匹配（同名并行调用不串段），无 id 时退最后一个同名 running
export function settleToolPart(parts, name, ok, preview, id) {
  if (!parts || !parts.length) return parts || [];
  const arr = parts.slice();
  const st = parseToolStats(preview);
  let hit = -1;
  if (id) {
    for (let i = arr.length - 1; i >= 0; i--) {
      const p = arr[i];
      if (p.type === 'tool' && p.id === id && p.status === 'running') { hit = i; break; }
    }
  }
  if (hit < 0) {
    for (let i = arr.length - 1; i >= 0; i--) {
      const p = arr[i];
      if (p.type === 'tool' && p.name === name && p.status === 'running') { hit = i; break; }
    }
  }
  if (hit >= 0) {
    const p = arr[hit];
    arr[hit] = { ...p, status: ok ? 'ok' : 'fail', preview: st.text, adds: st.adds, dels: st.dels, diffId: st.diffId };
  }
  return arr;
}

/// 降级链换渠道重试：按服务端给的字符数，从尾部裁掉 content/thinking
export function trimParts(parts, kind, n) {
  if (!parts || !n) return parts || [];
  let remain = n;
  const arr = parts.slice();
  for (let i = arr.length - 1; i >= 0 && remain > 0; i--) {
    if (arr[i].type !== kind) continue;
    const text = arr[i].text || '';
    const cut = Math.min(remain, text.length);
    remain -= cut;
    const left = text.slice(0, text.length - cut);
    if (left) arr[i] = { ...arr[i], text: left };
    else arr.splice(i, 1);
  }
  return arr;
}

/// 从落盘的一条 assistant 消息生成 parts。
/// 一步内的顺序按「思考 → 正文 → 工具调用」——正文通常是调工具前的说明。
export function partsFromStoredMessage(m) {
  const parts = [];
  if (m.reasoning_content && !isNoiseThinking(m.reasoning_content)) {
    parts.push({ type: 'thinking', text: m.reasoning_content, ms: m.reasoning_ms || 0, done: true });
  }
  if (m.content) parts.push({ type: 'content', text: m.content });
  (m.tool_calls || []).forEach((tc, i) => {
    parts.push({
      type: 'tool',
      toolIndex: i,
      id: tc.id || '',
      name: tc.function?.name || '?',
      args: tc.function?.arguments || '',
      status: 'ok',
      preview: '',
      adds: null,
      dels: null,
    });
  });
  return parts;
}

/// 旧形状（没有 parts）兜底：思考 → 工具 → 正文（与旧版展示一致）
export function legacyParts(m) {
  const parts = [];
  if (m.thinking) parts.push({ type: 'thinking', text: m.thinking, ms: m.thinkMs || 0, done: true });
  (m.tools || []).forEach((t, i) => {
    parts.push({
      type: 'tool',
      toolIndex: i,
      id: t.id || '',
      name: t.name || '?',
      args: t.args || '',
      status: t.status || 'ok',
      preview: t.preview || '',
      adds: t.adds ?? null,
      dels: t.dels ?? null,
    });
  });
  if (m.content) parts.push({ type: 'content', text: m.content });
  return parts;
}

/// 取消息的 parts（模板/合并统一入口）
export function messageParts(m) {
  return m.parts && m.parts.length ? m.parts : legacyParts(m);
}

/// 合并同一轮多步 assistant 的 stats：token 与生成耗时累加，ttft 取平均，元信息取最新。
/// 与「使用统计」面板按整轮/整会话累加后再算缓存命中率与输出速度保持同一口径。
export function mergeTurnStats(prev, next) {
  if (!prev) return next || null;
  if (!next) return prev;
  const numOrNull = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
  const sumField = (k) => {
    const a = numOrNull(prev[k]);
    const b = numOrNull(next[k]);
    if (a == null && b == null) return prev[k] !== undefined ? prev[k] : next[k];
    return (a ?? 0) + (b ?? 0);
  };
  const out = {
    ...prev,
    ...next,
    model: next.model || prev.model,
    config: next.config || prev.config,
    provider_id: next.provider_id || prev.provider_id,
    requests: (numOrNull(prev.requests) ?? 1) + (numOrNull(next.requests) ?? 1),
  };
  for (const k of ['prompt_tokens', 'completion_tokens', 'cached_tokens', 'decode_ms', 'gen_ms']) {
    const v = sumField(k);
    if (v !== undefined) out[k] = v;
  }
  const pSum = numOrNull(prev._ttft_sum) ?? numOrNull(prev.ttft_ms);
  const pN = numOrNull(prev._ttft_n) ?? (pSum != null ? 1 : 0);
  const nSum = numOrNull(next._ttft_sum) ?? numOrNull(next.ttft_ms);
  const nN = numOrNull(next._ttft_n) ?? (nSum != null ? 1 : 0);
  const totN = pN + nN;
  if (totN > 0) {
    const totSum = (pSum ?? 0) + (nSum ?? 0);
    out._ttft_sum = totSum;
    out._ttft_n = totN;
    out.ttft_ms = Math.round(totSum / totN);
  }
  return out;
}

/// 同一轮连续 assistant 并成一个气泡。落盘一步一条是事实源，展示层合并。
/// 合并规则：content/thinking 拼接、tools 依序合并、parts 依序拼接并重排 toolIndex、
/// thinkMs 累加；stats 按整轮累加（token/耗时相加、ttft 平均、元信息取收尾）；
/// workMs 取收尾那条；ts/id 留第一条。
/// 引导消息（steered 用户消息）对合并**透明**（2026-10-31 实测：引导在会话文件里
/// 是真 user——模型上下文需要它，落盘不动；但展示层不能让它把同一轮拆成两半）。
/// 折叠成 {type:'steer'} part 插进两段 parts 的**边界**——标记就显示在引导发生的
/// 位置（不该挪到轮顶）。后面没等到 assistant 的原样保留。
/// 打断（interrupted）是真用户气泡，照旧拆分。
export function mergeAssistantRun(list) {
  const out = [];
  let pending = []; // 待插入的引导标记（steered user）或轮中压缩标记（compact_marker）
  let breakRun = false; // 后台任务/子代理唤醒边界：前后助手回复各自独立成气泡，避免重启后折叠吞掉正文
  const takeParts = () => {
    const parts = pending.map((s) =>
      s.kind === 'compact_marker'
        ? { type: 'compact', id: s.id, text: s.content, state: s.state || 'done' }
        : { type: 'steer', text: s.content, ts: s.ts }
    );
    pending = [];
    return parts;
  };
  const flushPending = () => {
    for (const s of pending) out.push(s);
    pending = [];
  };
  for (const m of list) {
    if (m.role === 'system' && m.kind === 'wake_break') {
      flushPending();
      breakRun = true;
      continue;
    }
    if ((m.role === 'user' && m.steered) || (m.role === 'system' && m.kind === 'compact_marker')) {
      pending.push(m);
      continue;
    }
    const prev = out[out.length - 1];
    if (m.role === 'assistant' && prev && prev.role === 'assistant' && !breakRun) {
      const prevTools = prev.tools || [];
      const prevParts = (prev.parts && prev.parts.length ? prev.parts : legacyParts(prev)).map((p) => ({ ...p }));
      const steerParts = takeParts();
      const mergedParts = [...prevParts, ...steerParts];
      for (const p of m.parts && m.parts.length ? m.parts : legacyParts(m)) {
        mergedParts.push(
          p.type === 'tool' ? { ...p, toolIndex: prevTools.length + (p.toolIndex || 0) } : { ...p }
        );
      }
      out[out.length - 1] = {
        ...prev,
        content: (prev.content || '') + (m.content || ''),
        thinking: (prev.thinking || '') + (m.thinking || ''),
        tools: [...prevTools, ...(m.tools || [])],
        parts: mergedParts,
        thinkMs: (prev.thinkMs || 0) + (m.thinkMs || 0),
        workMs: m.workMs || prev.workMs,
        stats: mergeTurnStats(prev.stats, m.stats),
      };
    } else if (m.role === 'assistant') {
      breakRun = false;
      const steerParts = takeParts();
      const own = m.parts && m.parts.length ? m.parts.map((p) => ({ ...p })) : legacyParts(m);
      out.push(steerParts.length ? { ...m, parts: [...steerParts, ...own] } : m);
    } else {
      breakRun = false;
      flushPending();
      out.push(m);
    }
  }
  flushPending();
  return out;
}

/// 多选删除：把视图上勾选的消息翻成会话文件里的 (role, content) 目标。
/// 视图一气泡 ≠ 文件一条消息：多步回答（带工具）在文件里是若干条 assistant，
/// 工具消息隔在中间，视图把它们合成一个气泡、正文按 parts 分段——每段各发一条
/// 目标，服务端逐条精确删除。简单回答只有一段，行为与整条发送一致。
/// 目标按视图顺序给（勾选顺序是点击顺序，从下往上勾会倒着发，匹配时对不上）；
/// 排队气泡没进文件、纯工具段没有正文，不产生目标。
export function deleteTargetsFromView(list, ids) {
  const arr = list || [];
  const at = new Map(arr.map((m, i) => [m && m.id, i]));
  const picked = (ids || [])
    .filter((id) => at.has(id))
    .sort((a, b) => at.get(a) - at.get(b))
    .map((id) => arr[at.get(id)]);
  const targets = [];
  for (const m of picked) {
    if (m.role === 'user') {
      if (!m.queued) targets.push({ role: 'user', content: m.content || '' });
      continue;
    }
    if (m.role !== 'assistant') continue;
    const parts = m.parts && m.parts.length ? m.parts : legacyParts(m);
    const segs = parts.filter((p) => p && p.type === 'content' && String(p.text || '').trim());
    if (segs.length) {
      for (const p of segs) targets.push({ role: 'assistant', content: String(p.text) });
    } else if (m.content) {
      targets.push({ role: 'assistant', content: m.content });
    }
  }
  return targets;
}

/// 目标消息在会话文件里的「第几条 user 消息」序数（0 基）——回滚/单条删除/编辑重发
/// 按它向服务端定位截断点（删文件里第 N 条 user 及其后）。前提：视图与文件的 user
/// 行一一对应——
/// - 排队气泡没进文件 → 排除；
/// - 引导行在文件里是真 user：实时视图的 steered 用户行数 1；重建视图里它被
///   [mergeAssistantRun] 透明化成 assistant 的 {type:'steer'} part（2026-10-31 展示层
///   拍板，不占行位）→ **part 也要数回来**。漏数 = 序数整体少 1，回滚把前一步连带
///   滚掉（真机 2026-11-08 两次实锤：一次回滚冲掉两轮问答）。
/// 新增「文件有、视图无行」的消息形态时，这里必须同步计入。
export function fileUserIndexOf(list, id) {
  const at = list.findIndex((x) => x && x.id === id);
  if (at < 0) return -1; // 目标已不在当前视图（页面过期/被重建）：调用方必须刷新，不能默认 0
  let n = 0;
  for (let k = 0; k < at; k++) {
    const x = list[k];
    if (x.role === 'user' && !x.queued) n++;
    else if (x.role === 'assistant') {
      for (const p of x.parts || []) if (p && p.type === 'steer') n++;
    }
  }
  return n;
}

/// 刷新/重载恢复排队快照时，剔除**其实已经送达**的条目（2026-11-12 真机）。
/// 快照可能比出队旧：消息在出队时已经作为正式 user 消息发出（会话文件/消息数组
/// 里有它），outbox 里那份却还留着——刷新后铺回一个「排队中」气泡，用户点
/// 「引导/立即发送」就会把同一句话再投一遍（截图里同一问题出现两份的来路）。
/// 判据：同文本、非排队/非引导的正式用户消息，时间戳不早于条目的排队时间
/// （排队在前、送达在后）。排队时间比正式消息晚的保留——那是用户之后又排了
/// 一句同文消息，属于合法重复，不能吞。
export function outboxNotYetSent(items, msgs) {
  const text = (c) => (typeof c === 'string' ? c : Array.isArray(c) ? c.map((p) => (p && p.text) || '').join('') : '');
  const list = msgs || [];
  return (items || []).filter((it) => {
    if (!it || !it.id) return false;
    const t = typeof it.text === 'string' ? it.text : '';
    if (!t) return true;
    return !list.some(
      (m) =>
        m &&
        m.role === 'user' &&
        !m.queued &&
        text(m.content) === t &&
        Number(m.ts || 0) >= Number(it.ts || 0)
    );
  });
}

/// 工具结果回填到历史 parts（按 tool_call_id 精确匹配）
export function inferToolFailed(preview) {
  const s = String(preview || '').trim();
  if (!s) return false;
  if (/^exit=[1-9]\d*\b/.test(s)) return true;
  if (/^exit=\d+\s+timed_out=true\b/.test(s)) return true;
  if (/\[(?:TOOL_OUTCOME_UNKNOWN|TOOL_TIMEOUT|ABORTED_BEFORE_DISPATCH|TOOL_NOT_STARTED)\]/.test(s)) return true;
  if (/^(?:执行中断|执行失败|工具执行失败|工具执行超时|工具错误|参数解析失败|\[错误\]|错误[：:]|Error:|error:)/.test(s)) return true;
  return false;
}

export function attachToolPreview(parts, toolCallId, preview) {
  if (!parts || !toolCallId) return parts || [];
  const idx = parts.findIndex((p) => p.type === 'tool' && p.id === toolCallId);
  if (idx < 0) return parts;
  const arr = parts.slice();
  const st = parseToolStats(preview);
  const failed = inferToolFailed(st.text);
  arr[idx] = {
    ...arr[idx],
    preview: st.text,
    adds: st.adds,
    dels: st.dels,
    diffId: st.diffId,
    status: failed ? 'fail' : arr[idx].status,
  };
  return arr;
}

// —— 任务清单卡 / 提问卡（2026-11-03，ZCode TodoWrite / AskUserQuestion 同款）——

const TODO_STATUS = ['pending', 'in_progress', 'completed'];
const TODO_PRIORITY = ['high', 'medium', 'low'];

/// 解析 todo 工具参数为条目数组：合法 JSON 且 todos 是数组 → 数组（**可能为空**，
/// 空数组=模型清零清单，调用方要区分）；半截 JSON / 没有 todos 键 → null。
function parseTodoList(args) {
  try {
    const v = JSON.parse(args);
    if (!v || !Array.isArray(v.todos)) return null;
    return v.todos
      .filter((t) => t && typeof t.content === 'string' && t.content.trim())
      .map((t) => ({
        content: String(t.content),
        status: TODO_STATUS.includes(t.status) ? t.status : 'pending',
        priority: TODO_PRIORITY.includes(t.priority) ? t.priority : 'medium',
      }));
  } catch {
    return null;
  }
}

/// 解析 todo 工具参数为清单。参数是流式 JSON（可能半截），解析失败或空清单返回
/// null（卡不渲染、dock 不显示）。
export function parseTodoArgs(args) {
  const list = parseTodoList(args);
  return list && list.length ? { todos: list } : null;
}

/// 消息里最后一次 todo 调用的清单（清单语义=最新一次整表替换生效；无则 null）
export function latestTodoRun(parts) {
  const arr = parts || [];
  for (let i = arr.length - 1; i >= 0; i--) {
    const p = arr[i];
    if (p && p.type === 'tool' && p.name === 'todo') {
      const t = parseTodoArgs(p.args);
      if (t) return t;
    }
  }
  return null;
}

/// 最近一次 todo 调用：清单（可能为空数组=清零）+ 判同指纹。指纹=条目内容拼接
/// （**不含状态**）——任务清单 dock 拿它判「是不是一次新的清单调用」：叉掉/手动
/// 收起的手动态只能被跨轮的**新条目**重置，不能被「发了条消息」或「条目只更新了
/// 状态」冲掉（2026-11-13 真机：叉掉后下一条消息又冒出来）。不用消息 id 当指纹：
/// 重建视图（刷新/回滚/对账）会换 id，会把叉掉的手动态误判成新调用。
/// 向前扫到第一份**可解析**的参数为止：半截 JSON 回退上一份完整清单（流式期
/// dock 不能闪没）；显式空清单原样返回（清零语义，调用方负责藏 dock）。
export function latestTodoCall(messages) {
  const arr = messages || [];
  for (let i = arr.length - 1; i >= 0; i--) {
    const m = arr[i];
    if (!m || m.role !== 'assistant') continue;
    const parts = messageParts(m);
    for (let j = parts.length - 1; j >= 0; j--) {
      const p = parts[j];
      if (p && p.type === 'tool' && p.name === 'todo') {
        const todos = parseTodoList(p.args);
        if (todos !== null) return { ref: todos.map((t) => t.content).join('\n'), todos };
      }
    }
  }
  return null;
}

export function latestTodoInMessages(messages) {
  const hit = latestTodoCall(messages);
  return hit && hit.todos.length ? { todos: hit.todos } : null;
}

/// 会话里 agent 写过/改过的文件（按首次出现顺序去重）。
/// 非 git 工作区 / 检查点历史缺失时，产物面板用它兜底列出「这次会话产出过什么」
/// （2026-11-03 真机实测：老会话的检查点没了，产物列表一片空）。
/// 只认 write_file/edit_file 的目标路径；坏参数、工作区外的绝对路径跳过。
export function filesTouchedInMessages(messages, workspaceRoot = '') {
  const ws = String(workspaceRoot || '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  const seen = new Map();
  for (const m of messages || []) {
    if (!m || m.role !== 'assistant') continue;
    for (const p of messageParts(m)) {
      if (!p || p.type !== 'tool' || (p.name !== 'write_file' && p.name !== 'edit_file')) continue;
      let v;
      try {
        v = JSON.parse(p.args);
      } catch {
        continue;
      }
      const raw = v && typeof v.path === 'string' ? v.path.trim() : '';
      if (!raw) continue;
      let path = raw.replace(/\\/g, '/').replace(/^\.\//, '');
      const low = path.toLowerCase();
      if (ws && low.startsWith(ws + '/')) path = path.slice(ws.length + 1);
      else if (/^[a-z]:\//i.test(path) || path.startsWith('/')) continue; // 工作区外绝对路径
      if (!path) continue;
      // .agent/ 是 agent 的临时脚本/诊断区，不算交付产物
      if (path.toLowerCase().startsWith('.agent/')) continue;
      if (!seen.has(path)) seen.set(path, { path, status: 'M', additions: null, deletions: null });
    }
  }
  return [...seen.values()];
}

/// 单条助手回答内工具改动的文件清单（供消息下方可展开改动条使用）。
export function turnChangedFiles(m) {
  if (!m || m.role !== 'assistant') return { files: [], adds: 0, dels: 0 };
  const byPath = new Map();
  for (const p of messageParts(m)) {
    if (!p || p.type !== 'tool') continue;
    const isWrite = p.name === 'write_file' || p.name === 'write';
    const isEdit = p.name === 'edit_file' || p.name === 'edit' || p.name === 'patch';
    if (!isWrite && !isEdit) continue;
    let v;
    try {
      v = typeof p.args === 'string' ? JSON.parse(p.args) : p.args;
    } catch {
      continue;
    }
    const raw = v && typeof v.path === 'string' ? v.path.trim() : '';
    if (!raw) continue;
    const path = raw.replace(/\\/g, '/').replace(/^\.\//, '');
    if (!path || path.toLowerCase().startsWith('.agent/')) continue;
    const adds = Number.isFinite(p.adds) ? p.adds : 0;
    const dels = Number.isFinite(p.dels) ? p.dels : 0;
    const op = {
      name: p.name,
      args: p.args,
      adds,
      dels,
      diffId: p.diffId || null,
    };
    const prev = byPath.get(path);
    if (prev) {
      prev.adds += adds;
      prev.dels += dels;
      if (p.diffId) {
        prev.diffId = p.diffId;
        prev.diffIds.push(p.diffId);
      }
      prev.name = p.name;
      prev.args = p.args;
      prev.ops.push(op);
    } else {
      byPath.set(path, {
        path,
        status: isWrite ? 'A' : 'M',
        adds,
        dels,
        name: p.name,
        args: p.args,
        diffId: p.diffId || null,
        diffIds: p.diffId ? [p.diffId] : [],
        ops: [op],
      });
    }
  }
  const files = [...byPath.values()];
  let adds = 0;
  let dels = 0;
  for (const f of files) {
    adds += f.adds;
    dels += f.dels;
  }
  return { files, adds, dels };
}

/// 提问记录挂到工具段上（答案从提问卡提交后，回到时间线里它发生的位置——
/// 与 attachApprovalToToolPart 同构）。挂到最后一个没挂过记录的 ask 工具段，
/// 挂不上原样返回。
export function attachAskToToolPart(parts, record) {
  if (!parts || !record) return parts || [];
  const arr = parts.slice();
  for (let i = arr.length - 1; i >= 0; i--) {
    const p = arr[i];
    if (p.type === 'tool' && p.name === 'ask' && !p.ask) {
      arr[i] = { ...p, ask: record };
      return arr;
    }
  }
  return parts;
}

/// 提问记录回填：按提问 id 更新工具段上的快照（没命中就原样返回，保持引用稳定）
export function settleAskOnParts(parts, id, payload) {
  if (!parts) return parts || [];
  let hit = false;
  const arr = parts.map((p) => {
    if (p.type === 'tool' && p.ask && p.ask.id === id) {
      hit = true;
      return { ...p, ask: { ...p.ask, ...payload } };
    }
    return p;
  });
  return hit ? arr : parts;
}

/// 流式渲染分块：连续的非正文（思考/工具）合成一个「过程」块，正文独立成块。
/// 这样多步任务按真实顺序呈现：过程 → 说明文字 → 过程 → 最终回答。
/// 引导标记（steer）也是边界：把过程块隔断，渲染成「已引导」行。
export function buildBlocks(parts) {
  const blocks = [];
  let proc = null;
  for (const p of parts || []) {
    // 纯标点思考（渠道补的 "."）不渲染，也不让它单独撑出一个过程块
    if (p.type === 'thinking' && isNoiseThinking(p.text)) continue;
    if (p.type === 'content') {
      // 纯空白正文（模型在工具调用前后常吐的 "\n" / "\n\n"）不渲染、也不打断连续过程块合并
      if (!String(p.text || '').trim()) continue;
      blocks.push({ kind: 'content', text: p.text });
      proc = null;
    } else if (p.type === 'steer') {
      // 引导标记**留在当前过程块内**（与完成态 buildCompletedView 同口径：折叠进
      // items，展开可见、收起随块折叠）——不劈出独立块：流式期间它挂在过程块外
      // 看着像掉队的消息（真机 2026-11-08「引导条抛出去」）。
      if (!proc) {
        proc = { kind: 'process', items: [] };
        blocks.push(proc);
      }
      proc.items.push(p);
    } else {
      if (!proc) {
        proc = { kind: 'process', items: [] };
        blocks.push(proc);
      }
      proc.items.push(p);
    }
  }
  return blocks.filter((b) => b.kind !== 'process' || b.items.length > 0);
}

/// 完成态渲染：整轮的执行过程（思考/工具/中途说明）折成折叠过程块，
/// 只保留最后一段正文作为结语（「任务执行完毕只保留『做好了』下面的结语」）。
/// 引导标记（steer）**跟着过程一起折叠**：留在 items 里保持
/// 真实位置（展开后行体内可见），不把折叠行劈成两半——摘要行出「已引导」小徽标。
export function buildCompletedView(parts) {
  const list = (parts || []).filter(
    (p) => !(p.type === 'thinking' && isNoiseThinking(p.text)) && !(p.type === 'content' && !String(p.text || '').trim())
  );
  let finalIdx = -1;
  for (let i = list.length - 1; i >= 0; i--) {
    if (list[i].type === 'content') {
      finalIdx = i;
      break;
    }
  }
  const blocks = [];
  let proc = [];
  const flushProc = () => {
    if (proc.length) blocks.push({ kind: 'process', items: proc });
    proc = [];
  };
  for (let i = 0; i < list.length; i++) {
    const p = list[i];
    if (i === finalIdx) {
      flushProc();
      blocks.push({ kind: 'content', text: p.text });
    } else {
      proc.push(p);
    }
  }
  flushProc();
  return blocks;
}

/// 模板统一入口：流式按真实顺序展开，完成态折叠成「过程 + 结语」
export function buildMessageBlocks(parts, streaming) {
  return streaming ? buildBlocks(parts) : buildCompletedView(parts);
}

/// 完成态有没有「过程」折叠块——决定「已工作」时长显示在哪：
/// 有过程块时并进这一行（2026-10-30 定稿）；纯问答轮（无思考/无工具）没有
/// 过程块，就单独显示同样的行（不可展开），时长不能凭空消失（2026-10-31 真机实测）。
export function completedHasProcess(parts) {
  return buildCompletedView(parts).some((b) => b.kind === 'process');
}

/// 过程块是否还在跑：有执行中的工具，或还有没结算的思考段。
/// 只给「当前这一块」打活点——同一轮里已完成的旧过程块不该继续闪。
export function processIsLive(items) {
  return (items || []).some(
    (i) =>
      (i.type === 'tool' && i.status === 'running') ||
      (i.type === 'thinking' && !i.done) ||
      (i.type === 'compact' && i.state === 'running')
  );
}

/// 过程块的一行说明：「已工作 13 分 42 秒 · 思考 6 分 27 秒 · 9 个工具」
/// workMs 只在完成态传入（把顶部的「已工作」并进这一行，少一行噪音）。
export function processSummary(items, workMs = 0) {
  const list = items || [];
  const thinkMs = list.filter((i) => i.type === 'thinking').reduce((s, i) => s + (i.ms || 0), 0);
  const tools = list.filter((i) => i.type === 'tool').length;
  const bits = [];
  if (workMs > 0) bits.push(`已工作 ${fmtDurCn(workMs)}`);
  if (thinkMs > 0) bits.push(`思考 ${fmtDurCn(thinkMs)}`);
  else if (list.some((i) => i.type === 'thinking')) bits.push('思考');
  if (tools) bits.push(`${tools} 个工具`);
  if (!bits.length) bits.push('执行过程');
  return bits.join(' · ');
}

// —— 工具行 ——
// 自然中文动作名 + 语义图标 + 精简主语（DSH / Claude 风格）：
// 不把原始 snake_case 工具名或原始 JSON 糊在对话流里，展开详情才看完整参数与输出。
const TOOL_RULES = [
  [/^(write_file|write)$/i, '写入文件', 'write'],
  [/^(edit_file|edit)$/i, '修改文件', 'edit'],
  [/^(read_file|read)$/i, '读取文件', 'read'],
  [/^read_page$/i, '读取文件', 'read_page'],
  [/^index$/i, '代码检索', 'search'],
  [/^search$/i, '搜索', 'search'],
  [/^code_index$/i, '索引', 'code_index'],
  [/^(list_dir|list_files|glob|search_files)$/i, '列出', 'folder'],
  [/^(shell|bash|run_command|exec)$/i, '运行命令', 'terminal'],
  [/^web_search$/i, '网页搜索', 'web_search'],
  [/^web_fetch$/i, '网页抓取', 'web_fetch'],
  [/^browser/i, '浏览器操控', 'browser'],
  [/^memory/i, '记忆管理', 'memory'],
  [/^schedule/i, '定时任务', 'calendar'],
  [/^subagent_stop$/i, '停止子代理', 'subagent_stop'],
  [/^spawn_subagent|^subagent/i, '子代理', 'bot'],
  [/^computer/i, '电脑操控', 'screen'],
  [/^android/i, '手机操控', 'android'],
  [/^self_status$/i, '状态查询', 'status'],
  [/^xlsx/i, 'Excel', 'sheet'],
  [/^pptx/i, 'PPT', 'slides'],
  [/^docx/i, 'Word', 'doc'],
  [/^pdf/i, 'PDF', 'doc'],
  [/^git/i, 'Git', 'git'],
  [/^mcp__/i, 'MCP', 'mcp'],
  [/^wasm__/i, '插件', 'wasm'],
  [/^read_skill$/i, '读取技能', 'read_skill'],
  [/^skill$/i, '技能', 'skill'],
  [/^plugin$/i, '插件', 'plugin'],
  [/^session$/i, '会话', 'session'],
  [/^settings$/i, '设置', 'settings'],
  [/^manage$/i, '配置管理', 'settings'],
  [/^auto$/i, '界面操控', 'auto'],
  [/^batch$/i, '批量', 'tool'],
  [/^todo$/i, '任务清单', 'list'],
  [/^task$/i, '后台任务', 'task'],
  [/^ask$/i, '向你提问', 'help'],
];

const BROWSER_ACTION_LABELS = {
  navigate: '打开网页',
  new_tab: '新建标签',
  close: '关闭标签',
  close_browser: '关闭浏览器',
  click: '点击',
  fill: '填写',
  type: '输入',
  press: '按键',
  scroll: '滚动',
  hover: '悬停',
  select: '选择',
  check: '勾选',
  drag: '拖拽',
  upload_file: '上传文件',
  screenshot: '截图',
  snapshot: '查看页面',
  get_state: '查看页面',
  page_text: '读页面',
  element_info: '查元素',
  list: '标签列表',
  switch: '切换标签',
  activate_tab: '切换标签',
  preview_file: '预览',
  reload: '刷新',
  back: '返回',
  forward: '前进',
  wait_for: '等待页面',
  evaluate: '执行脚本',
  batch: '批量操作',
  get_errors: '查报错',
  get_dialog: '查弹窗',
  handle_dialog: '处理弹窗',
  set_viewport: '调视口',
  capabilities: '查看能力',
};

const COMPUTER_ACTION_LABELS = {
  screen_size: '获取屏幕尺寸',
  screenshot: '截取屏幕',
  cursor: '读取光标',
  windows: '窗口列表',
  find: '查找控件',
  focus: '聚焦窗口',
  launch: '启动应用',
  click: '点击屏幕',
  double_click: '双击屏幕',
  right_click: '右键点击',
  move: '移动鼠标',
  drag: '拖拽鼠标',
  scroll: '滚动屏幕',
  type: '输入文本',
  key: '按下按键',
  hotkey: '按下快捷键',
  wait: '等待',
};

const GIT_ACTION_LABELS = {
  status: '查看 Git 状态',
  diff: '查看改动',
  log: '查看提交记录',
  show: '查看提交详情',
  commit: '提交代码',
  branch: '管理分支',
  checkout: '切换分支',
  switch: '切换分支',
  add: '暂存改动',
  stash: '暂存草稿',
  push: '推送代码',
  pull: '拉取代码',
  fetch: '获取远程更新',
  merge: '合并分支',
  rebase: '变基分支',
  reset: '重置改动',
  tag: '管理标签',
};

function formatDisplayUrl(raw) {
  const s = cleanSubject(raw || '');
  if (!s) return '';
  if (!/^https?:\/\//i.test(s)) return s;
  try {
    const u = new URL(s);
    const host = u.host.replace(/^www\./i, '');
    const rest = (u.pathname === '/' ? '' : u.pathname) + u.search;
    const out = (host + rest).replace(/\/$/, '');
    return out.length > 90 ? out.slice(0, 90) + '…' : out;
  } catch {
    return s.replace(/^https?:\/\/(?:www\.)?/i, '').replace(/\/$/, '');
  }
}

const SUBJECT_KEYS = [
  'path',
  'file_path',
  'file',
  'filename',
  'target',
  'command',
  'cmd',
  'query',
  'question',
  'url',
  'pattern',
  'action',
  'title',
  'task',
  'prompt',
  'name',
];

export function parseArgs(args) {
  if (args && typeof args === 'object') return args;
  if (typeof args !== 'string' || !args.trim()) return null;
  try {
    const v = JSON.parse(args);
    return v && typeof v === 'object' ? v : null;
  } catch {
    return null;
  }
}

function cleanSubject(v) {
  return String(v).replace(/\s+/g, ' ').trim();
}

// 半截 JSON 主语提取：流式参数从名字到达到流完还有好几秒，完整 JSON.parse 一直
// 失败，行上只剩一截原始 JSON 碎片冻在 110 字上（真机 2026-11-07「一直执行中，
// 请求和结果最后闪现」）。按主语键从参数串里抽值，让行尽早显示干净的主语（如
// 路径）并随流补全：先认已闭引号的完整值；都没有就认**正在写**的值（没闭引号），
// 主语跟着流一个字一个字长出来——「请求内容也是流式的」。
function partialSubject(raw) {
  if (!raw) return null;
  for (const k of SUBJECT_KEYS) {
    const m = raw.match(new RegExp('"' + k + '"\\s*:\\s*"((?:[^"\\\\]|\\\\.)*)"'));
    if (m && m[1].trim()) {
      let v;
      try { v = JSON.parse('"' + m[1] + '"'); } catch { v = m[1]; }
      return cleanSubject(v);
    }
  }
  // 值还在流（引号没闭）：抓到哪算哪，下一片 SSE 会更长
  for (const k of SUBJECT_KEYS) {
    const m = raw.match(new RegExp('"' + k + '"\\s*:\\s*"((?:[^"\\\\]|\\\\.)*)$'));
    if (m && m[1].trim()) {
      let v;
      try { v = JSON.parse('"' + m[1] + '"'); } catch { v = m[1]; }
      return cleanSubject(v);
    }
  }
  return null;
}

function subjectOf(args) {
  const o = parseArgs(args);
  if (!o) {
    const raw = typeof args === 'string' ? args : '';
    const partial = partialSubject(raw);
    if (partial) return partial.length > 110 ? partial.slice(0, 110) + '…' : partial;
    const fallback = cleanSubject(raw);
    return fallback.length > 110 ? fallback.slice(0, 110) + '…' : fallback;
  }
  // ask 多题形状（2026-11-25）：主语取第一题题面；只认顶层 question 会让整行空掉
  if (Array.isArray(o.questions) && o.questions.length) {
    const q0 = o.questions[0];
    if (q0 && typeof q0.question === 'string' && q0.question.trim()) {
      const s = cleanSubject(q0.question);
      return s.length > 110 ? s.slice(0, 110) + '…' : s;
    }
  }
  for (const k of SUBJECT_KEYS) {
    const v = o[k];
    if (typeof v === 'string' && v.trim()) {
      const s = cleanSubject(v);
      return s.length > 110 ? s.slice(0, 110) + '…' : s;
    }
  }
  for (const v of Object.values(o)) {
    if (typeof v === 'string' && v.trim() && v.length <= 120 && !v.includes('\n')) {
      return cleanSubject(v);
    }
  }
  return '';
}

function fileBaseName(raw) {
  const s = cleanSubject(raw || '').replace(/[\\/]+$/, '');
  if (!s) return '';
  const parts = s.split(/[\\/]/);
  return parts[parts.length - 1] || s;
}

function fileDirName(raw) {
  const s = cleanSubject(raw || '').replace(/[\\/]+$/, '');
  const idx = Math.max(s.lastIndexOf('/'), s.lastIndexOf('\\'));
  return idx > 0 ? s.slice(0, idx) : '';
}

function fileLineRange(o, preview = '') {
  if (o && typeof o === 'object') {
    const s = Number.isFinite(Number(o.start_line)) && Number(o.start_line) > 0 ? Math.floor(Number(o.start_line)) : null;
    const e = Number.isFinite(Number(o.end_line)) && Number(o.end_line) > 0 ? Math.floor(Number(o.end_line)) : null;
    if (s && e) return s === e ? `#L${s}` : `#L${s}-${e}`;
    if (s) return `#L${s}`;
    if (e) return `#L1-${e}`;
  }
  const text = String(preview || '');
  if (!text) return '';
  const hdr = text.match(/(?:显示第|流式读取第)\s*(\d+)-(\d+)\s*行/);
  if (hdr) return hdr[1] === hdr[2] ? `#L${hdr[1]}` : `#L${hdr[1]}-${hdr[2]}`;
  const totalOnly = text.match(/共\s*(\d+)\s*行/);
  if (totalOnly) return `#L1-${totalOnly[1]}`;
  // 整文件 read_file 默认输出 `1| ...` 编号行：提取首尾行号（截断时带 +）
  let first = null;
  let last = null;
  for (const line of text.split('\n')) {
    const m = line.match(/^\s*(\d+)\|\s?/);
    if (m) {
      const n = Number(m[1]);
      if (first === null) first = n;
      last = n;
    }
  }
  if (first !== null && last !== null) {
    const truncated = /…|截断|\[\s*已溢出|overflow/i.test(text);
    const tail = truncated ? '+' : '';
    return first === last ? `#L${first}${tail}` : `#L${first}-${last}${tail}`;
  }
  return '';
}

/// 从 `search` / `code_index` / 列文件工具的输出里解析出可点击的文件结果列表：
/// 每条返回 `{ path, name, dir, line, snippet, iconSvg }`，用于展开区一键点开右侧预览。
export function parseToolFileEntries(name, args, preview, limit = 60) {
  const n = String(name || '');
  const text = String(preview || '').trim();
  if (!text || text === '（无匹配）' || text === '（无匹配文件）') return [];
  const o = parseArgs(args);
  const entries = [];
  const pushEntry = (rawPath, line = null, snippet = '') => {
    const p = String(rawPath || '').trim().replace(/^\.[\\/]/, '');
    if (!p || p.startsWith('…') || p.startsWith('（') || p.startsWith('(') || p === '--') return;
    if (entries.length >= limit) return;
    entries.push({
      path: p,
      name: fileBaseName(p) || p,
      dir: fileDirName(p),
      line: line && Number.isFinite(Number(line)) ? Number(line) : null,
      snippet: cleanSubject(snippet).slice(0, 120),
      iconSvg: fileTypeIconSvg(p) || toolIcon('read'),
    });
  };

  const isIndexGrep = /^index$/i.test(n) && (!o || !o.action || String(o.action).toLowerCase() === 'grep');
  if (/^search$/i.test(n) || isIndexGrep) {
    // 兼容 rg / 纯 Rust 输出 `src/main.rs:42:...`、Windows 盘符 `C:\repo\a.rs:12:...` 以及历史 `//?/C:/...` UNC 前缀；
    // 即使旧会话/模型参数里残留 files_only:true，只要输出是 path:line:content 格式，仍优先按行匹配拆出干净路径与行号，
    // 避免把整行 `aether-pure.html:398: const ...` 或 `.gitignore:4:*.log` 误当文件名导致图标识别错乱。
    const allowBareFile = !!(o && o.files_only);
    for (const rawLine of text.split('\n')) {
      const line = rawLine.trimEnd().replace(/^(?:\/\/\?\/|\\\\\?\\)/, '');
      const trimmed = line.trim();
      if (!trimmed || trimmed === '--' || trimmed.startsWith('…') || trimmed.startsWith('（')) continue;
      const m = line.match(/^((?:[a-zA-Z]:)?[^:\r\n]+?):(\d+):(.*)$/);
      if (m) {
        pushEntry(m[1], Number(m[2]), m[3]);
      } else if (allowBareFile) {
        pushEntry(trimmed);
      }
    }
    return entries;
  }

  if (/^(list_dir|list_files|glob|search_files)$/i.test(n)) {
    for (const rawLine of text.split('\n')) {
      const line = rawLine.trim();
      if (!line || line.startsWith('…') || line.startsWith('（')) continue;
      if (line.includes('/') || line.includes('\\') || /\.[a-z0-9]{1,8}$/i.test(line)) {
        pushEntry(line);
      }
    }
    return entries;
  }

  if (/^(code_index|index)$/i.test(n)) {
    for (const rawLine of text.split('\n')) {
      const line = rawLine.trim();
      if (!line || line.startsWith('…')) continue;
      const mLine = line.match(/((?:[a-zA-Z]:)?[\w./\\-]+\.[a-zA-Z0-9]{1,10}):(\d+)(?:\b|[:\s])(.*)$/);
      if (mLine) {
        pushEntry(mLine[1], Number(mLine[2]), mLine[3] || '');
        continue;
      }
      const mFile = line.match(/^[-*\s]*((?:[a-zA-Z]:)?[\w./\\-]+\.[a-zA-Z0-9]{1,10})(?:\s+(.*))?$/);
      if (mFile) {
        pushEntry(mFile[1], null, mFile[2] || '');
      }
    }
    return entries;
  }

  return [];
}

function searchMetaSummary(o, preview) {
  const text = String(preview || '').trim();
  const bits = [];
  if (o && !o.files_only) {
    if (Number(o.context_lines) > 0) bits.push(`±${Math.floor(Number(o.context_lines))} 行`);
    else if (Number(o.before_lines) > 0 || Number(o.after_lines) > 0) {
      const b = Math.max(0, Math.floor(Number(o.before_lines) || 0));
      const a = Math.max(0, Math.floor(Number(o.after_lines) || 0));
      bits.push(`-${b}/+${a} 行`);
    }
  }
  if (!text) return bits.join(' · ');
  if (text === '（无匹配）' || text === '（无匹配文件）') {
    bits.push('无匹配');
    return bits.join(' · ');
  }
  let hits = 0;
  for (const rawLine of text.split('\n')) {
    const line = rawLine.replace(/^(?:\/\/\?\/|\\\\\?\\)/, '');
    if (/^(?:[a-zA-Z]:)?[^:\r\n]+?:\d+:/.test(line)) hits += 1;
  }
  if (hits > 0) {
    bits.push(`${hits} 处匹配`);
    return bits.join(' · ');
  }
  if (o && o.files_only) {
    const totalMatch = text.match(/共\s*(\d+)\s*个文件/);
    if (totalMatch) {
      bits.push(`${totalMatch[1]} 个文件`);
    } else {
      const count = text.split('\n').filter((l) => l.trim() && !l.trim().startsWith('…')).length;
      if (count > 0) bits.push(`${count} 个文件`);
    }
    return bits.join(' · ');
  }
  return bits.join(' · ');
}

/// 从 `browser` / `computer` / `android` 工具输出里提取保存的截图路径（支持 `/api/workspace/raw?path=...`、
/// 相对 markdown 图片链接、`截图已保存：...` 及 `全尺寸存 ...` / `全图存 ...` 文本）。
export function extractScreenshotPath(preview) {
  const s = String(preview || '');
  if (!s) return null;
  const rawMatch = s.match(/!\[[^\]]*\]\(\/api\/workspace\/raw\?path=([^)\s]+)\)/);
  if (rawMatch) {
    try { return decodeURIComponent(rawMatch[1]); } catch { return rawMatch[1]; }
  }
  const relMatch = s.match(/!\[[^\]]*\]\(((?:\.agent\/)?screenshots\/[^)\s]+)\)/i);
  if (relMatch) return relMatch[1];
  const savedMatch = s.match(/(?:截图已保存[：:]|全尺寸存|全图存)\s*([^\r\n;；,，）)]+\.(?:png|jpe?g|webp|gif))/i);
  if (savedMatch) return savedMatch[1].trim();
  return null;
}

/// 工具元信息：人话动词 + 目标摘要 + 可点击文件信息 + 图标

export function toolMeta(name, args, preview = '') {
  const n = String(name || '');
  const o = parseArgs(args);
  let label = n || '工具';
  let icon = 'tool';
  for (const [re, cn, ic] of TOOL_RULES) {
    if (re.test(n)) {
      label = cn;
      icon = ic;
      break;
    }
  }
  let subject = subjectOf(args);
  let rawSubject = subject;
  let range = '';
  let meta = '';
  let isFile = false;
  let fileIconSvg = null;
  let inlineFiles = [];
  let extraFilesCount = 0;

  if (/^(read_file|read|write_file|write|edit_file|edit|read_page)$/i.test(n) && subject && !subject.startsWith('{')) {
    isFile = true;
    rawSubject = subject;
    const base = fileBaseName(subject);
    if (base) subject = base;
    if (/^(read_file|read)$/i.test(n)) {
      if (o && Number.isFinite(Number(o.page)) && Number(o.page) > 0) {
        range = `#P${Math.floor(Number(o.page))}`;
      } else {
        range = fileLineRange(o, preview);
      }
    } else if (/^read_page$/i.test(n) && o && Number.isFinite(Number(o.page)) && Number(o.page) > 0) {
      range = `#P${Math.floor(Number(o.page))}`;
    }
    fileIconSvg = fileTypeIconSvg(rawSubject) || toolIcon('read');
  } else if (/^index$/i.test(n) && o) {
    const act = String(o.action || 'grep').toLowerCase();
    if (act === 'grep') {
      label = '代码搜索';
      icon = 'search';
      const q = cleanSubject(o.query || o.pattern || '');
      const scope = cleanSubject(o.path || o.glob || '');
      subject = q || scope || '';
      rawSubject = q && scope ? `${q} (${scope})` : subject;
      if (scope && scope !== '.' && scope !== './' && q) {
        meta = scope;
      }
      const sm = searchMetaSummary(o, preview);
      meta = [meta, sm].filter(Boolean).join(' · ');
    } else {
      icon = 'search';
      const actLabels = { stats: '索引概览', files: '查文件', symbols: '查符号', fts: '索引搜索', search: '索引搜索', sync: '同步索引' };
      label = actLabels[act] || '索引';
      subject = cleanSubject(o.query || o.path || o.ext || o.lang || '');
      rawSubject = subject;
    }
    const hits = parseToolFileEntries(n, args, preview, 30);
    const seen = new Set();
    const uniq = [];
    for (const h of hits) {
      if (seen.has(h.path)) continue;
      seen.add(h.path);
      uniq.push(h);
    }
    inlineFiles = uniq.slice(0, 2);
    extraFilesCount = Math.max(0, uniq.length - inlineFiles.length);
  } else if (/^search$/i.test(n) && o) {
    const q = cleanSubject(o.query || o.pattern || '');
    const scope = cleanSubject(o.path || o.glob || '');
    subject = q || scope || '';
    rawSubject = q && scope ? `${q} (${scope})` : subject;
    if (scope && scope !== '.' && scope !== './' && q) {
      meta = scope;
    }
    const sm = searchMetaSummary(o, preview);
    meta = [meta, sm].filter(Boolean).join(' · ');
    // 行上直接抽出前 2 个命中文件（可一键点进右侧预览）
    const hits = parseToolFileEntries(n, args, preview, 30);
    const seen = new Set();
    const uniq = [];
    for (const h of hits) {
      if (seen.has(h.path)) continue;
      seen.add(h.path);
      uniq.push(h);
    }
    inlineFiles = uniq.slice(0, 2);
    extraFilesCount = Math.max(0, uniq.length - inlineFiles.length);
  } else if (/^code_index$/i.test(n) && o) {
    const act = String(o.action || '').toLowerCase();
    const actLabels = { stats: '索引概览', files: '查文件', symbols: '查符号', search: '索引搜索', sync: '同步索引' };
    if (actLabels[act]) label = actLabels[act];
    subject = cleanSubject(o.query || o.path || o.ext || o.lang || '');
    rawSubject = subject;
    const hits = parseToolFileEntries(n, args, preview, 30);
    const seen = new Set();
    const uniq = [];
    for (const h of hits) {
      if (seen.has(h.path)) continue;
      seen.add(h.path);
      uniq.push(h);
    }
    inlineFiles = uniq.slice(0, 2);
    extraFilesCount = Math.max(0, uniq.length - inlineFiles.length);
  } else if (/^computer$/i.test(n) && o && (typeof o.method === 'string' || typeof o.action === 'string')) {
    const rawAct = typeof o.method === 'string' ? o.method : o.action;
    const act = rawAct.toLowerCase();
    const actLabel = COMPUTER_ACTION_LABELS[act] || rawAct;
    const extra = cleanSubject(o.text || o.title || o.path || o.combo || o.key || o.hotkey || '');
    subject = extra ? `${actLabel} · ${extra}` : actLabel;
    rawSubject = subject;
    const shotPath = extractScreenshotPath(preview);
    if (shotPath) {
      const base = fileBaseName(shotPath);
      const ico = fileTypeIconSvg(shotPath) || toolIcon('read');
      if (act === 'screenshot') {
        isFile = true;
        rawSubject = shotPath;
        subject = base;
        fileIconSvg = ico;
      } else if (!inlineFiles.some((f) => f.path === shotPath)) {
        inlineFiles = [...inlineFiles, { path: shotPath, name: base, dir: '', line: 0, snip: '', iconSvg: ico }];
      }
    }
  } else if (/^android$/i.test(n) && o && (typeof o.method === 'string' || typeof o.action === 'string')) {
    const rawAct = typeof o.method === 'string' ? o.method : o.action;
    const act = rawAct.toLowerCase();
    const extra = cleanSubject(o.text || o.pkg || o.path || o.key || '');
    subject = extra ? `${rawAct} · ${extra}` : rawAct;
    rawSubject = subject;
    const shotPath = extractScreenshotPath(preview);
    if (shotPath) {
      const base = fileBaseName(shotPath);
      const ico = fileTypeIconSvg(shotPath) || toolIcon('read');
      if (act === 'screenshot') {
        isFile = true;
        rawSubject = shotPath;
        subject = base;
        fileIconSvg = ico;
      } else if (!inlineFiles.some((f) => f.path === shotPath)) {
        inlineFiles = [...inlineFiles, { path: shotPath, name: base, dir: '', line: 0, snip: '', iconSvg: ico }];
      }
    }
  } else if (/^browser$/i.test(n) && o && (typeof o.method === 'string' || typeof o.action === 'string')) {
    const rawAct = typeof o.method === 'string' ? o.method : o.action;
    const act = rawAct.toLowerCase();
    if (BROWSER_ACTION_LABELS[act]) label = BROWSER_ACTION_LABELS[act];
    if (act === 'navigate' || act === 'new_tab') {
      rawSubject = cleanSubject(o.url || '');
      subject = rawSubject ? formatDisplayUrl(rawSubject) : '';
    } else if (act === 'close') {
      subject = o.others ? '其他标签页' : o.all ? '全部标签页' : cleanSubject(o.tab_id || '');
      rawSubject = subject;
    } else if (act === 'click') {
      subject = cleanSubject(o.text || o.selector || (o.ref != null ? `#${o.ref}` : ''));
      rawSubject = subject;
    } else if (act === 'type' || act === 'fill') {
      subject = cleanSubject(o.text || o.value || o.label || o.selector || '');
      rawSubject = subject;
    } else if (act === 'press') {
      subject = cleanSubject(o.key || '');
      rawSubject = subject;
    } else if (act === 'scroll') {
      subject = cleanSubject(o.direction || '');
      rawSubject = subject;
    } else if (act === 'preview_file') {
      rawSubject = cleanSubject(o.path || '');
      if (rawSubject) {
        isFile = true;
        subject = fileBaseName(rawSubject);
        fileIconSvg = fileTypeIconSvg(rawSubject) || toolIcon('read');
      }
    } else if (act === 'wait_for') {
      subject = cleanSubject(o.text || o.selector || (o.ms ? `${o.ms}ms` : ''));
      rawSubject = subject;
    } else if (act === 'set_viewport') {
      subject = cleanSubject(o.preset || '');
      rawSubject = subject;
    } else if (act === 'batch' && Array.isArray(o.actions)) {
      subject = `${o.actions.length} 项操作`;
      rawSubject = subject;
    } else if (
      act === 'screenshot' || act === 'snapshot' || act === 'get_state' ||
      act === 'page_text' || act === 'list' || act === 'reload' ||
      act === 'back' || act === 'forward' || act === 'get_errors' ||
      act === 'close_browser' || act === 'capabilities' || act === 'get_dialog'
    ) {
      subject = '';
      rawSubject = '';
    }
    const shotPath = extractScreenshotPath(preview);
    if (shotPath) {
      const base = fileBaseName(shotPath);
      const ico = fileTypeIconSvg(shotPath) || toolIcon('read');
      if (act === 'screenshot' || (!subject && !isFile)) {
        isFile = true;
        rawSubject = shotPath;
        subject = base;
        fileIconSvg = ico;
      } else if (!inlineFiles.some((f) => f.path === shotPath)) {
        inlineFiles = [...inlineFiles, { path: shotPath, name: base, dir: '', line: 0, snip: '', iconSvg: ico }];
      }
    }
  } else if (/^browser_navigate$/i.test(n)) {
    label = '打开网页';
    if (subject) subject = formatDisplayUrl(subject);
  } else if (/^web_fetch$/i.test(n) && subject) {
    subject = formatDisplayUrl(subject);
  } else if (/^git$/i.test(n) && o && (typeof o.args === 'string' || typeof o.action === 'string')) {
    if (typeof o.args === 'string') {
      const trimmed = o.args.trim();
      const sp = trimmed.indexOf(' ');
      const sub = (sp >= 0 ? trimmed.slice(0, sp) : trimmed).toLowerCase();
      const rest = sp >= 0 ? trimmed.slice(sp + 1).trim() : '';
      if (GIT_ACTION_LABELS[sub]) {
        label = GIT_ACTION_LABELS[sub];
        subject = cleanSubject(rest);
        rawSubject = subject;
      } else {
        subject = cleanSubject(trimmed);
        rawSubject = subject;
      }
    } else {
      const act = o.action.toLowerCase();
      if (GIT_ACTION_LABELS[act]) label = GIT_ACTION_LABELS[act];
      subject = cleanSubject(o.message || o.path || o.branch || '');
      rawSubject = subject;
    }
  } else if (/^subagent$/i.test(n) && o) {
    const act = String(o.action || 'spawn').toLowerCase();
    if (act === 'stop') {
      label = '停止子代理';
      icon = 'bot';
      subject = cleanSubject(o.label || o.dispatch || (o.all ? '全部子代理' : ''));
      rawSubject = subject;
    } else if (act === 'list') {
      label = '查看子代理';
      icon = 'bot';
      subject = '';
      rawSubject = '';
    } else {
      label = '子代理';
      icon = 'bot';
      subject = cleanSubject(o.label || o.task || '');
      if (subject.length > 80) subject = subject.slice(0, 80) + '…';
      rawSubject = subject;
      if (String(o.isolation || '').toLowerCase() === 'worktree') {
        meta = 'worktree';
      }
    }
  } else if (/^manage$/i.test(n) && o) {
    const dom = String(o.domain || '').toLowerCase();
    const act = String(o.action || '').toLowerCase();
    if (dom === 'settings') {
      icon = 'settings';
      label = '设置';
      subject = cleanSubject(act);
    } else if (dom === 'skill') {
      icon = 'settings';
      if (act === 'read') {
        label = '读取技能';
        subject = cleanSubject(o.ref ? `${o.name || ''} / ${o.ref}` : o.name || '');
      } else {
        label = '技能';
        subject = cleanSubject(o.name || act);
      }
    } else if (dom === 'plugin') {
      icon = 'settings';
      label = '插件';
      subject = cleanSubject(o.name || act);
    } else if (dom === 'mcp') {
      icon = 'settings';
      label = 'MCP';
      subject = cleanSubject(o.name || o.id || (o.server && o.server.name) || act);
    } else if (dom === 'schedule') {
      icon = 'settings';
      label = '定时任务';
      subject = cleanSubject((o.task && o.task.name) || o.id || act);
    } else if (dom === 'session') {
      icon = 'settings';
      label = '会话';
      subject = cleanSubject(o.title || o.id || act);
    }
    rawSubject = subject;
  } else if (/^todo$/i.test(n) && o && Array.isArray(o.todos)) {
    subject = `${o.todos.length} 项任务`;
    rawSubject = subject;
  } else if (/^(shell|bash|run_command|exec)$/i.test(n) && subject) {
    // shell 的多行命令：压成一行，保留可读的第一段；统一使用 shell 图标，不再切 Git 图标
    const flat = subject.replace(/\s+/g, ' ').trim();
    subject = flat.length > 90 ? flat.slice(0, 90) + '…' : flat;
    rawSubject = subject;
  }

  return {
    label,
    subject,
    rawSubject,
    range,
    meta,
    isFile,
    fileIconSvg,
    inlineFiles,
    extraFilesCount,
    icon,
    iconSvg: toolIcon(icon),
  };
}

/// 参数按 JSON 展开（失败就原样）；超长只截预览，避免 50KB 的 write_file 参数
/// 把展开面板撑爆（完整内容本来也不适合在气泡里读）。
export function prettyArgs(args, limit = 6000) {
  if (args == null || args === '') return '';
  let out;
  if (typeof args === 'object') {
    try {
      out = JSON.stringify(args, null, 2);
    } catch {
      out = String(args);
    }
  } else {
    try {
      out = JSON.stringify(JSON.parse(args), null, 2);
    } catch {
      out = String(args);
    }
  }
  if (out.length > limit) {
    return out.slice(0, limit) + `\n…（已截断，共 ${out.length} 字符）`;
  }
  return out;
}

/// 静态 SVG（只来自本模块的固定字符串，不含任何用户输入）
export function toolIcon(kind) {
  const wrap = (body) =>
    `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
  switch (kind) {
    case 'write':
      return wrap('<path d="M4 20l1-4.5L15.5 5a2.1 2.1 0 0 1 3 3L8 18.5zM13.5 7l3 3M13 20h7"/>');
    case 'edit':
      return wrap('<path d="M12 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-6"/><path d="M18.3 2.7a2.1 2.1 0 0 1 3 3L12.2 14.8l-3.7 1 1-3.7Z"/><path d="M16.2 4.8l3 3"/>');
    case 'read':
      return wrap('<path d="M10 21H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7l5 5v2M14 3v5h5M11.5 17.5c1.4-2.5 3.2-3.7 5-3.7s3.6 1.2 5 3.7c-1.4 2.5-3.2 3.7-5 3.7s-3.6-1.2-5-3.7zM16.5 17.5h.01"/>');
    case 'read_page':
      return wrap('<path d="M3 8V5a2 2 0 0 1 2-2h3M16 3h3a2 2 0 0 1 2 2v3M21 16v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3M8 8.5h8M8 12h8M8 15.5h5"/>');
    case 'read_skill':
      return wrap('<path d="M12 7v13.5M3 4.5c4-.5 7 .5 9 2.5 2-2 5-3 9-2.5v13.5c-4-.5-7 .5-9 2.5-2-2-5-3-9-2.5zM6 9l3 .7M6 12.5l3 .7M18 9l-3 .7M18 12.5l-3 .7"/>');
    case 'search':
      return wrap('<circle cx="10.5" cy="10.5" r="7.5"/><path d="M16 16l5 5M9 8l-2.5 2.5L9 13M12 8l2.5 2.5L12 13"/>');
    case 'code_index':
      return wrap('<path d="M6.5 6 2.5 12l4 6M17.5 6l4 6-4 6M9.5 8.5h5M9.5 12h3M9.5 15.5h5"/>');
    case 'folder':
      return wrap('<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>');
    case 'terminal':
      return wrap('<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M7 9l3 3-3 3M13 15h4"/>');
    case 'task':
      return wrap('<rect x="3" y="8" width="14" height="13" rx="2"/><path d="M7 8V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-2M8.5 12v5l4-2.5z"/>');
    case 'web_search':
      return wrap('<path d="M19 10a8 8 0 1 0-9 8.9M3 11h7M11 3c-5 4.5-5 11-.7 15.8M11 3c2 1.8 3.1 3.9 3.4 6.2M19 19l2.5 2.5"/><circle cx="16" cy="16" r="4"/>');
    case 'web_fetch':
      return wrap('<path d="M21 10a9 9 0 1 0-11 10.8M3.5 9h17M3.5 15H10M12 3c-5 5-5 12 0 18M12 3c2 2 3.2 4.5 3.5 7M18 13v8M14.5 17.5 18 21l3.5-3.5"/>');
    case 'globe':
      return wrap('<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.6 2.3 3.9 5.1 3.9 8.5s-1.3 6.2-3.9 8.5c-2.6-2.3-3.9-5.1-3.9-8.5s1.3-6.2 3.9-8.5Z"/>');
    case 'browser':
      return wrap('<path d="M20 10a8.5 8.5 0 1 0-10 10M3 11h9M11 3c-4 4-4 12 0 17M11 3c2 2 3 4.5 3 7M13 13l8.5 3-3.7 1.5-1.5 3.7z"/>');
    case 'memory':
    case 'brain':
      return wrap('<path d="m12.8 3.2 7.2 3.6a1 1 0 0 1 0 1.8l-7.2 3.6a1.8 1.8 0 0 1-1.6 0L4 8.6a1 1 0 0 1 0-1.8l7.2-3.6a1.8 1.8 0 0 1 1.6 0Z"/><path d="m3.8 12.6 7.4 3.7a1.8 1.8 0 0 0 1.6 0l7.4-3.7"/><path d="m3.8 16.8 7.4 3.7a1.8 1.8 0 0 0 1.6 0l7.4-3.7"/>');
    case 'calendar':
      return wrap('<rect x="3.5" y="5" width="17" height="15" rx="2"/><path d="M8 3v4M16 3v4M3.5 10h17"/>');
    case 'bot':
      return wrap('<rect x="3" y="9" width="13" height="11" rx="3"/><path d="M9.5 9V6M7.5 14v1.5M11.5 14v1.5"/><path d="M19 3v6M16 6h6"/>');
    case 'subagent_stop':
      return wrap('<rect x="3" y="9" width="13" height="11" rx="3"/><path d="M9.5 9V6M7.5 14v1.5M11.5 14v1.5"/><rect x="16.5" y="3.5" width="5" height="5" rx="1" fill="currentColor"/>');
    case 'screen':
      return wrap('<rect x="3" y="3" width="18" height="13" rx="2"/><path d="M8.5 21h7M12 16v5M10 6.5l5.5 2.5-2.5 1-1 2.5z"/>');
    case 'android':
      return wrap('<rect x="6" y="2.5" width="12" height="19" rx="2.5"/><path d="M10.5 5.5h3"/><circle cx="12" cy="13.5" r="3"/><path d="M12 13.5h.01"/>');
    case 'status':
      return wrap('<path d="M3 12h4l2.5-7 5 14 2.5-7h4"/>');
    case 'auto':
      return wrap('<path d="M10 20H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v6M13 13l8.5 3-3.7 1.5-1.5 3.7z"/><rect x="6.5" y="6.5" width="8" height="3.5" rx="1.5"/>');
    case 'settings':
      return wrap('<circle cx="12" cy="12" r="3"/><path d="M10.3 2.8h3.4l.5 2.5 1.8 1 2.4-.8 1.7 3-1.9 1.7v3.6l1.9 1.7-1.7 3-2.4-.8-1.8 1-.5 2.5h-3.4l-.5-2.5-1.8-1-2.4.8-1.7-3 1.9-1.7v-3.6L3.9 8.5l1.7-3 2.4.8 1.8-1z"/>');
    case 'session':
      return wrap('<path d="M14 9a2 2 0 0 1-2 2H6l-3 3V5a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2Z"/><path d="M18 9h1a2 2 0 0 1 2 2v10l-3-3h-7a2 2 0 0 1-2-2v-1"/>');
    case 'skill':
      return wrap('<path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/><path d="M10 2v7l2.5-1.8L15 9V2"/>');
    case 'plugin':
      return wrap('<path d="M20.5 7.8a1.8 1.8 0 0 0-.9-1.55l-6.7-3.85a1.8 1.8 0 0 0-1.8 0L4.4 6.25a1.8 1.8 0 0 0-.9 1.55v8.4a1.8 1.8 0 0 0 .9 1.55l6.7 3.85a1.8 1.8 0 0 0 1.8 0l6.7-3.85a1.8 1.8 0 0 0 .9-1.55Z"/><path d="m3.8 7.1 8.2 4.7 8.2-4.7M12 21.6V11.8"/>');
    case 'wasm':
      return wrap('<path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/>');
    case 'mcp':
    case 'plug':
      return wrap('<path d="M12 21.5v-4.5"/><path d="M9 8V3M15 8V3"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>');
    case 'sheet':
      return wrap('<rect x="3.5" y="4" width="17" height="16" rx="2"/><path d="M3.5 9h17M9 9v11M15 9v11"/>');
    case 'slides':
      return wrap('<rect x="3.5" y="4" width="17" height="12" rx="2"/><path d="M12 16v4M8.5 20h7"/>');
    case 'doc':
      return wrap('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8Z"/><path d="M14 3v5h5M9 13h6M9 16.5h4"/>');
    case 'git':
      return wrap('<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="8" r="2.5"/><path d="M6 8.5v7M18 10.5c0 4.5-4 5.5-9.5 6.5"/>');
    case 'list':
      return wrap('<path d="M3.5 6 5 7.5l3-3M3.5 12 5 13.5l3-3M11 6h10M11 12h10M11 18h10"/><circle cx="5.5" cy="18" r="1.8"/>');
    case 'help':
      return wrap('<path d="M21 11.5a8.5 8.5 0 0 1-12.5 7.5L3 21l2-5.5A8.5 8.5 0 1 1 21 11.5zM9.8 9.2a2.3 2.3 0 1 1 3.3 2.1c-.7.4-1.1.8-1.1 1.6M12 16h.01"/>');
    default:
      return wrap('<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.4 2.4-2.4-2.4Z"/>');
  }
}

// —— 引用 token 高亮（composer 浮层与用户气泡同一套，2026-11-15 阶段 C 自 App 迁入）：
// /能力、@文件 画强调色；escape-first，正文纯文本可用 {@html}。
  const COMPOSER_REF_RE = /(^|\s)([/@][^\s]+)/g;
  function escHtml(s) {
    return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  }
  // 引用 token 是否在正文里、且落在行首/空白边界上。
  export function refTokenPresent(text, token) {
    const s = String(text || '');
    if (!token) return false;
    let at = s.indexOf(token);
    while (at >= 0) {
      const before = at === 0 || /\s/.test(s[at - 1]);
      const after = at + token.length >= s.length || /\s/.test(s[at + token.length]);
      if (before && after) return true;
      at = s.indexOf(token, at + 1);
    }
    return false;
  }
  // 只保留输入框里还在的「菜单插入」token（手动删掉/改字后不再算引用）。
  export function pruneRefTokens(tokens, text) {
    return (tokens || []).filter((t) => t && refTokenPresent(text, t));
  }
  // 正文里所有形如 /能力、@上下文的 token（编辑旧消息/气泡着色用）。
  export function tokensIn(text) {
    const s = String(text || '');
    const re = /(^|\s)([/@][^\s]+)/g;
    const out = [];
    let m;
    while ((m = re.exec(s))) out.push(m[2]);
    return [...new Set(out)];
  }
  // tokens=null：所有 /、@ token 都上色（气泡历史着色）；
  // tokens=[...]：只有从菜单插入的那几个算引用整块，手打的 /、@ 保持普通文字。
  export function highlightComposer(text, tokens = null) {
    const s = text || '';
    const allow = tokens ? new Set(tokens) : null;
    let out = '';
    let last = 0;
    COMPOSER_REF_RE.lastIndex = 0;
    let m;
    while ((m = COMPOSER_REF_RE.exec(s))) {
      const tok = m[2];
      if (allow && !allow.has(tok)) continue;
      const start = m.index + m[1].length;
      out += escHtml(s.slice(last, start)) + `<span class="ref">${escHtml(tok)}</span>`;
      last = start + tok.length;
    }
    out += escHtml(s.slice(last));
    return out;
  }

  // 发出去之后也要保留颜色：用户气泡里的 /技能、@引用 用同一套
  // token 规则与强调色重绘。正文是纯文本，highlightComposer 里已 escape-first，可用 {@html}。
  export function userMsgHtml(content) {
    return highlightComposer(typeof content === 'string' ? content : String(content ?? ''));
  }

// 在 [start,end) 处插入引用文本（/能力、@文件）。
// 引用 token 只有落在**空白边界**上才会被 highlightComposer 识别成整段并上色；
// 光标紧贴正文（如「帮我看看」末尾）直接插入会粘成「帮我看看/pdf」——既不是
// 独立一段，也不会变色。这里在紧贴非空白字符时补一个前导空格，返回新文本和
// 光标位置（纯函数，单测覆盖）。
export function insertRefAt(text, start, end, insert) {
  const s = Math.max(0, Math.min(start ?? (text || '').length, (text || '').length));
  const e = Math.max(s, Math.min(end ?? s, (text || '').length));
  const t = text || '';
  let add = insert || '';
  if (/^[/@]/.test(add) && s > 0 && !/\s/.test(t[s - 1])) add = ' ' + add;
  return { value: t.slice(0, s) + add + t.slice(e), caret: s + add.length };
}

// 「@会话」引用 token（2026-11-30）：和 @文件 一样插进输入框，作为整段橙色引用。
// 标题去空白、截 12 字（token 不能带空格，否则高亮/解析会断）；重名追加序号。
export function convRefToken(title, id, taken = []) {
  const base = String(title || id || '').replace(/\s+/g, '').slice(0, 12) || '对话';
  let token = `@对话·${base}`;
  let n = 2;
  while (taken.includes(token)) token = `@对话·${base}${n++}`;
  return token;
}

// 发送时只带「输入框里还留着 token」的会话引用：用户把 @会话 删掉 = 不引用。
// 引用回答（chip，无 token）不受影响。
export function usedConvs(convs, text) {
  return (convs || []).filter(
    (cv) => cv && (cv.kind === 'quote' || !cv.token || (text || '').includes(cv.token))
  );
}

// 正文里的 @会话 token 与引用条目配对（2026-11-30）：引用块从会话文件恢复时
// 只有标题/正文，没有 token 字段——按标题推出的 token 在正文里找回（同标题多条
// 按出现顺序配）。不配对的话编辑/恢复后既显示 token 又显示 chip，等于重复引用。
export function bindConvTokens(convs, text) {
  const s = String(text || '');
  const tokens = [...s.matchAll(/@对话·[^\s]+/g)].map((m) => m[0]);
  const used = new Set();
  // 同标题多条：序号小的优先配给靠前的条目（token 生成顺序就是选取顺序）
  const rank = (t, base) => {
    if (t === base) return 1;
    const n = parseInt(t.slice(base.length), 10);
    return Number.isFinite(n) ? n : 1e9;
  };
  return (convs || []).map((cv) => {
    if (!cv || typeof cv !== 'object') return cv;
    if (cv.token) {
      used.add(cv.token);
      return cv;
    }
    if (cv.kind === 'quote') return cv;
    const base = convRefToken(cv.title, '');
    const cands = tokens.filter((t) => !used.has(t) && t.startsWith(base));
    if (!cands.length) return cv;
    cands.sort((a, b) => rank(a, base) - rank(b, base));
    const hit = cands[0];
    used.add(hit);
    return { ...cv, token: hit };
  });
}

// 气泡上的引用 chip：@会话 已经作为橙色 token 画在消息正文里，不再重复挂
// 「对话 · 标题」；引用回答（quote）与旧消息（正文里没有 @对话· token）照旧显示。
export function bubbleConvTags(content, convs) {
  const hasToken = typeof content === 'string' && content.includes('@对话·');
  return (convs || []).filter((cv) => cv && (cv.kind === 'quote' || !hasToken));
}

/// 回答的正文（收尾态上屏的那一段）：最后一段非空 content。多步任务里的中途说明
/// 折在过程块里，不算「这条回答」——复制与引用都只取用户看到的那段。
export function finalAnswerText(m) {
  const parts = messageParts(m);
  for (let i = parts.length - 1; i >= 0; i--) {
    const p = parts[i];
    if (p.type === 'content' && String(p.text || '').trim()) return p.text;
  }
  return '';
}

/// 引用回答 chip 的短标题：取首个非空行，去掉 markdown 标记（标题符号/强调/行内码/
/// 列表点/链接壳），超长截断。chip 只给人看，发送拼块用的是全文。
export function quoteSnippet(text, n = 30) {
  const line = String(text || '').split('\n').map((l) => l.trim()).find(Boolean) || '';
  const t = line
    .replace(/^#+\s*/, '')
    .replace(/^[-*+]\s+/, '')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|~~|`)/g, '')
    .replace(/[*_]/g, '');
  return t.length > n ? `${t.slice(0, n)}…` : t;
}

/// 引用块（App 的 convBlocks 生成）→ { text, convs }。会话文件里存的是拼好的
/// 全文（模型上下文要它），但气泡只该显示「用户打的那句 + 引用 chip」。刷新、分叉、
/// 重开会话都是从文件重建气泡——2026-11-16 用户实测：分叉后整段他人对话被铺进消息流。
/// convs 里保留 body 原文：编辑重发要按原样拼回去（chip 只读 title）。
/// kind='quote' 是引用某条回答（单条），'conv'/缺省是引用整个对话。
export function splitConvBlocks(text) {
  const s = String(text ?? '');
  const convs = [];
  const omittedMark = '\n（该对话较长，此处只保留了最近部分）';
  const re =
    /\n\n【引用对话：([^\n]*?)】\n([\s\S]*?)\n【引用对话结束】|\n\n【引用回答】\n([\s\S]*?)\n【引用回答结束】/g;
  const cleaned = s.replace(re, (_, title, body, answer) => {
    if (answer !== undefined) {
      // 同一会话里同索引的多个 quote 靠长度再分一次；id 只给输入区 chip 的移除用
      convs.push({ id: `quote-${convs.length}-${answer.length}`, kind: 'quote', title: quoteSnippet(answer), text: answer });
      return '';
    }
    const omitted = body.endsWith(omittedMark);
    convs.push({ title, text: omitted ? body.slice(0, -omittedMark.length) : body, omitted });
    return '';
  });
  return { text: cleaned, convs: bindConvTokens(convs, cleaned) };
}

/// 会话文件里的用户消息是发送侧拼好的全文：正文 + 末尾一行「/能力 @文件」引用（见 App
/// deliver 的 refText）。刷新/重开后按这一行还原成气泡标签与编辑重发的 chip——
/// 否则能力/上下文标签消失、编辑重发的输入框里也没有它们。
/// 只认「最后一行且全是 /xxx 或 @路径 词」的情形；@对话· 是会话 token，不算。
export function splitRefLine(text) {
  const s = String(text ?? '');
  const idx = s.lastIndexOf('\n');
  const last = (idx >= 0 ? s.slice(idx + 1) : s).trim();
  if (!last) return { text: s, files: [], abilities: [] };
  const words = last.split(/\s+/);
  const isRef = (w) => /^\/[^\s/]+$/.test(w) || (/^@[^\s]+$/.test(w) && !w.startsWith('@对话·'));
  if (!words.every(isRef)) return { text: s, files: [], abilities: [] };
  const files = [];
  const abilities = [];
  for (const w of words) {
    if (w.startsWith('@')) {
      const path = w.slice(1);
      files.push({ path, name: path.split(/[\\/]/).pop() || path });
    } else if (w.startsWith('/mcp__')) {
      abilities.push({ ref: w, name: w.slice(6), kind: 'mcp', icon: '' });
    } else if (w.startsWith('/wasm__')) {
      abilities.push({ ref: w, name: w.slice(7).replace(/__/g, ' / '), kind: 'mcp', icon: '' });
    } else {
      abilities.push({ ref: w, name: w.slice(1), kind: 'skill', icon: '' });
    }
  }
  return { text: idx >= 0 ? s.slice(0, idx) : '', files, abilities };
}

function cleanThinkingLine(s, streaming = false) {
  let out = String(s || '')
    .replace(/^\s*(?:#{1,6}\s+|>\s*|[-*+]\s+)/, '')
    .replace(/\*\*|__|`/g, '')
    .replace(/\s+/g, ' ')
    .trim();
  if (streaming) {
    // 剥掉流式半截 Markdown 标记（如先到半个 `*` 或未收尾的 `###`），避免单帧闪烁
    out = out.replace(/^[*#]+\s*/, '').replace(/[*#]+$/, '').trim();
  }
  return out;
}

/// 思考单行摘要（完成态取首条有效行；兼容既有流式段落首行逻辑）：
/// - 去掉 Markdown 标题/列表/引用前缀与加粗/行内代码符号；
/// - 流式进行中（`streaming === true`）：优先取「最新已收尾段落的首行」，尚在首段时退回当前首行；
/// - 结束后（`streaming === false`）：取第一条非空行作为紧凑预览。
export function thinkingPreviewLine(rawText, streaming = false) {
  const text = String(rawText || '').replace(/\r\n/g, '\n').trim();
  if (!text) return '';
  if (streaming) {
    let summary = '';
    let paragraphStart = 0;
    const sep = /\n(?:[\t ]*\n)+/g;
    while (true) {
      const m = sep.exec(text);
      const paragraphEnd = m === null ? text.length : m.index;
      const nl = text.indexOf('\n', paragraphStart);
      if (nl !== -1 && nl <= paragraphEnd) {
        const cand = cleanThinkingLine(text.slice(paragraphStart, nl), false);
        if (cand) summary = cand;
      }
      if (m === null) break;
      paragraphStart = m.index + m[0].length;
    }
    if (summary) return summary;
  }
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const c = cleanThinkingLine(lines[i], streaming && i === lines.length - 1);
    if (c) return c;
  }
  return '';
}

/// 流式单行思考实时串流文本：
/// - 将多行/多段思考压成连续单行流（段内换行空格衔接、空行分段用 ` · ` 轻隔），
///   配合前端 rAF 横向平滑滑动，彻底消除「锁死在第一行 → 突然跳段 → 结束回弹」的卡顿感；
/// - 超长思考按 1200 字整块裁头（只在超过 3600 字时触发），避免逐字截断破坏平移连贯性。
export function thinkingStreamLine(rawText) {
  const text = String(rawText || '').replace(/\r\n/g, '\n').trim();
  if (!text) return '';
  const paragraphs = text.split(/\n(?:[\t ]*\n)+/);
  const cleanedParas = [];
  for (let pi = 0; pi < paragraphs.length; pi++) {
    const isLastPara = pi === paragraphs.length - 1;
    const lines = paragraphs[pi].split('\n');
    const parts = [];
    for (let li = 0; li < lines.length; li++) {
      const c = cleanThinkingLine(lines[li], isLastPara && li === lines.length - 1);
      if (c) parts.push(c);
    }
    if (parts.length) cleanedParas.push(parts.join(' '));
  }
  const joined = cleanedParas.join(' · ');
  if (joined.length > 3600) {
    const drop = Math.floor((joined.length - 2400) / 1200) * 1200;
    return joined.slice(drop);
  }
  return joined;
}

function processCategoryLabel(item) {
  if (!item) return '其他';
  if (item.type === 'thinking') return '思考';
  if (item.type === 'tool') {
    const n = String(item.name || '');
    if (n === 'browser') return '浏览器';
    if (n === 'read_file' || n === 'read_page') return '读文件';
    if (n === 'write_file' || n === 'edit_file') return '写代码';
    if (n === 'index' || n === 'search' || n === 'code_index') return '搜索';
    if (n === 'web_search' || n === 'web_fetch') return '联网';
    if (n === 'shell' || n === 'git' || n === 'task') return '命令';
    if (n === 'subagent' || n === 'subagent_spawn' || n === 'subagent_stop') return '子代理';
    if (n === 'manage' || n === 'settings' || n === 'skill' || n === 'read_skill' || n === 'plugin' || n === 'session') return '管理';
    if (n === 'computer' || n === 'android') return '操控';
    if (n === 'todo' || n === 'ask') return '协作';
    return '工具';
  }
  return '其他';
}

function summarizeFoldedItems(folded) {
  const counts = new Map();
  for (const it of folded) {
    const cat = processCategoryLabel(it);
    if (cat === '其他') continue;
    counts.set(cat, (counts.get(cat) || 0) + 1);
  }
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 3)
    .map(([k, v]) => `${k} ${v}`)
    .join(' · ');
}

/// 过程块防叠高自动折叠（DSH omission 行风格）：
/// 常规 1~9 条步骤直接平铺不套娃；超过 `threshold`（默认 9）且用户未展开时，
/// 把前面已完成的老步骤折成 1 条对齐的省略行（`展开前面 N 步 · 分类统计`），
/// 底下保留最近 `keepTail`（默认 4）步以及所有正在运行中的步骤。
export function splitProcessItems(items, expanded = false, threshold = 9, keepTail = 4) {
  const list = Array.isArray(items) ? items : [];
  const indexed = list.map((item, origIndex) => ({ item, origIndex }));
  if (list.length <= threshold) {
    return { canFold: false, foldedCount: 0, foldedTitle: '', foldedDetail: '', foldedSummary: '', visible: indexed };
  }
  if (expanded) {
    const collapsedN = Math.max(0, list.length - keepTail);
    const title = `收起前面 ${collapsedN} 步`;
    return {
      canFold: true,
      foldedCount: 0,
      foldedTitle: title,
      foldedDetail: '',
      foldedSummary: title,
      visible: indexed,
    };
  }
  let cut = Math.max(0, list.length - keepTail);
  // 绝不把正在运行中的工具或未结束的思考折进头部隐藏区
  for (let i = 0; i < cut; i++) {
    const it = list[i];
    if (
      (it.type === 'tool' && it.status === 'running') ||
      (it.type === 'thinking' && !it.done)
    ) {
      cut = i;
      break;
    }
  }
  if (cut < 2) {
    return { canFold: false, foldedCount: 0, foldedTitle: '', foldedDetail: '', foldedSummary: '', visible: indexed };
  }
  const folded = list.slice(0, cut);
  const foldedTitle = `展开前面 ${cut} 步`;
  const foldedDetail = summarizeFoldedItems(folded);
  return {
    canFold: true,
    foldedCount: cut,
    foldedTitle,
    foldedDetail,
    foldedSummary: foldedDetail ? `${foldedTitle} · ${foldedDetail}` : foldedTitle,
    visible: indexed.slice(cut),
  };
}

/** 识别后台任务 / 异步子代理完成自动唤醒的内部系统通知（含新版统一头与旧版 `<system-reminder>`）。 */
export function isBgTaskWakeMsg(text) {
  const s = String(text || '');
  return (
    /^\s*\[系统通知\s*-\s*非用户输入\]/.test(s) ||
    /^\s*<system-reminder>\s*后台任务已完成[:：]/.test(s)
  );
}

/** 根据系统通知内容给出简短徽标文案（子代理 / 后台任务 / 系统通知）。 */
export function wakeBadgeLabel(text) {
  const s = String(text || '');
  if (/以下\s*\d+\s*项后台执行已同时完成/.test(s)) return '系统通知';
  if (/子代理(?:已完成|执行失败)[:：]/.test(s)) return '子代理';
  return '后台任务';
}

/** 把后台任务/异步子代理完成唤醒的系统通知压成单行简洁摘要。 */
export function parseBgTaskWakeSummary(text) {
  const s = String(text || '');
  // 1) 并发合批通知
  const batchMatch = s.match(/以下\s*(\d+)\s*项后台执行已同时完成/);
  if (batchMatch) {
    const count = batchMatch[1];
    const items = [];
    const re = /---\s*\[\d+\/\d+\]\s*([^：:]+)[：:]\s*([^（(\r\n]+)/g;
    let m;
    while ((m = re.exec(s)) && items.length < 3) {
      items.push(m[2].trim());
    }
    return items.length ? `${count} 项已完成 · ${items.join('、')}` : `${count} 项后台执行已完成`;
  }
  // 2) 单条异步子代理完成通知
  const subDone = s.match(/子代理已完成[:：]\s*([^（(\r\n]+)(?:[（(]([^）)\r\n]*)[）)])?/);
  if (subDone) {
    const label = subDone[1].trim();
    const meta = subDone[2] ? subDone[2].trim() : '';
    const stMatch = meta.match(/状态=([^，,\s]+)/);
    const durMatch = meta.match(/耗时=([^，,\s]+)/);
    const parts = [label];
    if (stMatch) parts.push(stMatch[1]);
    if (durMatch) parts.push(durMatch[1]);
    return parts.join(' · ');
  }
  const subFail = s.match(/子代理执行失败[:：]\s*([^（(\r\n]+)/);
  if (subFail) {
    return `${subFail[1].trim()} · 执行失败`;
  }
  // 3) 单条后台 shell 任务完成通知（新版统一头 + 旧版 <system-reminder> 共用）
  const idMatch = s.match(/后台任务已完成[:：]\s*([^\s（(]+)(?:[（(]([^）)]*)[）)])?/);
  const statusMatch = s.match(/状态[:：]\s*([^\n\r]+)/);
  const id = idMatch ? idMatch[1].trim() : '';
  const label = idMatch && idMatch[2] ? idMatch[2].trim() : '';
  const status = statusMatch ? statusMatch[1].trim() : '';
  const head = label ? `${id}（${label}）` : id;
  if (head && status) return `${head} · ${status}`;
  return head || status || '已完成';
}
