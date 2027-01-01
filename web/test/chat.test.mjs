import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  appendThinking,
  settleThinking,
  appendContent,
  addToolPart,
  settleToolArgs,
  settleToolPart,
  trimParts,
  partsFromStoredMessage,
  mergeAssistantRun,
  buildBlocks,
  buildCompletedView,
  buildMessageBlocks,
  completedHasProcess,
  isNoiseThinking,
  processSummary,
  processIsLive,
  toolMeta,
  parseToolFileEntries,
  isBgTaskWakeMsg,
  parseBgTaskWakeSummary,
  wakeBadgeLabel,
  fileTypeIconSvg,
  prettyArgs,
  fmtDurCn,
  attachApprovalToToolPart,
  settleApprovalOnParts,
  parseTodoArgs,
  latestTodoRun,
  latestTodoInMessages,
  latestTodoCall,
  filesTouchedInMessages,
  attachAskToToolPart,
  settleAskOnParts,
  fileUserIndexOf,
  deleteTargetsFromView,
  outboxNotYetSent,
  splitConvBlocks,
  finalAnswerText,
  quoteSnippet,
  insertRefAt,
  convRefToken,
  usedConvs,
  bubbleConvTags,
  bindConvTokens,
  highlightComposer,
  pruneRefTokens,
  refTokenPresent,
  tokensIn,
} from '../src/lib/chat.js';

test('insertRefAt：引用紧贴正文插入要补前导空格（否则不成段、不上色）', () => {
  // 光标停在「帮我看看」末尾点 /pdf：必须变成「帮我看看 /pdf」，引用才是独立一段
  assert.deepEqual(insertRefAt('帮我看看', 4, 4, '/pdf '), { value: '帮我看看 /pdf ', caret: 10 });
  // 前面已有空白（或行首）：原样插入，不重复补空格
  assert.deepEqual(insertRefAt('帮我看看 ', 5, 5, '/pdf '), { value: '帮我看看 /pdf ', caret: 10 });
  assert.deepEqual(insertRefAt('', 0, 0, '@a.md '), { value: '@a.md ', caret: 6 });
  assert.deepEqual(insertRefAt('看\n', 2, 2, '/pdf '), { value: '看\n/pdf ', caret: 7 });
  // 非引用文本（技能模板等普通插入）不加空格
  assert.deepEqual(insertRefAt('你好', 2, 2, '世界'), { value: '你好世界', caret: 4 });
  // 选中一段替换：按起点前一个字符判断
  assert.deepEqual(insertRefAt('前文旧词', 2, 4, '/pdf '), { value: '前文 /pdf ', caret: 8 });
});

test('splitConvBlocks：文件里的引用对话块还原成 chip，正文只留用户原话', () => {
  const one = '帮我看下这个\n\n【引用对话：甲对话】\n用户: 问题一\n\n助手: 回答一\n【引用对话结束】';
  const r1 = splitConvBlocks(one);
  assert.equal(r1.text, '帮我看下这个');
  assert.equal(r1.convs.length, 1);
  assert.equal(r1.convs[0].title, '甲对话');
  assert.equal(r1.convs[0].omitted, false);
  assert.equal(r1.convs[0].text, '用户: 问题一\n\n助手: 回答一');

  // 多段 + 长对话截断标记
  const two =
    '看这两个\n\n【引用对话：甲】\nA\n【引用对话结束】\n\n【引用对话：乙】\nB\n（该对话较长，此处只保留了最近部分）\n【引用对话结束】';
  const r2 = splitConvBlocks(two);
  assert.equal(r2.text, '看这两个');
  assert.deepEqual(r2.convs.map((c) => c.title), ['甲', '乙']);
  assert.equal(r2.convs[1].omitted, true);
  assert.equal(r2.convs[1].text, 'B');

  // 没有块：原样返回，不动用户自己打的字
  assert.deepEqual(splitConvBlocks('普通一句'), { text: '普通一句', convs: [] });
  assert.deepEqual(splitConvBlocks(''), { text: '', convs: [] });
});

test('splitConvBlocks：引用回答块还原成 quote chip，可与引用对话混排', () => {
  const s =
    '解释一下这段\n\n【引用对话：甲】\nA\n【引用对话结束】\n\n【引用回答】\n## 结论\n先改配置再重启\n【引用回答结束】';
  const r = splitConvBlocks(s);
  assert.equal(r.text, '解释一下这段');
  assert.equal(r.convs.length, 2);
  assert.equal(r.convs[1].kind, 'quote');
  assert.equal(r.convs[1].text, '## 结论\n先改配置再重启');
  assert.equal(r.convs[1].title, '结论'); // chip 标题取首行、去 markdown 标题符号
  assert.ok(r.convs[1].id);
});

test('finalAnswerText：只取上屏的结语（最后一段正文），过程里的说明不算', () => {
  const parts = [
    { type: 'thinking', text: '想一下' },
    { type: 'content', text: '我先看看文件' },
    { type: 'tool', name: 'read_file', status: 'ok' },
    { type: 'content', text: '改好了。' },
  ];
  assert.equal(finalAnswerText({ parts }), '改好了。');
  // 尾部空正文不顶掉最后一段有内容的
  assert.equal(finalAnswerText({ parts: [...parts, { type: 'content', text: '  ' }] }), '改好了。');
  // 旧消息只有 content
  assert.equal(finalAnswerText({ content: '旧会话回答' }), '旧会话回答');
  assert.equal(finalAnswerText({ parts: [{ type: 'tool', name: 'shell', status: 'ok' }] }), '');
});

test('quoteSnippet：首行、去标题符号、超长截断', () => {
  assert.equal(quoteSnippet('\n\n### 第一步：改配置\n后面还有'), '第一步：改配置');
  assert.equal(quoteSnippet('改好了，真正原因是**折射半径**。'), '改好了，真正原因是折射半径。');
  assert.equal(quoteSnippet('- `x.js` 改完了'), 'x.js 改完了');
  assert.equal(quoteSnippet(''), '');
  assert.equal(quoteSnippet('啊'.repeat(40)), '啊'.repeat(30) + '…');
});

test('审批记录挂在最后一个同名工具段上，决定回填按 id 命中', () => {
  let p = [];
  p = addToolPart(p, { name: 'shell', args: '{"command":"node x.js"}', toolIndex: 0 });
  p = addToolPart(p, { name: 'read_file', args: '{"path":"a.txt"}', toolIndex: 1 });
  p = addToolPart(p, { name: 'shell', args: '{"command":"del a.txt"}', toolIndex: 2 });
  const appr = { id: 'a1', tool: 'shell', risk: 2, decided: null };
  const p2 = attachApprovalToToolPart(p, appr);
  // 挂在最后一个 shell（同名优先），且不是引用复制
  assert.equal(p2[2].approval.id, 'a1');
  assert.ok(p2 !== p);
  assert.equal(p2[0].approval, undefined);
  // 决定回填：只有命中的那条变
  const p3 = settleApprovalOnParts(p2, 'a1', true);
  assert.equal(p3[2].approval.decided, true);
  assert.ok(p3 !== p2);
  // 未命中的 id：原引用返回
  assert.equal(settleApprovalOnParts(p2, 'nope', true), p2);
  // 没有任何工具段：原样返回（调用方据此走气泡兜底）
  const empty = attachApprovalToToolPart([{ type: 'content', text: 'hi' }], appr);
  assert.equal(empty.length, 1);
});

test('正文分片紧挨着才续写，遇到工具就开新段（保证时间线顺序）', () => {
  let p = [];
  p = appendContent(p, '先看一下');
  p = appendContent(p, '目录。');
  p = addToolPart(p, { name: 'list_dir', args: '{"path":"."}', toolIndex: 0 });
  p = appendContent(p, '目录里有三个文件。');
  assert.deepEqual(
    p.map((x) => x.type),
    ['content', 'tool', 'content']
  );
  assert.equal(p[0].text, '先看一下目录。');
  assert.equal(p[2].text, '目录里有三个文件。');
});

test('思考分片只和未结束的同一段合并；结算后新分片开新段', () => {
  let p = [];
  p = appendThinking(p, '先想');
  p = appendThinking(p, '一下。');
  assert.equal(p.length, 1);
  assert.equal(p[0].text, '先想一下。');
  p = settleThinking(p, 3200);
  assert.equal(p[0].done, true);
  assert.equal(p[0].ms, 3200);
  p = appendThinking(p, '再想');
  p = settleThinking(p, 800);
  assert.equal(p.length, 2);
  assert.equal(p[1].ms, 800);
  // 已结算的思考不会被二次结算
  p = settleThinking(p, 9999);
  assert.equal(p[1].ms, 800);
});

test('孤立标点思考（. / 。 / …）不生成新的空思考段；已有段内标点照常拼', () => {
  assert.equal(isNoiseThinking('.'), true);
  assert.equal(isNoiseThinking('。'), true);
  assert.equal(isNoiseThinking('…'), true);
  assert.equal(isNoiseThinking('  '), true);
  assert.equal(isNoiseThinking('嗯'), false);
  let p = [];
  p = appendThinking(p, '.');
  assert.equal(p.length, 0, '孤立点号不应开新段');
  p = appendThinking(p, '先想');
  p = appendThinking(p, '.');
  assert.equal(p.length, 1);
  assert.equal(p[0].text, '先想.', '已有思考段内的标点要保留');
  // 历史里存下的纯标点 reasoning 也不显示
  const stored = partsFromStoredMessage({ reasoning_content: '.', content: '答案' });
  assert.deepEqual(
    stored.map((x) => x.type),
    ['content']
  );
});

test('工具结果只结算最后一个同名 running，失败的留 fail + 预览', () => {
  let p = [];
  p = addToolPart(p, { name: 'shell', args: '{"command":"npm test"}', toolIndex: 0 });
  p = addToolPart(p, { name: 'shell', args: '{"command":"npm run build"}', toolIndex: 1 });
  p = settleToolPart(p, 'shell', false, 'exit 1');
  assert.equal(p[0].status, 'running');
  assert.equal(p[1].status, 'fail');
  assert.equal(p[1].preview, 'exit 1');
});

test('降级重试按字符数从尾部裁掉对应类型的文本', () => {
  let p = [];
  p = appendThinking(p, 'abcdef');
  p = appendContent(p, '1234567890');
  p = trimParts(p, 'content', 4);
  assert.equal(p[1].text, '123456');
  p = trimParts(p, 'thinking', 6);
  assert.equal(p.length, 1);
  assert.equal(p[0].type, 'content');
});

test('buildBlocks：连续过程合成块，正文隔断，按真实顺序排列', () => {
  const parts = [
    { type: 'thinking', text: '想', ms: 1000 },
    { type: 'tool', name: 'read_file' },
    { type: 'content', text: '第一步说明' },
    { type: 'thinking', text: '再想', ms: 2000 },
    { type: 'tool', name: 'edit_file' },
    { type: 'content', text: '最终回答' },
  ];
  const blocks = buildBlocks(parts);
  assert.deepEqual(
    blocks.map((b) => b.kind),
    ['process', 'content', 'process', 'content']
  );
  assert.equal(blocks[0].items.length, 2);
  assert.equal(blocks[1].text, '第一步说明');
});

test('buildBlocks：工具/思考之间的纯空白正文不拆散过程块', () => {
  const parts = [
    { type: 'tool', name: 'edit_file' },
    { type: 'content', text: '\n\n' },
    { type: 'tool', name: 'edit_file' },
    { type: 'content', text: '   ' },
    { type: 'thinking', text: '再检查一下', ms: 5000 },
    { type: 'tool', name: 'browser' },
  ];
  const blocks = buildBlocks(parts);
  assert.deepEqual(
    blocks.map((b) => b.kind),
    ['process']
  );
  assert.equal(blocks[0].items.length, 4);
});

test('buildCompletedView：完成后只留最后一段结语，执行过程全部折进一个过程块', () => {
  const parts = [
    { type: 'thinking', text: '想A', ms: 61000, done: true },
    { type: 'tool', name: 'shell' },
    { type: 'content', text: '我来。' },
    { type: 'thinking', text: '想B', ms: 4000, done: true },
    { type: 'tool', name: 'write_file' },
    { type: 'content', text: '做好了：文件已生成。' },
  ];
  const blocks = buildCompletedView(parts);
  assert.deepEqual(
    blocks.map((b) => b.kind),
    ['process', 'content']
  );
  assert.equal(blocks[0].items.length, 5, '思考/工具/中途说明都在过程块里');
  assert.equal(blocks[0].items[2].text, '我来。');
  assert.equal(blocks[1].text, '做好了：文件已生成。');
  // 简单问答没有过程，不凭空造过程块
  assert.deepEqual(buildCompletedView([{ type: 'content', text: '答案' }]), [{ kind: 'content', text: '答案' }]);
  // 纯标点思考不能撑出空过程块
  assert.deepEqual(buildCompletedView([{ type: 'thinking', text: '.' }, { type: 'content', text: '答案' }]), [
    { kind: 'content', text: '答案' },
  ]);
  // 流式入口仍按真实顺序展开
  assert.equal(buildMessageBlocks(parts, true).filter((b) => b.kind === 'process').length, 2);
});

test('completedHasProcess：有无过程块决定「已工作」显示位置（纯问答轮不丢时长）', () => {
  // 纯问答：无过程块 → 「已工作」单独显示在顶部条
  assert.equal(completedHasProcess([{ type: 'content', text: '答案' }]), false);
  // 纯标点思考撑不出过程块 → 仍是顶部条
  assert.equal(
    completedHasProcess([{ type: 'thinking', text: '.' }, { type: 'content', text: '答案' }]),
    false
  );
  // 有思考/工具 → 时长并进过程行，顶部不再单独显示
  assert.equal(
    completedHasProcess([
      { type: 'thinking', text: '想', ms: 61000, done: true },
      { type: 'content', text: '答案' },
    ]),
    true
  );
});

test('processSummary：已工作/思考时长 + 工具数；没有过程时给兜底文案', () => {
  assert.equal(
    processSummary([
      { type: 'thinking', ms: 65000 },
      { type: 'tool' },
      { type: 'tool' },
    ]),
    '思考 1 分 5 秒 · 2 个工具'
  );
  assert.equal(processSummary([{ type: 'tool' }]), '1 个工具');
  assert.equal(
    processSummary([{ type: 'thinking', ms: 65000 }, { type: 'tool' }], 822000),
    '已工作 13 分 42 秒 · 思考 1 分 5 秒 · 1 个工具'
  );
  assert.equal(processSummary([{ type: 'content', text: '中途说明' }]), '执行过程');
});

test('processIsLive：只有执行中的工具/未结算的思考才算活', () => {
  assert.equal(processIsLive([{ type: 'tool', status: 'ok' }]), false);
  assert.equal(processIsLive([{ type: 'tool', status: 'running' }]), true);
  assert.equal(processIsLive([{ type: 'thinking', done: true }]), false);
  assert.equal(processIsLive([{ type: 'thinking', done: false }]), true);
});

test('mergeAssistantRun：多步合并成一条，parts 顺序保留、toolIndex 重排', () => {
  const step1 = {
    id: 'm1',
    role: 'assistant',
    ts: 111,
    content: '先读文件。',
    thinking: '想A',
    thinkMs: 1000,
    tools: [{ name: 'read_file', args: '{"path":"a.txt"}' }],
    parts: [
      { type: 'thinking', text: '想A', ms: 1000, done: true },
      { type: 'content', text: '先读文件。' },
      { type: 'tool', toolIndex: 0, name: 'read_file', args: '{"path":"a.txt"}', status: 'ok' },
    ],
    stats: null,
    workMs: 0,
  };
  const step2 = {
    id: 'm2',
    role: 'assistant',
    ts: 222,
    content: '改完了。',
    thinking: '想B',
    thinkMs: 2000,
    tools: [{ name: 'edit_file', args: '{"path":"a.txt"}' }],
    parts: [
      { type: 'thinking', text: '想B', ms: 2000, done: true },
      { type: 'tool', toolIndex: 0, name: 'edit_file', args: '{"path":"a.txt"}', status: 'ok' },
      { type: 'content', text: '改完了。' },
    ],
    stats: { total_tokens: 10 },
    workMs: 5000,
  };
  const [m] = mergeAssistantRun([step1, step2]);
  assert.equal(m.id, 'm1');
  assert.equal(m.ts, 111);
  assert.equal(m.workMs, 5000);
  assert.deepEqual(m.stats, { total_tokens: 10 });
  // 多步均有 stats 时：token/生成耗时整轮累加，ttft 取平均，元信息取收尾
  const sA = {
    role: 'assistant',
    content: 'a',
    stats: { model: 'm1', config: 'c1', provider_id: 'p1', prompt_tokens: 1000, completion_tokens: 100, cached_tokens: 0, ttft_ms: 400, decode_ms: 1000, gen_ms: 800 },
  };
  const sB = {
    role: 'assistant',
    content: 'b',
    stats: { model: 'm2', config: 'c1', provider_id: 'p1', prompt_tokens: 2000, completion_tokens: 200, cached_tokens: 1990, ttft_ms: 800, decode_ms: 2000, gen_ms: 1200 },
  };
  const [ms] = mergeAssistantRun([sA, sB]);
  assert.equal(ms.stats.prompt_tokens, 3000);
  assert.equal(ms.stats.completion_tokens, 300);
  assert.equal(ms.stats.cached_tokens, 1990);
  assert.equal(ms.stats.decode_ms, 3000);
  assert.equal(ms.stats.gen_ms, 2000);
  assert.equal(ms.stats.ttft_ms, 600);
  assert.equal(ms.stats.requests, 2);
  assert.equal(ms.stats.model, 'm2');
  assert.equal(m.content, '先读文件。改完了。');
  assert.equal(m.thinking, '想A想B');
  assert.deepEqual(
    m.parts.map((p) => p.type),
    ['thinking', 'content', 'tool', 'thinking', 'tool', 'content']
  );
  assert.equal(m.parts[4].toolIndex, 1);
  // 中间有 user 隔断则不能合并
  const list = mergeAssistantRun([step1, { role: 'user', content: '再说一句' }, step2]);
  assert.equal(list.length, 3);
});

test('mergeAssistantRun：引导(steered)对合并透明，标记插在发生位置；打断照旧拆分', () => {
  const mk = (id, ts, text, toolIndex = 0) => ({
    id,
    role: 'assistant',
    ts,
    content: text,
    tools: [{ name: 'shell', args: '{}' }],
    parts: [{ type: 'tool', toolIndex, name: 'shell', args: '{}', status: 'ok' }, { type: 'content', text }],
    workMs: 0,
  });
  const steer = { id: 's1', role: 'user', content: '为什么不用内置浏览器', steered: true, ts: 150 };
  // 引导夹在两条 assistant 中间：不拆，标记插在两段 parts 的边界
  const [m] = mergeAssistantRun([mk('a1', 100, '前半。'), steer, mk('a2', 200, '后半。', 1)]);
  assert.equal(m.id, 'a1');
  assert.deepEqual(
    m.parts.map((p) => p.type),
    ['tool', 'content', 'steer', 'tool', 'content'],
    '同一轮不再被引导拆成两半，标记在发生位置'
  );
  assert.equal(m.parts[2].text, '为什么不用内置浏览器');
  // 多条引导按序都收进来
  const [m2] = mergeAssistantRun([
    mk('b1', 100, '一。'),
    steer,
    { id: 's2', role: 'user', content: '顺便截个图', steered: true, ts: 160 },
    mk('b2', 200, '二。', 1),
  ]);
  assert.equal(m2.parts.filter((p) => p.type === 'steer').length, 2);
  // 引导后没有 assistant（轮被取消）：原样保留，不丢
  const tail = mergeAssistantRun([mk('c1', 100, '完。'), steer]);
  assert.equal(tail.length, 2);
  assert.equal(tail[1].steered, true);
  assert.equal(tail[1].content, '为什么不用内置浏览器');
  // 引导后跟的是新 user 消息：原样保留在原位
  const mid = mergeAssistantRun([steer, { role: 'user', content: '正式提问' }, mk('d1', 100, '答。')]);
  assert.equal(mid.length, 3);
  assert.equal(mid[0].steered, true);
  // 打断(interrupted)是真用户气泡：照旧拆分
  const intr = { id: 'i1', role: 'user', content: '立刻停', interrupted: true, ts: 150 };
  const split = mergeAssistantRun([mk('e1', 100, '前。'), intr, mk('e2', 200, '后。', 1)]);
  assert.equal(split.length, 3, 'interrupted 不合并');
  assert.equal(split[1].interrupted, true);
});

test('mergeAssistantRun：轮中 compact_marker 并入过程块内，轮末 compact_marker 留在外部', () => {
  const mk = (id, ts, text, toolIndex = 0) => ({
    id,
    role: 'assistant',
    ts,
    content: text,
    tools: [{ name: 'shell', args: '{}' }],
    parts: [{ type: 'tool', toolIndex, name: 'shell', args: '{}', status: 'ok' }, { type: 'content', text }],
    workMs: 0,
  });
  const cm = { id: 'cm1', role: 'system', kind: 'compact_marker', content: '————压缩后上下文 45k————', ts: 150 };
  // 轮中压缩：夹在两条 assistant 中间，不拆气泡，转成 { type: 'compact' } 放进 parts
  const [merged] = mergeAssistantRun([mk('a1', 100, '前半。'), cm, mk('a2', 200, '后半。', 1)]);
  assert.equal(merged.id, 'a1');
  assert.deepEqual(
    merged.parts.map((p) => p.type),
    ['tool', 'content', 'compact', 'tool', 'content']
  );
  assert.equal(merged.parts[2].text, '————压缩后上下文 45k————');
  assert.equal(merged.parts[2].state, 'done');
  // 轮末压缩（后面跟新 user 或到结尾）：留在外部作为轮间分隔线
  const tail = mergeAssistantRun([mk('b1', 100, '完。'), cm]);
  assert.equal(tail.length, 2);
  assert.equal(tail[1].kind, 'compact_marker');
  const betweenTurns = mergeAssistantRun([mk('c1', 100, '完。'), cm, { role: 'user', content: '下一轮' }, mk('c2', 300, '新答。')]);
  assert.equal(betweenTurns.length, 4);
  assert.equal(betweenTurns[1].kind, 'compact_marker');
});

test('steer 分块：完成态跟随过程折叠（徽标+行内原位），流式保持位置隔断', () => {
  const parts = [
    { type: 'tool', toolIndex: 0, name: 'write_file' },
    { type: 'content', text: '改好了第一版。' },
    { type: 'steer', text: '顺便把标题改成 X' },
    { type: 'tool', toolIndex: 1, name: 'edit_file' },
    { type: 'content', text: '标题已改，全部完成。' },
  ];
  const done = buildCompletedView(parts);
  assert.deepEqual(
    done.map((b) => b.kind),
    ['process', 'content'],
    '折叠态引导不把过程行劈成两半——前后过程合成一块'
  );
  assert.deepEqual(
    done[0].items.map((p) => p.type),
    ['tool', 'content', 'steer', 'tool'],
    '引导标记留在 items 里保持真实位置（展开后行体内可见）'
  );
  assert.equal(done[0].items.filter((p) => p.type === 'steer').length, 1, '摘要徽标按这个计数');
  assert.equal(done[1].text, '标题已改，全部完成。');
  // 流式与完成态同口径（2026-11-08）：引导留在过程块内，不劈独立块挂轮尾
  const live = buildBlocks(parts);
  assert.deepEqual(
    live.map((b) => b.kind),
    ['process', 'content', 'process', 'content']
  );
  assert.equal(live[2].items[0].type, 'steer', '引导标记在第二段过程块的原位');
  assert.equal(live[2].items[1].name, 'edit_file');
  // 开头就是引导 / 只有引导没正文：进过程块渲染
  const lead = buildCompletedView([{ type: 'steer', text: '先想好' }, { type: 'content', text: '答' }]);
  assert.deepEqual(lead.map((b) => b.kind), ['process', 'content']);
  assert.equal(lead[0].items[0].type, 'steer');
  // completedHasProcess：引导进了过程块 → 已工作并入摘要行
  assert.equal(completedHasProcess([{ type: 'steer', text: '先想好' }, { type: 'content', text: '答' }]), true);
});

test('partsFromStoredMessage：思考 → 正文 → 工具，工具 index 从 0 起', () => {
  const parts = partsFromStoredMessage({
    reasoning_content: '想了想',
    reasoning_ms: 1200,
    content: '执行。',
    tool_calls: [
      { id: 't1', function: { name: 'shell', arguments: '{"command":"dir"}' } },
      { id: 't2', function: { name: 'read_file', arguments: '{"path":"a"}' } },
    ],
  });
  assert.deepEqual(
    parts.map((p) => p.type),
    ['thinking', 'content', 'tool', 'tool']
  );
  assert.equal(parts[0].ms, 1200);
  assert.equal(parts[3].toolIndex, 1);
  assert.equal(parts[2].id, 't1');
});

test('toolMeta：不把原始 JSON 糊到脸上，返回精炼动词、文件胶囊与行号统计', () => {
  const w = toolMeta('write_file', '{"path":"src/main.js","content":"<!DOCTYPE html>"}');
  assert.equal(w.label, '写入文件');
  assert.equal(w.isFile, true);
  assert.equal(w.subject, 'main.js');
  assert.equal(w.rawSubject, 'src/main.js');
  assert.ok(w.fileIconSvg.includes('#e5c05b'), 'JS 文件胶囊应使用 JS 图标配色');
  assert.ok(w.iconSvg.includes('M4 20l1-4.5'), '写入工具左侧应使用新版铅笔图标');
  const r = toolMeta('read_file', '{"path":"web/src/lib/chatview/ChatMessages.svelte","start_line":45,"end_line":90}');
  assert.equal(r.label, '读取文件');
  assert.equal(r.isFile, true);
  assert.equal(r.subject, 'ChatMessages.svelte');
  assert.equal(r.rawSubject, 'web/src/lib/chatview/ChatMessages.svelte');
  assert.equal(r.range, '#L45-90');
  assert.ok(r.fileIconSvg.includes('#ff6a3d'), 'Svelte 文件胶囊应使用橙色 Svelte 图标');
  assert.ok(r.iconSvg.includes('M10 21H7a2'), '读取工具左侧应使用新版文档+眼睛图标');
  const rSingle = toolMeta('read_file', '{"path":"src/main.rs","start_line":12}');
  assert.equal(rSingle.subject, 'main.rs');
  assert.equal(rSingle.range, '#L12');
  assert.ok(rSingle.fileIconSvg.includes('#e08a5d'), 'Rust 文件胶囊应使用 Rust 图标配色');
  // 整文件 read_file 不传 start_line/end_line 时，自动从预览结果推断 #L1-N
  const rWhole = toolMeta('read_file', '{"path":"src/lib.rs"}', '1| mod a;\n2| mod b;\n3| pub fn hi() {}');
  assert.equal(rWhole.range, '#L1-3');
  const s = toolMeta('shell', '{"command":"node --version\\n&& echo hi"}');
  assert.equal(s.label, '运行命令');
  assert.equal(s.subject, 'node --version && echo hi');
  const b = toolMeta('browser_navigate', '{"url":"https://www.example.com/docs/"}');
  assert.equal(b.label, '打开网页');
  assert.equal(b.subject, 'example.com/docs');
  const ba = toolMeta('browser', '{"action":"close","others":true}');
  assert.equal(ba.label, '关闭标签');
  assert.equal(ba.subject, '其他标签页');
  const bm = toolMeta('browser', '{"method":"navigate","url":"https://www.example.com/home"}');
  assert.equal(bm.label, '打开网页');
  assert.equal(bm.subject, 'example.com/home');
  const bf = toolMeta('browser', '{"method":"fill","value":"hello"}');
  assert.equal(bf.label, '填写');
  assert.equal(bf.subject, 'hello');
  const bs = toolMeta('browser', '{"method":"screenshot"}', '![页面截图](.agent/screenshots/shot-123.png)\n截图已保存：.agent/screenshots/shot-123.png\n');
  assert.equal(bs.label, '截图');
  assert.equal(bs.isFile, true);
  assert.equal(bs.subject, 'shot-123.png');
  assert.equal(bs.rawSubject, '.agent/screenshots/shot-123.png');
  const bnShot = toolMeta('browser', '{"method":"navigate","url":"https://example.com","screenshot":true}', '已导航\n![页面截图](.agent/screenshots/shot-456.png)\n');
  assert.equal(bnShot.label, '打开网页');
  assert.equal(bnShot.inlineFiles.length, 1);
  assert.equal(bnShot.inlineFiles[0].name, 'shot-456.png');
  const wf = toolMeta('web_fetch', '{"url":"https://www.ifanr.com/1703424"}');
  assert.equal(wf.label, '网页抓取');
  assert.equal(wf.subject, 'ifanr.com/1703424');
  const sr = toolMeta('search', '{"query":"fn main","context_lines":5}', 'src/main.rs:14:fn main() {\nsrc/cli.rs:88:// fn main\nsrc/lib.rs:20:fn main_loop()');
  assert.equal(sr.label, '搜索');
  assert.equal(sr.subject, 'fn main');
  assert.equal(sr.meta, '±5 行 · 3 处匹配');
  assert.equal(sr.inlineFiles.length, 2);
  assert.equal(sr.inlineFiles[0].name, 'main.rs');
  assert.equal(sr.inlineFiles[0].line, 14);
  assert.equal(sr.extraFilesCount, 1);
  const ss = toolMeta('self_status', '{}');
  assert.equal(ss.label, '状态查询');
  const comp = toolMeta('computer', '{"action":"screen_size"}');
  assert.equal(comp.label, '电脑操控');
  assert.equal(comp.subject, '获取屏幕尺寸');
  const compM = toolMeta('computer', '{"method":"launch","path":"记事本"}');
  assert.equal(compM.label, '电脑操控');
  assert.equal(compM.subject, '启动应用 · 记事本');
  const compShot = toolMeta('computer', '{"method":"screenshot"}', '已截图 1920×1080（内联 1280×720，全尺寸存 screenshots/computer_20261231_200900_123.png，用户可在面板看）。');
  assert.equal(compShot.label, '电脑操控');
  assert.equal(compShot.isFile, true);
  assert.equal(compShot.subject, 'computer_20261231_200900_123.png');
  assert.equal(compShot.rawSubject, 'screenshots/computer_20261231_200900_123.png');
  const andShot = toolMeta('android', '{"method":"screenshot"}', '已截图 1080×2400（120 KB），全图存 C:\\ws\\screenshots\\android_20261231_200900.png；画面内容看下面这张图');
  assert.equal(andShot.label, '手机操控');
  assert.equal(andShot.isFile, true);
  assert.equal(andShot.subject, 'android_20261231_200900.png');
  assert.equal(andShot.rawSubject, 'C:\\ws\\screenshots\\android_20261231_200900.png');
  const gitA = toolMeta('git', '{"args":"diff web/src/App.svelte"}');
  assert.equal(gitA.label, '查看改动');
  assert.equal(gitA.subject, 'web/src/App.svelte');
  const gitS = toolMeta('git', '{"args":"status --short"}');
  assert.equal(gitS.label, '查看 Git 状态');
  assert.equal(gitS.subject, '--short');
  const unknown = toolMeta('custom_tool', '{"q":"x"}');
  assert.equal(unknown.label, 'custom_tool');
  assert.equal(unknown.subject, 'x');
  // 参数不是 JSON 时原样缩略，不崩
  const raw = toolMeta('shell', 'npm run build -- --watch');
  assert.equal(raw.label, '运行命令');
  assert.equal(raw.subject, 'npm run build -- --watch');
});

test('toolMeta：半截 JSON 也抽出主语（流式参数期行上先显示请求，2026-11-07）', () => {
  // 名字已到、参数流到一半：path 已闭引号 → 立即显示路径，不再糊原始 JSON 碎片
  const growing = toolMeta('write_file', '{"path": "慢写测试.txt", "content": "测试内容行。\\n测试内');
  assert.equal(growing.subject, '慢写测试.txt');
  // 值还在流（引号没闭）：抓到哪显示哪——主语跟着流长出来
  const openValue = toolMeta('write_file', '{"path": "慢写测');
  assert.equal(openValue.subject, '慢写测');
  // 连键都没写完：同样回落，不崩
  const tiny = toolMeta('write_file', '{"pat');
  assert.equal(tiny.subject, '{"pat');
  // 转义值正常解码（rawSubject 保留完整解码串）
  const escaped = toolMeta('write_file', '{"path": "a\\"b\\\\c.txt", "content": "');
  assert.equal(escaped.rawSubject, 'a"b\\c.txt');
});

test('prettyArgs：合法 JSON 展开，非法原样，超长截断', () => {
  assert.equal(prettyArgs('{"a":1}'), '{\n  "a": 1\n}');
  assert.equal(prettyArgs('{oops'), '{oops');
  assert.equal(prettyArgs(''), '');
  const long = prettyArgs(JSON.stringify({ content: 'x'.repeat(9000) }), 100);
  assert.ok(long.length < 200, String(long.length));
  assert.ok(long.includes('已截断'), long);
});

test('fmtDurCn：秒/分/分秒', () => {
  assert.equal(fmtDurCn(0), '1 秒');
  assert.equal(fmtDurCn(27000), '27 秒');
  assert.equal(fmtDurCn(65000), '1 分 5 秒');
  assert.equal(fmtDurCn(120000), '2 分');
});

// —— 任务清单卡（todo 工具，ZCode TodoWrite 同款）——
test('parseTodoArgs：合法清单解析+状态兜底，流式半截/坏参数返回 null', () => {
  const ok = parseTodoArgs('{"todos":[{"content":"读代码","status":"in_progress","priority":"high"},{"content":"跑测试","status":"pending","priority":"medium"}]}');
  assert.equal(ok.todos.length, 2);
  assert.equal(ok.todos[0].status, 'in_progress');
  // 非法状态/优先级按 pending/medium 兜底（与后端校验互补：界面不炸）
  const bad = parseTodoArgs('{"todos":[{"content":"x","status":"doing","priority":"urgent"}]}');
  assert.equal(bad.todos[0].status, 'pending');
  assert.equal(bad.todos[0].priority, 'medium');
  // 流式半截 JSON：卡不渲染
  assert.equal(parseTodoArgs('{"todos":[{"content":"读'), null);
  assert.equal(parseTodoArgs('{oops'), null);
  assert.equal(parseTodoArgs('{"todos":[]}'), null, '空清单不算有效卡');
});

test('latestTodoRun：取最后一次 todo 调用（整表替换=最新生效）', () => {
  let p = [];
  p = addToolPart(p, { name: 'todo', args: '{"todos":[{"content":"旧","status":"pending","priority":"low"}]}', toolIndex: 0 });
  p = addToolPart(p, { name: 'write_file', args: '{"path":"a.txt"}', toolIndex: 1 });
  p = addToolPart(p, { name: 'todo', args: '{"todos":[{"content":"新","status":"in_progress","priority":"high"}]}', toolIndex: 2 });
  const t = latestTodoRun(p);
  assert.equal(t.todos.length, 1);
  assert.equal(t.todos[0].content, '新');
  assert.equal(latestTodoRun([{ type: 'content', text: 'hi' }]), null);
});

test('latestTodoInMessages：跨消息取最后一次 todo，清空后不翻旧账', () => {
  const mk = (id, tool) => ({
    id,
    role: 'assistant',
    parts: tool ? [{ type: 'tool', name: 'todo', args: tool }] : [{ type: 'content', text: 'ok' }],
  });
  const a = mk('a', '{"todos":[{"content":"旧任务","status":"completed","priority":"low"}]}');
  const b = mk('b');
  assert.equal(latestTodoInMessages([a, b]).todos[0].content, '旧任务', '后面的消息没有 todo 不影响');
  const c = mk('c', '{"todos":[{"content":"新任务","status":"in_progress","priority":"high"}]}');
  assert.equal(latestTodoInMessages([a, b, c]).todos[0].content, '新任务');
  // 最后一次是空清单（清零）：返回 null，不能回退到更早的清单
  const d = mk('d', '{"todos":[]}');
  assert.equal(latestTodoInMessages([a, c, d]), null);
  // 最后一次是坏参数：回退上一份**可解析**清单（流式半截不能让 dock 闪没）；
  // 显式空清单才算清零（2026-11-13 latestTodoCall 改口径）
  const e = mk('e', '{半截');
  assert.equal(latestTodoInMessages([a, e]).todos[0].content, '旧任务', '半截回退上一份完整清单');
  assert.equal(latestTodoInMessages([]), null);
});

// 流式节流回归（2026-11-03 真机实测「自始至终没看到清单」）：执行前的完整参数
// 只更新了 m.tools 没同步 parts，清单卡一直拿半截 JSON，重开会话才恢复。
test('settleToolArgs：执行前完整参数收口到 parts', () => {
  const partial = '{"todos":[{"content":"建文件夹","status":"pending","priority":"high"}';
  const full = '{"todos":[{"content":"建文件夹","status":"pending","priority":"high"},{"content":"写文件","status":"in_progress","priority":"medium"}]}';
  let p = addToolPart([], { name: 'todo', args: partial, toolIndex: 0, status: 'running' });
  assert.equal(latestTodoRun(p), null, '半截 JSON 不渲染');
  p = settleToolArgs(p, 0, 'todo', full);
  assert.equal(latestTodoRun(p).todos.length, 2, '收口后清单可解析');
  // 并行同名：只动 toolIndex 命中的那一段
  let q = addToolPart([], { name: 'todo', args: full, toolIndex: 0, status: 'running' });
  q = addToolPart(q, { name: 'todo', args: '{"todos":[{"content":"另一轮","status":"pending","priority":"low"}]}', toolIndex: 1, status: 'running' });
  const q2 = settleToolArgs(q, 0, 'todo', '{"todos":[{"content":"改过","status":"completed","priority":"high"}]}');
  assert.equal(JSON.parse(q2[0].args).todos[0].content, '改过');
  assert.equal(JSON.parse(q2[1].args).todos[0].content, '另一轮', '同名的另一段不被误改');
  // 没 toolIndex 时退回最后一个同名 running 段
  const r = settleToolArgs(q, null, 'todo', '{"todos":[{"content":"回退","status":"pending","priority":"low"}]}');
  assert.equal(JSON.parse(r[1].args).todos[0].content, '回退');
  // 没有匹配段：原样保持引用稳定
  const none = [{ type: 'content', text: 'hi' }];
  assert.equal(settleToolArgs(none, 3, 'todo', '{}'), none);
});

// —— 提问（ask 工具，ZCode AskUserQuestion 同款）——
test('提问记录挂到最后一个没挂过的 ask 工具段，回填按 id 命中', () => {
  let p = [];
  p = addToolPart(p, { name: 'ask', args: '{"question":"一","options":[]}', toolIndex: 0 });
  p = addToolPart(p, { name: 'ask', args: '{"question":"二","options":[]}', toolIndex: 1 });
  const rec = { id: 'q1', selected: ['乙'], other: '' };
  const p2 = attachAskToToolPart(p, rec);
  assert.notEqual(p2, p, '挂上要返回新数组');
  assert.equal(p2[1].ask.id, 'q1');
  assert.ok(!p2[0].ask, '只挂最后一个没挂过的');
  // 非引用复制
  assert.equal(p2[1].ask, rec);
  // 回填命中
  const p3 = settleAskOnParts(p2, 'q1', { dismissed: true });
  assert.equal(p3[1].ask.dismissed, true);
  assert.equal(p3[1].ask.id, 'q1');
  assert.equal(settleAskOnParts(p2, 'nope', { dismissed: true }), p2, '未命中保持引用稳定');
  // 挂不上（没有 ask 段）原样返回
  const q = [{ type: 'content', text: 'hi' }];
  assert.equal(attachAskToToolPart(q, rec), q);
  // 多题（2026-11-25）：answers 整组挂在一次 ask 调用的工具段上
  const ps = addToolPart([], {
    name: 'ask',
    args: '{"questions":[{"question":"一？"},{"question":"二？"}]}',
    toolIndex: 0,
  });
  const recMulti = { id: 'q2', answers: [{ selected: ['甲'], other: '' }, { selected: [], other: '自己填' }] };
  const ps2 = attachAskToToolPart(ps, recMulti);
  assert.equal(ps2[0].ask.answers.length, 2);
  assert.equal(ps2[0].ask.answers[1].other, '自己填');
});

test('filesTouchedInMessages：会话写入记录兜底产物清单', () => {
  const mk = (id, parts) => ({ id, role: 'assistant', parts });
  const t = (name, path) => ({ type: 'tool', name, args: JSON.stringify({ path }), status: 'ok' });
  const msgs = [
    mk('m1', [t('write_file', 'campusnet/a.py'), t('read_file', 'ignore.txt')]),
    mk('m2', [t('edit_file', 'campusnet/a.py'), t('write_file', 'campusnet\\b.json')]),
    // 坏参数、无路径、工作区外绝对路径都不列
    mk('m3', [{ type: 'tool', name: 'write_file', args: '{bad', status: 'ok' }, t('write_file', '')]),
    mk('m4', [t('write_file', 'D:/elsewhere/c.txt')]),
    // .agent/ 是内部临时脚本区，不算产物
    mk('m5', [t('write_file', '.agent/scan.ps1')]),
  ];
  const files = filesTouchedInMessages(msgs, 'C:\\Users\\x\\ws');
  assert.deepEqual(files.map((f) => f.path), ['campusnet/a.py', 'campusnet/b.json']);
  // 工作区内的绝对路径收敛成相对路径
  const abs = filesTouchedInMessages([mk('m', [t('write_file', 'C:\\Users\\x\\ws\\sub\\d.md')])], 'C:/Users/x/ws');
  assert.deepEqual(abs.map((f) => f.path), ['sub/d.md']);
  assert.equal(filesTouchedInMessages([], 'C:/ws').length, 0);
});

test('toolMeta：内置工具映射自然中文动作名与图标', () => {
  const expected = {
    search: '搜索',
    read_page: '读取文件',
    read_skill: '读取技能',
    skill: '技能',
    plugin: '插件',
    session: '会话',
    settings: '设置',
    auto: '界面操控',
    batch: '批量',
    todo: '任务清单',
    ask: '向你提问',
    memory: '记忆管理',
    computer: '电脑操控',
  };
  for (const [name, cn] of Object.entries(expected)) {
    const m = toolMeta(name, '{}');
    assert.equal(m.label, cn, name);
    assert.notEqual(m.iconSvg, '', name);
  }
  // ask 的问题文本进 subject
  const a = toolMeta('ask', '{"question":"选哪个？","options":[]}');
  assert.equal(a.subject, '选哪个？');
  // 多题形状（2026-11-25）：取第一题题面，别让整行主语空掉
  const m = toolMeta('ask', '{"questions":[{"question":"先问这个？","options":[]},{"question":"再问这个？","options":[]}]}');
  assert.equal(m.subject, '先问这个？');
});

test('fileUserIndexOf：排队排除、引导行/引导 part 计入（回滚序数的命根）', () => {
  const u = (id, extra = {}) => ({ id, role: 'user', content: id, ...extra });
  const a = (id, parts = []) => ({ id, role: 'assistant', parts });

  // 文件形状：u1, steered(引导), u2 —— 视图里引导被合并层折成 u1 回答的 steer part
  const rebuilt = [
    u('u1'),
    a('a1', [{ type: 'steer', text: '引导插话' }, { type: 'tool', name: 'shell' }]),
    u('u2'),
  ];
  // 重建视图：u2 之前 = u1(1) + steer part(1) = 文件里的第 2 条（0 基）
  assert.equal(fileUserIndexOf(rebuilt, 'u2'), 2, 'steer part 必须计数，否则序数少 1');
  assert.equal(fileUserIndexOf(rebuilt, 'a1'), 1, '目标在引导前 = 只数 u1');

  // 实时视图：引导是真行（d.steer 补行）——同样计入
  const live = [u('u1'), u('s1', { steered: true }), a('a1'), u('u2')];
  assert.equal(fileUserIndexOf(live, 'u2'), 2, '实时引导行也要计数');
  assert.equal(fileUserIndexOf(live, 's1'), 1);

  // 排队气泡没进文件 → 排除
  const withQueued = [u('u1'), u('q1', { queued: true }), u('u2')];
  assert.equal(fileUserIndexOf(withQueued, 'u2'), 1, '排队气泡不计入');

  // 目标不存在 = -1：调用方必须刷新，不能默认拿第 0 条去截断
  assert.equal(fileUserIndexOf(rebuilt, '不存在'), -1);
  assert.equal(fileUserIndexOf([], 'x'), -1);
});

test('fileUserIndexOf 与 mergeAssistantRun 闭环：合并产物直接喂序数不丢引导', () => {
  const u = (id, extra = {}) => ({ id, role: 'user', content: id, ...extra });
  const a = (id, parts = []) => ({ id, role: 'assistant', parts, content: '', thinking: '', tools: [] });
  // 文件：u1 → assistant → steered → assistant → u2（引导在轮中并入）
  const fileShape = [u('u1'), a('a1'), u('s1', { steered: true }), a('a2'), u('u2')];
  const view = mergeAssistantRun(fileShape.map((m) => ({ ...m, parts: m.parts || [] })));
  // 合并后引导不再是行（透明化），但序数必须仍等于文件语义：u2 之前 u1+引导 = 2 条 user
  assert.equal(fileUserIndexOf(view, 'u2'), 2, '合并后的 steer part 计回序数（u1+引导=文件里第 2 条）');
  // 引导标记落在 a1 的 parts 尾部（边界处）
  const steerPart = view.find((x) => x.role === 'assistant' && (x.parts || []).some((p) => p.type === 'steer'));
  assert.ok(steerPart, '合并产物里有 steer part');
});

test('outboxNotYetSent：刷新快照恢复排队时剔掉已送达的条目，保留合法重复', () => {
  const item = (id, text, ts) => ({ id, text, ts });
  const msg = (content, ts, extra = {}) => ({ role: 'user', content, ts, ...extra });

  // 排队在前(1000)、正式消息在后(1500)：已送达 → 剔除（真机重复投递的来路）
  assert.deepEqual(
    outboxNotYetSent([item('q1', '同一句', 1000)], [msg('同一句', 1500)]),
    []
  );
  // 用户后来又排了一句同文（排队时间晚于已有正式消息）：合法重复，保留
  assert.equal(
    outboxNotYetSent([item('q2', '同一句', 2000)], [msg('同一句', 1500)]).length,
    1
  );
  // 文案不同、或还没有正式消息：保留
  assert.equal(outboxNotYetSent([item('q3', '另一句', 1000)], [msg('同一句', 1500)]).length, 1);
  assert.equal(outboxNotYetSent([item('q4', '同一句', 1000)], []).length, 1);
  // 排队气泡不算「已送达」（还没变成正式消息）；引导行算（已并入并落盘）
  assert.equal(
    outboxNotYetSent([item('q5', '同一句', 1000)], [msg('同一句', 1500, { queued: true })]).length,
    1
  );
  assert.equal(
    outboxNotYetSent([item('q6', '同一句', 1000)], [msg('同一句', 1500, { steered: true })]).length,
    0
  );
  // 空/坏条目：空表兜底；没 id 的丢弃（铺回气泡必须有 id）
  assert.deepEqual(outboxNotYetSent([], [msg('x', 1)]), []);
  assert.deepEqual(outboxNotYetSent([{ text: 'x', ts: 1 }], []), []);
  // 内容块数组的消息按文本比对
  assert.equal(
    outboxNotYetSent([item('q7', '同一句', 1000)], [msg([{ type: 'text', text: '同一句' }], 1500)]).length,
    0
  );
});

test('latestTodoCall：清单带指纹（条目内容拼接、不含状态），状态更新不算新调用', () => {
  const a = { id: 'a', role: 'assistant', parts: [{ type: 'tool', name: 'todo', args: '{"todos":[{"content":"旧任务","status":"completed","priority":"low"}]}' }] };
  const hit = latestTodoCall([a]);
  assert.equal(hit.ref, '旧任务', '指纹=内容拼接');
  assert.equal(hit.todos[0].content, '旧任务');
  // 只把状态从 completed 改回 pending：指纹不变（dock 不当新清单）
  const b = { id: 'b', role: 'assistant', parts: [{ type: 'tool', name: 'todo', args: '{"todos":[{"content":"旧任务","status":"pending"}]}' }] };
  assert.equal(latestTodoCall([a, b]).ref, '旧任务');
  // 条目内容变了 = 新清单
  const c = { id: 'c', role: 'assistant', parts: [{ type: 'tool', name: 'todo', args: '{"todos":[{"content":"新任务一"},{"content":"新任务二"}]}' }] };
  assert.notEqual(latestTodoCall([a, c]).ref, '旧任务');
  // 半截参数不可解析：回退到上一份可解析清单（最新的完整清单仍生效）；空表兜底
  const d = { id: 'd', role: 'assistant', parts: [{ type: 'tool', name: 'todo', args: '{"todos":[{"content":"半截"' }] };
  assert.equal(latestTodoCall([a, d]).ref, '旧任务');
  assert.equal(latestTodoCall([]), null);
  // 同一条消息里后面的调用优先（整表替换=最新生效）
  const e = { id: 'e', role: 'assistant', parts: [{ type: 'content', text: 'x' }, { type: 'tool', name: 'todo', args: '{"todos":[{"content":"后写的"}]}' }] };
  assert.equal(latestTodoCall([a, e]).ref, '后写的');
});

test('convRefToken：@会话 token 去空白、截断、重名加序号', () => {
  assert.equal(convRefToken('新对话', 'id1'), '@对话·新对话');
  assert.equal(convRefToken('Word 文档 排版', 'id2'), '@对话·Word文档排版');
  assert.equal(convRefToken('一二三四五六七八九十十一十二', 'id3'), '@对话·一二三四五六七八九十十一');
  // 重名：追加序号，不和已有 token 冲突
  assert.equal(convRefToken('新对话', 'id4', ['@对话·新对话']), '@对话·新对话2');
  assert.equal(convRefToken('新对话', 'id5', ['@对话·新对话', '@对话·新对话2']), '@对话·新对话3');
  // 无标题回退
  assert.equal(convRefToken('', 'abcdef'), '@对话·abcdef');
});

test('usedConvs：输入框里删掉 @会话 token 就不再引用；引用回答 chip 不受影响', () => {
  const convs = [
    { id: 'a', title: '甲', text: 'T1', token: '@对话·甲' },
    { id: 'q', kind: 'quote', title: '回答摘要', text: 'T2' },
  ];
  assert.deepEqual(usedConvs(convs, '@对话·甲 帮我总结').map((c) => c.id), ['a', 'q']);
  assert.deepEqual(usedConvs(convs, '帮我总结').map((c) => c.id), ['q']);
  // 旧草稿没有 token 的对话引用：保持原行为（照发）
  assert.deepEqual(usedConvs([{ id: 'old', title: '旧', text: 'T3' }], '随便').map((c) => c.id), ['old']);
});

test('bubbleConvTags：正文里有 @对话 token 就不再重复挂对话 chip；引用回答照旧', () => {
  const convs = [
    { id: 'a', title: '写一段Rust代码带', text: 'T1', token: '@对话·写一段Rust代码带' },
    { id: 'q', kind: 'quote', title: '回答摘要', text: 'T2' },
  ];
  // 正文里带着 @会话 token：只留引用回答 chip
  assert.deepEqual(bubbleConvTags('@对话·写一段Rust代码带 这个对话在说什么', convs).map((c) => c.id), ['q']);
  // 旧消息（正文没有 token）：对话 chip 照旧显示
  assert.deepEqual(bubbleConvTags('帮我看下这个', convs).map((c) => c.id), ['a', 'q']);
  // 只有引用回答时不受影响
  assert.deepEqual(bubbleConvTags('随便', [convs[1]]).map((c) => c.id), ['q']);
});

test('splitConvBlocks：恢复引用块时把正文里的 @会话 token 配回去（不再重复挂 chip）', () => {
  const NL = String.fromCharCode(10);
  const raw = '@对话·写一段Rust代码带 这个对话在说什么' + NL + NL + '【引用对话：写一段Rust代码带】' + NL + '用户: 问题' + NL + '助手: 回答' + NL + '【引用对话结束】';
  const r = splitConvBlocks(raw);
  assert.equal(r.text, '@对话·写一段Rust代码带 这个对话在说什么');
  assert.equal(r.convs.length, 1);
  assert.equal(r.convs[0].token, '@对话·写一段Rust代码带', 'token 要配回引用条目');
  assert.deepEqual(bubbleConvTags(r.text, r.convs), [], '配回后气泡不再重复挂 chip');
  // 旧消息（正文没有 token）保持没有 token，照旧显示 chip
  const old = splitConvBlocks('帮我看下' + NL + NL + '【引用对话：旧对话】' + NL + '用户: 问题' + NL + '【引用对话结束】');
  assert.equal(old.convs[0].token, undefined);
});

test('bindConvTokens：同标题多条按序号配，引用回答不参与', () => {
  const convs = [
    { title: '甲', text: 'T1' },
    { title: '甲', text: 'T2' },
    { kind: 'quote', title: '回答', text: 'Q' },
  ];
  // 正文里 token 顺序被打乱也按序号配：无序号给第一条，2 给第二条
  const out = bindConvTokens(convs, '@对话·甲2 @对话·甲 正文');
  assert.equal(out[0].token, '@对话·甲');
  assert.equal(out[1].token, '@对话·甲2');
  assert.equal(out[2].token, undefined);
  // 没有匹配 token 的旧引用保持原样
  assert.equal(bindConvTokens([{ title: '乙', text: 'T' }], '普通消息')[0].token, undefined);
});

test('highlightComposer：只给菜单插入的 token 上色，手打的 /、@ 保持普通文字', () => {
  const text = '/pdf @foo 手打的';
  // 不传 tokens：全上色（气泡历史着色口径）
  assert.equal((highlightComposer(text).match(/class="ref"/g) || []).length, 2);
  // 传 tokens：只给 /pdf 上色，@foo 是普通文字
  const html = highlightComposer(text, ['/pdf']);
  assert.equal((html.match(/class="ref"/g) || []).length, 1);
  assert.ok(html.includes('<span class="ref">/pdf</span>'));
  assert.ok(html.includes('@foo'));
  assert.ok(!html.includes('<span class="ref">@foo</span>'));
});

test('pruneRefTokens / refTokenPresent：token 删掉或改字后不再算引用', () => {
  assert.deepEqual(pruneRefTokens(['/pdf', '@a.md'], '/pdf 和 @a.md 都在'), ['/pdf', '@a.md']);
  assert.deepEqual(pruneRefTokens(['/pdf', '@a.md'], '/pdf 和 @a.md2'), ['/pdf'], '不是完整边界不算');
  assert.deepEqual(pruneRefTokens(['/pdf'], '删掉了'), []);
  assert.equal(refTokenPresent('x/pdf', '/pdf'), false);
  assert.equal(refTokenPresent('/pdf x', '/pdf'), true);
});

test('tokensIn：编辑旧消息时取正文里的引用 token（去重）', () => {
  assert.deepEqual(tokensIn('/pdf @a.md /pdf'), ['/pdf', '@a.md']);
});

test('deleteTargetsFromView：按视图顺序发目标（从下往上勾不会倒序）', () => {
  const list = [
    { id: 'u1', role: 'user', content: '你好' },
    { id: 'a1', role: 'assistant', content: '你好！有什么可以帮你的？' },
    { id: 'u2', role: 'user', content: '你是什么模型' },
    { id: 'a2', role: 'assistant', content: '我是DeepSeek。' },
  ];
  // 2026-11-30 真机：勾相邻两条、后勾上面那条 → msgSelected 是点击顺序，
  // 服务端按序匹配只配上一条，报「1 条没匹配上」。目标必须按视图顺序给。
  assert.deepEqual(deleteTargetsFromView(list, ['a2', 'u2']), [
    { role: 'user', content: '你是什么模型' },
    { role: 'assistant', content: '我是DeepSeek。' },
  ]);
});

test('deleteTargetsFromView：多步回答按正文段拆目标，排队气泡/纯工具段不发', () => {
  const list = [
    { id: 'u1', role: 'user', content: '看看目录', queued: true },
    { id: 'u2', role: 'user', content: '帮我改一下' },
    {
      id: 'a1',
      role: 'assistant',
      content: '我先看看。改好了。',
      parts: [
        { type: 'thinking', text: '想一下' },
        { type: 'content', text: '我先看看。' },
        { type: 'tool', name: 'shell' },
        { type: 'content', text: '改好了。' },
      ],
    },
    { id: 'a2', role: 'assistant', content: '还有别的吗？', parts: [{ type: 'content', text: '还有别的吗？' }] },
    { id: 'a3', role: 'assistant', content: '', parts: [{ type: 'tool', name: 'shell' }] },
  ];
  assert.deepEqual(deleteTargetsFromView(list, ['a1', 'u1', 'u2', 'a2', 'a3']), [
    { role: 'user', content: '帮我改一下' },
    { role: 'assistant', content: '我先看看。' },
    { role: 'assistant', content: '改好了。' },
    { role: 'assistant', content: '还有别的吗？' },
  ]);
});

import { splitRefLine as _splitRefLine } from '../src/lib/chat.js';
test('splitRefLine 还原末尾的 /能力 @文件 引用行', () => {
  const r = _splitRefLine('看看这个\n/安卓模拟器 /mcp__demo @src/a.rs');
  assert.equal(r.text, '看看这个');
  assert.equal(r.files[0].path, 'src/a.rs');
  assert.equal(r.abilities[0].ref, '/安卓模拟器');
  assert.equal(r.abilities[0].kind, 'skill');
  assert.equal(r.abilities[1].ref, '/mcp__demo');
  assert.equal(r.abilities[1].kind, 'mcp');
  assert.equal(r.abilities[1].name, 'demo');
  const plain = _splitRefLine('普通文字 不含引用');
  assert.equal(plain.text, '普通文字 不含引用');
  assert.equal(plain.abilities.length + plain.files.length, 0);
});

import { turnChangedFiles as _turnChangedFiles } from '../src/lib/chat.js';
test('turnChangedFiles 保留同一文件同一轮的全部 diffIds 与 ops', () => {
  const m = {
    role: 'assistant',
    parts: [
      { type: 'tool', name: 'write_file', args: JSON.stringify({ path: 'a.js' }), adds: 10, dels: 0, diffId: 'd1' },
      { type: 'tool', name: 'edit_file', args: JSON.stringify({ path: 'a.js' }), adds: 3, dels: 1, diffId: 'd2' },
      { type: 'tool', name: 'edit_file', args: JSON.stringify({ path: 'a.js' }), adds: 2, dels: 0, diffId: 'd3' },
    ],
  };
  const r = _turnChangedFiles(m);
  assert.equal(r.files.length, 1);
  assert.equal(r.files[0].adds, 15);
  assert.equal(r.files[0].dels, 1);
  assert.deepEqual(r.files[0].diffIds, ['d1', 'd2', 'd3']);
  assert.equal(r.files[0].ops.length, 3);
});

import {
  thinkingPreviewLine as _thinkingPreviewLine,
  thinkingStreamLine as _thinkingStreamLine,
  splitProcessItems as _splitProcessItems,
  parseToolFileEntries as _parseToolFileEntries,
} from '../src/lib/chat.js';

test('parseToolFileEntries：从 search / files_only / code_index 抽出可点击文件列表', () => {
  const hits = _parseToolFileEntries(
    'search',
    '{"query":"fn main"}',
    'src/main.rs:14:fn main() -> Result<()> {\n--\n//?/C:/Users/x/ws/src/cli.rs:88:    // fn main\n'
  );
  assert.equal(hits.length, 2);
  assert.equal(hits[0].path, 'src/main.rs');
  assert.equal(hits[0].name, 'main.rs');
  assert.equal(hits[0].line, 14);
  assert.equal(hits[0].snippet, 'fn main() -> Result<()> {');
  assert.equal(hits[1].path, 'C:/Users/x/ws/src/cli.rs');
  assert.equal(hits[1].name, 'cli.rs');
  assert.equal(hits[1].line, 88);

  const files = _parseToolFileEntries(
    'search',
    '{"files_only":true}',
    'src/main.rs\nweb/src/App.svelte\n…（共 120 个文件，已显示前 200 个）'
  );
  assert.equal(files.length, 2);
  assert.deepEqual(files.map((f) => f.path), ['src/main.rs', 'web/src/App.svelte']);
  assert.equal(files[1].dir, 'web/src');

  const idx = _parseToolFileEntries(
    'code_index',
    '{"action":"symbols","query":"main"}',
    'fn main  src/main.rs:14\nstruct App  src/app.rs:5'
  );
  assert.equal(idx.length, 2);
  assert.equal(idx[0].path, 'src/main.rs');
  assert.equal(idx[0].line, 14);
});

test('thinkingPreviewLine：单行摘要（剥离常见 Markdown 标记，完成态取首条有效行）', () => {
  assert.equal(_thinkingPreviewLine('**先看目录**\n然后改代码', false), '先看目录');
  assert.equal(_thinkingPreviewLine('### 先看 `chat.css`\n- 检查遮罩', false), '先看 chat.css');
  assert.equal(
    _thinkingPreviewLine('第一段首行\n第一段次行\n\n**第二段目标**\n正在继续推演', true),
    '第二段目标',
    '流式态应前进到最新已完成段落的首行'
  );
  assert.equal(_thinkingPreviewLine('仍在首段输入中', true), '仍在首段输入中');
  assert.equal(_thinkingPreviewLine('   \n  ', false), '');
});

test('thinkingStreamLine：流式单行思考连续串流（无卡死、剥半截 Markdown、超长整块裁头）', () => {
  assert.equal(
    _thinkingStreamLine('第一段首行\n第一段次行\n\n**第二段目标**\n正在继续推演'),
    '第一段首行 第一段次行 · 第二段目标 正在继续推演'
  );
  assert.equal(_thinkingStreamLine('### 分析 `foo_bar` 逻辑\n- 检查样式*'), '分析 foo_bar 逻辑 检查样式');
  assert.equal(_thinkingStreamLine('*'), '');
  assert.equal(_thinkingStreamLine('### '), '');
  const longText = '甲'.repeat(4000);
  const sliced = _thinkingStreamLine(longText);
  assert.equal(sliced.length, 2800, '超过 3600 字应按 1200 字整块裁头，避免逐字截断跳动');
});

test('splitProcessItems：常规 1~9 步不套娃折叠，超过 9 步自动折成省略行且不折运行项', () => {
  const mkTool = (name, status = 'ok') => ({ type: 'tool', name, status });
  const short = [
    { type: 'thinking', text: 'a', done: true },
    mkTool('web_search'),
    mkTool('web_fetch'),
    { type: 'thinking', text: 'b', done: true },
    mkTool('web_search'),
    mkTool('web_fetch'),
    { type: 'thinking', text: 'c', done: true },
  ];
  assert.equal(_splitProcessItems(short, false).canFold, false, '7 步常规搜索不应触发套娃折叠');

  const many = [
    { type: 'thinking', text: 'a', done: true },
    mkTool('browser'),
    mkTool('browser'),
    mkTool('search'),
    mkTool('read_file'),
    mkTool('web_search'),
    mkTool('browser'),
    mkTool('read_file'),
    mkTool('browser'),
    mkTool('browser', 'running'),
  ];
  const folded = _splitProcessItems(many, false);
  assert.equal(folded.canFold, true);
  assert.equal(folded.foldedCount, 6);
  assert.equal(folded.visible.length, 4);
  assert.equal(folded.visible[0].origIndex, 6);
  assert.equal(folded.foldedTitle, '展开前面 6 步');
  assert.ok(folded.foldedDetail.includes('浏览器 2'));

  // 展开全部后所有步骤可见且仍提供收起开关
  const expanded = _splitProcessItems(many, true);
  assert.equal(expanded.canFold, true);
  assert.equal(expanded.foldedCount, 0);
  assert.equal(expanded.foldedTitle, '收起前面 6 步');
  assert.equal(expanded.visible.length, 10);

  // 第 2 步仍在运行中时，不会把运行中的项折进隐藏区
  const earlyRunning = [
    mkTool('read_file'),
    mkTool('shell', 'running'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
    mkTool('browser'),
  ];
  assert.equal(_splitProcessItems(earlyRunning, false).foldedCount, 0);
});

test('fileTypeIconSvg：覆盖常见编程语言、框架、配置、文档、媒体、压缩包与特殊工程文件名', () => {
  const samples = [
    // 前端框架 / Web
    'App.svelte', 'Home.vue', 'Index.astro', 'Button.tsx', 'Card.jsx', 'types.d.ts',
    'util.ts', 'app.mjs', 'index.html', 'layout.xml', 'style.css', 'theme.scss',
    'logo.svg', 'mod.wasm', 'schema.graphql', 'schema.prisma',
    // 后端与系统语言
    'main.rs', 'train.py', 'demo.ipynb', 'server.go', 'core.c', 'engine.cpp', 'api.hpp',
    'Program.cs', 'Main.java', 'App.kt', 'View.swift', 'Bridge.mm', 'main.dart',
    'app.rb', 'index.php', 'init.lua', 'build.zig', 'app.nim', 'worker.ex', 'Main.hs',
    'model.jl', 'stats.r', 'tool.pl', 'Token.sol', 'api.proto', 'frag.wgsl',
    'flake.nix', 'main.tf', 'boot.asm',
    // 脚本、构建与特殊文件名
    'deploy.ps1', 'run.sh', 'build.bat', 'Dockerfile', 'docker-compose.yml',
    '.gitignore', '.env.local', 'Makefile', 'CMakeLists.txt', 'Cargo.toml',
    'Cargo.lock', 'package.json', 'package-lock.json', 'tsconfig.json', 'go.mod',
    'LICENSE', 'README.md', '.bashrc', '.editorconfig',
    // 数据、配置、数据库、日志、证书
    'data.json', 'ci.yaml', 'config.toml', 'app.ini', 'schema.sql', 'app.sqlite3',
    'table.csv', 'server.log', 'fix.patch', 'server.pem',
    // 文档、Office、电子书
    'notes.md', 'readme.txt', 'paper.pdf', 'report.docx', 'budget.xlsx', 'slides.pptx',
    'thesis.tex', 'book.epub',
    // 媒体、设计、3D、字体、压缩包、可执行与二进制
    'photo.png', 'pic.avif', 'mockup.fig', 'clip.mp4', 'song.flac', 'mesh.glb',
    'Inter.woff2', 'release.zip', 'bundle.tar.zst', 'Setup.exe', 'core.dll',
  ];
  for (const name of samples) {
    const svg = fileTypeIconSvg(name);
    assert.ok(svg && svg.startsWith('<svg') && svg.endsWith('</svg>'), `缺少文件图标: ${name}`);
    assert.ok(svg.includes('style="color:'), `图标缺少语义色: ${name}`);
  }
  // Windows 路径 / UNC 路径正常识别
  assert.ok(fileTypeIconSvg('\\\\?\\C:\\repo\\src\\App.vue')?.startsWith('<svg'));
  assert.ok(fileTypeIconSvg('C:\\Users\\demo\\report.pdf')?.startsWith('<svg'));
  // 无扩展名未知文件返回 null（走通用文件图标回退）
  assert.equal(fileTypeIconSvg('some_unknown_file'), null);
  assert.equal(fileTypeIconSvg('archive.unknownext123'), null);
  assert.equal(fileTypeIconSvg(''), null);

  // 回归：即使 search 参数带了历史 files_only:true，只要输出是 path:line:snippet 仍拆出干净文件名与正确图标
  const tmLegacy = toolMeta(
    'search',
    JSON.stringify({ query: 'random', files_only: true }),
    'aether-pure.html:398: const u = Math.random();\naether-pure.html:400: const r = rMin + Math.random();\n.gitignore:4:*.log'
  );
  assert.equal(tmLegacy.meta, '3 处匹配');
  assert.equal(tmLegacy.inlineFiles.length, 2);
  assert.equal(tmLegacy.inlineFiles[0].path, 'aether-pure.html');
  assert.equal(tmLegacy.inlineFiles[0].name, 'aether-pure.html');
  assert.equal(tmLegacy.inlineFiles[0].line, 398);
  assert.ok(tmLegacy.inlineFiles[0].iconSvg.includes('#fb923c'), 'HTML 文件应显示橙色 HTML 图标');
  assert.equal(tmLegacy.inlineFiles[1].path, '.gitignore');
  assert.equal(tmLegacy.inlineFiles[1].line, 4);
  assert.ok(tmLegacy.inlineFiles[1].iconSvg.includes('#f97316'), '.gitignore 应显示橙色 Git 图标，不能被 *.log 误判');
});

test('18 工具收拢后的展示：read_file 分页、index、shell 统一图标、subagent、manage 与统一系统通知', () => {
  // read_file 带 page 显示 #P2
  const rf = toolMeta('read_file', JSON.stringify({ path: 'logs/app.log', page: 2, page_size: 200 }));
  assert.equal(rf.label, '读取文件');
  assert.equal(rf.subject, 'app.log');
  assert.equal(rf.range, '#P2');

  // index(grep) 走搜索图标 + 命中文件提取；index(symbols) 走查符号 + code_index 图标
  const ig = toolMeta('index', JSON.stringify({ query: 'wake' }), 'src/server/wakeup.rs:12:pub fn bump()');
  assert.equal(ig.label, '代码搜索');
  assert.equal(ig.icon, 'search');
  assert.equal(ig.inlineFiles.length, 1);
  assert.equal(ig.inlineFiles[0].path, 'src/server/wakeup.rs');
  assert.equal(parseToolFileEntries('index', JSON.stringify({ action: 'grep', query: 'x' }), 'src/a.rs:3:hi').length, 1);

  const isym = toolMeta('index', JSON.stringify({ action: 'symbols', query: 'WakeItem' }));
  assert.equal(isym.label, '查符号');
  assert.equal(isym.icon, 'search');

  // shell 执行 git 命令统一使用 shell/terminal 图标与运行命令标签
  const sg = toolMeta('shell', JSON.stringify({ command: 'git -C repo diff src/main.rs' }));
  assert.equal(sg.icon, 'terminal');
  assert.equal(sg.label, '运行命令');
  assert.equal(sg.subject, 'git -C repo diff src/main.rs');

  const sn = toolMeta('shell', JSON.stringify({ command: 'npm test' }));
  assert.equal(sn.icon, 'terminal');
  assert.equal(sn.label, '运行命令');

  // subagent 三动作 + worktree 徽标
  const sa = toolMeta('subagent', JSON.stringify({ action: 'spawn', label: '代码重构', task: '...', isolation: 'worktree' }));
  assert.equal(sa.label, '子代理');
  assert.equal(sa.meta, 'worktree');
  const ss = toolMeta('subagent', JSON.stringify({ action: 'stop', label: '代码重构' }));
  assert.equal(ss.label, '停止子代理');
  assert.equal(ss.icon, 'bot');
  const sl = toolMeta('subagent', JSON.stringify({ action: 'list' }));
  assert.equal(sl.label, '查看子代理');

  // manage 6 域动态映射（图标统一跟随父工具 settings）
  assert.equal(toolMeta('manage', JSON.stringify({ domain: 'skill', action: 'read', name: 'docx' })).label, '读取技能');
  assert.equal(toolMeta('manage', JSON.stringify({ domain: 'mcp', action: 'list' })).icon, 'settings');
  assert.equal(toolMeta('manage', JSON.stringify({ domain: 'schedule', action: 'list' })).label, '定时任务');
  assert.equal(toolMeta('manage', JSON.stringify({ domain: 'session', action: 'open', id: 's1' })).icon, 'settings');

  // 统一系统通知解析（单条后台任务 / 单条子代理 / 合批 / 旧格式兼容）
  const singleSub = '[系统通知 - 非用户输入]\n子代理已完成：代码审计（dispatch=d1，状态=done，耗时=3.2s，输入 token=100）\n--- 子代理结论 ---\nOK';
  assert.equal(isBgTaskWakeMsg(singleSub), true);
  assert.equal(wakeBadgeLabel(singleSub), '子代理');
  assert.equal(parseBgTaskWakeSummary(singleSub), '代码审计 · done · 3.2s');

  const batched = '[系统通知 - 非用户输入]\n以下 2 项后台执行已同时完成（已合并通知）：\n\n--- [1/2] 后台任务：cargo test（exited）---\nok\n\n--- [2/2] 子代理：文档核对（done）---\nok';
  assert.equal(isBgTaskWakeMsg(batched), true);
  assert.equal(wakeBadgeLabel(batched), '系统通知');
  assert.equal(parseBgTaskWakeSummary(batched), '2 项已完成 · cargo test、文档核对');

  const legacy = '<system-reminder>\n后台任务已完成：bg-1（构建）\n状态：exited（exit=0，耗时 1.5s）\n</system-reminder>';
  assert.equal(isBgTaskWakeMsg(legacy), true);
  assert.equal(wakeBadgeLabel(legacy), '后台任务');
  assert.ok(parseBgTaskWakeSummary(legacy).includes('bg-1（构建）'));
});
