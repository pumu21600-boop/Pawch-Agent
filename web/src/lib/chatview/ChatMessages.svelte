<script>
  // 聊天区消息渲染（2026-11-15 阶段 C，自 App.svelte 逐字平移）：启动失败行/空态引导/用户与
  // 助手气泡、过程块（思考回放+工具卡+审批记录）、引导行、排队气泡、压缩标记、消息附件
  // （视频无帧降级）、多选、编辑态、详情弹窗入口。滚动壳（chat-body）与「回到底部」留根——
  // 钉底/估位/滚动锚定是根上的滚动状态机；折叠开合/跟随态/滚动容器 els/视频降级是组件私有
  // 随之走。动作事件上行。
  // 样式：聊天样式已下沉至 web/src/lib/chatview/chat.css（由 App.svelte 引入）。
  import { createEventDispatcher } from 'svelte';
  import { md, highlightText, splitContentSegments } from '../md.js';
  import InteractiveEmbed from './InteractiveEmbed.svelte';
  import { fmtDurCn, messageParts, buildMessageBlocks, completedHasProcess, processSummary, processIsLive, toolMeta, parseToolFileEntries, parseArgs, prettyArgs, userMsgHtml, finalAnswerText, bubbleConvTags, turnChangedFiles, thinkingPreviewLine, thinkingStreamLine, extractScreenshotPath, fileTypeIconSvg, isBgTaskWakeMsg, parseBgTaskWakeSummary, wakeBadgeLabel } from '../chat.js';
  import { scrollFade } from '../scrollFade.js';
  import MsgCopyButton from './MsgCopyButton.svelte';
  const dispatch = createEventDispatcher();

  export let sessionKey = '';
  export let messageChunks = [];
  export let messages = [];
  export let startupError = '';
  export let msgSelectMode = false;
  export let msgSelected = [];
  export let nowTick = 0; // 实时计时滴答（根上流式期间每秒更新）
  export let tailCompactMarker = null;
  export let scrollSpacerPx = 0;

  // 长用户消息自由收起/展开（超过 ~5 行自动折叠，底部柔淡渐隐）
  const USER_FOLD_LIMIT = 132;
  let userMsgOverflow = {};
  let userMsgExpanded = {};
  let turnChangesOpen = {};
  function toggleUserFold(id) {
    userMsgExpanded = { ...userMsgExpanded, [id]: !userMsgExpanded[id] };
  }
  function toggleTurnChanges(id) {
    turnChangesOpen = { ...turnChangesOpen, [id]: !turnChangesOpen[id] };
  }
  function splitPathParts(p) {
    const clean = String(p || '').replace(/\\/g, '/');
    const idx = clean.lastIndexOf('/');
    if (idx < 0) return { name: clean, dir: '' };
    return { name: clean.slice(idx + 1), dir: clean.slice(0, idx) };
  }
  function observeUserText(node, id) {
    let curId = id;
    const check = () => {
      const over = node.scrollHeight > USER_FOLD_LIMIT;
      if (!!userMsgOverflow[curId] !== over) {
        userMsgOverflow = { ...userMsgOverflow, [curId]: over };
      }
    };
    requestAnimationFrame(check);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(check) : null;
    if (ro) ro.observe(node);
    return {
      update(nextId) {
        curId = nextId;
        requestAnimationFrame(check);
      },
      destroy() {
        if (ro) ro.disconnect();
      },
    };
  }

  // 折叠/跟随/视频降级：本组件私有（根上没有别的写入方）
    // 思考与工具按真实发生顺序合成「过程块」；点过程行展开。流式期间默认展开，
  // 收尾后默认收起（跑完只留结尾语）。
  let processOpenMap = {}; // `${msgId}:${live|done}:${blockIndex}` → true=展开
  // 单段思考的展开态（DSH 同款）：默认无论流式还是完成态都收为单行实时预览，
  // 点击即可恢复展开成完整思考块，再点收起回单行。
  let thinkOpenMap = {}; // `${msgId}:${blockIndex}:${itemIndex}` → true=展开
  function toggleThink(key, currentlyOpen) {
    thinkOpenMap = { ...thinkOpenMap, [key]: !currentlyOpen };
  }

  // 流式单行思考的 GPU 平滑横向跟随（translate3d + dt 归一指数阻尼）：
  // 1) 未超出容器宽时自然左对齐、无遮罩；
  // 2) 超出宽后按 60/120Hz 帧率平滑左移跟随最新 token，左侧柔淡隐去旧字、右侧赶进度时柔淡显入；
  // 3) 思考结束收口为首行摘要时触发轻柔淡入，消除生硬回弹与省略号突跳。
  function thinkStreamGlide(node, init = { active: false, text: '' }) {
    let active = !!init?.active;
    let prevText = String(init?.text || '');
    let curX = 0;
    let targetX = 0;
    let prevScrollWidth = 0;
    let rafId = 0;
    let lastTs = 0;
    let settleTimer = 0;
    // 注：不跟 prefers-reduced-motion 关闭平滑跟随（本机 Windows 客户区动画关闭会被 WebView2 映射为 reduce）
    const reducedMotion = () => false;

    const getInner = () => node.querySelector('.think-summary-text');

    const syncEdgeMasks = () => {
      if (!active) {
        node.removeAttribute('data-fade-left');
        node.removeAttribute('data-fade-right');
        return;
      }
      if (curX > 2) node.setAttribute('data-fade-left', '');
      else node.removeAttribute('data-fade-left');
      if (targetX - curX > 3) node.setAttribute('data-fade-right', '');
      else node.removeAttribute('data-fade-right');
    };

    const applyX = () => {
      const inner = getInner();
      if (!inner) return;
      inner.style.transform = curX > 0.05 ? `translate3d(${-curX.toFixed(2)}px, 0, 0)` : '';
      syncEdgeMasks();
    };

    const stopRaf = () => {
      if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
      lastTs = 0;
    };

    const step = (now) => {
      rafId = 0;
      if (!active) return;
      const dt = lastTs ? Math.min(0.05, Math.max(0.004, (now - lastTs) / 1000)) : 1 / 60;
      lastTs = now;
      const diff = targetX - curX;
      if (reducedMotion() || Math.abs(diff) < 0.25) {
        curX = targetX;
        applyX();
        lastTs = 0;
        return;
      }
      // k=9：约 250ms 柔和追上 90%，抹平 SSE 分片突发跳跃又不拖沓
      curX += diff * (1 - Math.exp(-9 * dt));
      applyX();
      rafId = requestAnimationFrame(step);
    };

    const measure = (nextText, fromResize = false) => {
      const inner = getInner();
      if (!inner || !active) return;
      const nextWidth = inner.scrollWidth;
      const maxOffset = Math.max(0, nextWidth - node.clientWidth);
      if (!fromResize && prevText && nextText !== prevText && !nextText.startsWith(prevText)) {
        // 识别超长思考裁头（新串开头仍能在旧串里找到）：同步补偿 curX，视觉零跳动
        const probe = nextText.slice(0, Math.min(24, nextText.length));
        if (probe.length >= 8 && prevText.includes(probe) && prevScrollWidth > nextWidth) {
          curX = Math.max(0, curX - (prevScrollWidth - nextWidth));
          applyX();
        } else {
          curX = 0;
          applyX();
        }
      }
      prevScrollWidth = nextWidth;
      targetX = maxOffset;
      if (curX > targetX) {
        curX = targetX;
        applyX();
      }
      if (reducedMotion()) {
        curX = targetX;
        applyX();
      } else if (Math.abs(targetX - curX) >= 0.25) {
        if (!rafId) rafId = requestAnimationFrame(step);
      } else {
        syncEdgeMasks();
      }
    };

    const ro =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver(() => {
            if (active) measure(prevText, true);
          })
        : null;
    if (ro) ro.observe(node);

    if (active) {
      // 首次挂载时若已有较长思考（如中途收起或切回正在思考的会话），直接锚定在尾部，后续新字再平滑跟进
      requestAnimationFrame(() => {
        const inner = getInner();
        if (!inner || !active) return;
        const nextWidth = inner.scrollWidth;
        prevScrollWidth = nextWidth;
        targetX = Math.max(0, nextWidth - node.clientWidth);
        curX = targetX;
        applyX();
      });
    }

    return {
      update(next = { active: false, text: '' }) {
        const nextActive = !!next?.active;
        const nextText = String(next?.text || '');
        if (!nextActive && active) {
          // 流式结束 → 柔和过渡到完成态摘要
          active = false;
          stopRaf();
          curX = 0;
          targetX = 0;
          prevScrollWidth = 0;
          const inner = getInner();
          if (inner) inner.style.transform = '';
          syncEdgeMasks();
          if (!reducedMotion()) {
            node.setAttribute('data-settling', '');
            if (settleTimer) clearTimeout(settleTimer);
            settleTimer = setTimeout(() => {
              node.removeAttribute('data-settling');
              settleTimer = 0;
            }, 220);
          }
        } else if (nextActive && !active) {
          active = true;
          curX = 0;
          targetX = 0;
          prevScrollWidth = 0;
          node.removeAttribute('data-settling');
          measure(nextText, false);
        } else if (nextActive) {
          measure(nextText, false);
        }
        prevText = nextText;
      },
      destroy() {
        stopRaf();
        if (settleTimer) clearTimeout(settleTimer);
        if (ro) ro.disconnect();
      },
    };
  }
  // 流式滚动区自动跟随（思考框 / 工具参数区同一套）：新分片贴底；
  // 滚轮往上滚 → 暂停跟随（出「回到底部」按钮）
  let thinkFollowMap = {}; // `${msgId}:${blockIndex}:${itemIndex}` → 是否跟随
  let thinkBoxEls = {}; // 同上 → 思考滚动容器（bind:this）
  let toolFollowMap = {}; // 同上 → 工具参数区是否跟随（写入类工具的参数是流式补长的）
  let toolPreEls = {}; // 同上 → 工具参数滚动容器（bind:this）
  // 工具详情折叠（`${msgId}:${toolIndex}` → true=展开）：默认收起，点行展开参数/结果
  let toolFold = {};
  // 搜索/列文件展开区：默认渲染可点击文件列表；点「原始输出」可切回原始文本
  let toolRawMap = {};
  let lastClearedSessionKey = sessionKey;
  $: if (sessionKey !== lastClearedSessionKey) {
    lastClearedSessionKey = sessionKey;
    thinkFollowMap = {};
    thinkBoxEls = {};
    toolFollowMap = {};
    toolPreEls = {};
    toolFold = {};
    toolRawMap = {};
    userMsgOverflow = {};
    userMsgExpanded = {};
    turnChangesOpen = {};
  }

  function toggleToolRaw(key, cur) {
    toolRawMap = { ...toolRawMap, [key]: !cur };
  }

    // 提问只在该用户作答时出现（pendingQuestions 的交互卡）；答完立即消失——
  // 不进对话流、不留记录卡（「问题答完为什么还在」）。
  // 固定最大高度过程视口（仿 Antigravity 固定窗口滚动 + 上下边缘柔淡渐变）：
  // 1) 内容未超出时自然高度、无滚动无遮罩；
  // 2) 超出 max-height 时顶部/底部按滚动位置动态开关 data-fade-top / data-fade-bottom；
  // 3) 运行期间自动贴底跟随最新步骤，用户往上滚即暂停跟随、滚回底部恢复。
  function processScrollWindow(node, active = false) {
    let live = !!active;
    let following = live;
    let lastTop = node.scrollTop;
    const syncFade = () => {
      const topFade = node.scrollTop > 4;
      const botFade = node.scrollHeight - node.scrollTop - node.clientHeight > 4;
      if (topFade) node.setAttribute('data-fade-top', '');
      else node.removeAttribute('data-fade-top');
      if (botFade) node.setAttribute('data-fade-bottom', '');
      else node.removeAttribute('data-fade-bottom');
    };
    const stick = () => {
      node.scrollTop = node.scrollHeight;
      lastTop = node.scrollTop;
      syncFade();
    };
    const nearBottom = () => node.scrollHeight - node.scrollTop - node.clientHeight < 20;
    const onScroll = () => {
      const t = node.scrollTop;
      if (live) {
        if (t < lastTop - 1) following = false;
        else if (nearBottom()) following = true;
      }
      lastTop = t;
      syncFade();
    };
    const onWheel = (e) => {
      if (live && e.deltaY < 0) following = false;
    };
    const mo = new MutationObserver(() => {
      if (live && following) stick();
      else syncFade();
    });
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(syncFade) : null;
    node.addEventListener('scroll', onScroll, { passive: true });
    node.addEventListener('wheel', onWheel, { passive: true });
    mo.observe(node, { childList: true, characterData: true, subtree: true });
    if (ro) ro.observe(node);
    requestAnimationFrame(() => {
      if (live) stick();
      else syncFade();
    });
    return {
      update(next) {
        const nl = !!next;
        if (nl && !live) {
          following = true;
          stick();
        } else {
          syncFade();
        }
        live = nl;
      },
      destroy() {
        node.removeEventListener('scroll', onScroll);
        node.removeEventListener('wheel', onWheel);
        mo.disconnect();
        if (ro) ro.disconnect();
      },
    };
  }

  function toggleProcess(key, currentlyOpen) {
    processOpenMap = { ...processOpenMap, [key]: !currentlyOpen };
    if (!currentlyOpen) dispatch('expand');
  }
  function toggleToolDetail(msgId, idx, currentlyOpen) {
    toolFold = { ...toolFold, [`${msgId}:${idx}`]: !currentlyOpen };
    if (!currentlyOpen) dispatch('expand');
  }

    function followScroll(node, active = true) {
    let following = true;
    let live = !!active;
    let lastTop = node.scrollTop;
    const nearBottom = () => node.scrollHeight - node.scrollTop - node.clientHeight < 24;
    const setFollowing = (nf) => {
      if (nf === following) return;
      following = nf;
      node.dispatchEvent(new CustomEvent('followchange', { detail: { following: nf } }));
    };
    const stick = () => {
      node.scrollTop = node.scrollHeight;
      lastTop = node.scrollTop;
    };
    const onScroll = () => {
      const t = node.scrollTop;
      if (t < lastTop - 1) setFollowing(false); // 上移=用户意图（跟随只会向下拽）
      else if (nearBottom()) setFollowing(true); // 滚回底部恢复跟随
      lastTop = t;
    };
    const onWheel = (e) => {
      if (e.deltaY < 0) setFollowing(false);
    };
    const onTouchStart = () => setFollowing(false);
    const mo = new MutationObserver(() => {
      if (live && following) stick();
    });
    node.addEventListener('scroll', onScroll, { passive: true });
    node.addEventListener('wheel', onWheel, { passive: true });
    node.addEventListener('touchstart', onTouchStart, { passive: true });
    mo.observe(node, { childList: true, characterData: true, subtree: true });
    if (live) stick();
    return {
      update(next) {
        const nl = !!next;
        if (nl && !live) {
          // 重新进入流式（新一轮思考）：恢复跟随并贴底
          following = true;
          setFollowing(true);
          stick();
        }
        live = nl;
      },
      destroy() {
        node.removeEventListener('scroll', onScroll);
        node.removeEventListener('wheel', onWheel);
        node.removeEventListener('touchstart', onTouchStart);
        mo.disconnect();
      },
    };
  }
  /// 回到底部（思考框 / 工具参数区共用）：滚到底后 scroll 事件会自行恢复跟随
  function jumpScroll(el) {
    if (el) el.scrollTop = el.scrollHeight;
  }

    // 调用方在收尾态取最后一张摊开，中途一律不摊；要看中间的走工具行点主语开侧栏预览。
  // 只认工作区图片，别的链接不放。
  // 回答正文里已经用 markdown 展示过的同一张图不再自动铺一遍（2026-11-24 用户实测：
  // 回答里嵌了截图，收尾又补了最后一张，同图在气泡里出现两次）。
  function embeddedShotUrls(m) {
    const urls = new Set();
    const re = /!\[[^\]]*\]\((\/api\/workspace\/[^)\s]+)\)/g;
    for (const hit of String(finalAnswerText(m) || '').matchAll(re)) {
      urls.add(hit[1]);
      try {
        urls.add(decodeURIComponent(hit[1]));
      } catch {}
    }
    return urls;
  }
  function shotsFromParts(parts, embedded = new Set()) {
    const out = [];
    for (const p of parts || []) {
      if (p.type !== 'tool' || !p.preview || !p.preview.includes('/api/workspace/')) continue;
      const m = /!\[[^\]]*\]\((\/api\/workspace\/[^)\s]+)\)/.exec(p.preview);
      if (!m) continue;
      let decoded = m[1];
      try {
        decoded = decodeURIComponent(m[1]);
      } catch {}
      if (embedded.has(m[1]) || embedded.has(decoded)) continue; // 正文已经展示了这张
      if (!out.includes(m[1])) out.push(m[1]);
    }
    return out;
  }
  // 工具行可点的主语 → 侧栏预览路径（ZCode 式：行上只有文件名，点一下侧边栏看
  // 内容/图，平时不摊截图）。文件工具从参数拿完整路径（半截 JSON 参数点了没用，
  // 只认解析成功的）；截图从结果动作文本里拿 screenshots/*.png（结果到了才可点）。
  function toolPreviewPath(it) {
    const toolName = String(it.name || '');
    const o = parseArgs(it.args);
    if (o && !o.files_only) {
      const isSearchTool = /^(search|code_index)$/i.test(toolName);
      for (const k of ['path', 'file_path', 'file', 'filename']) {
        const v = o[k];
        if (typeof v === 'string') {
          const t = v.trim();
          if (!t || t === '.' || t === './' || t === '.\\') continue;
          // search / code_index 的 path 往往是目录（如 src），只有明确带文件后缀才当单文件预览
          if (isSearchTool && !/\.[a-z0-9]{1,10}$/i.test(t.split(/[\\/]/).pop() || '')) continue;
          return t;
        }
      }
    }
    // 截图工具输出提取路径（支持 /api/workspace/raw?path=...、相对 screenshots/ 路径及「截图已保存：」）
    if (it.preview && /^(browser|computer|android)$/i.test(toolName)) {
      return extractScreenshotPath(it.preview);
    }
    return null;
  }

  function hasNonEmptyArgs(args) {
    if (!args) return false;
    const o = parseArgs(args);
    if (o && typeof o === 'object' && !Array.isArray(o)) return Object.keys(o).length > 0;
    return String(args).trim() !== '' && String(args).trim() !== '{}';
  }

  function formatToolPreview(text) {
    const s = String(text || '').trim();
    if (s.startsWith('{') || s.startsWith('[')) {
      return { text: prettyArgs(s), lang: 'json' };
    }
    return { text: String(text || ''), lang: 'output' };
  }

    function fmtTs(ts) {
    if (!ts) return '';
    const d = new Date(ts);
    const p = (n) => String(n).padStart(2, '0');
    return `${p(d.getHours())}:${p(d.getMinutes())}`;
  }

    //  对钉底的人只会造成「这一帧不跟、下一帧再补」的两段式上弹。）
  // 压缩失败态（刷新后从文件重建的标记行没有 state，靠文案识别；2026-11-10）
  function compactFailed(m) {
    return !!m && m.kind === 'compact_marker'
      && (m.state === 'failed' || (typeof m.content === 'string' && m.content.includes('压缩失败')));
  }

    // loadedmetadata 时 videoWidth===0 即「没有可解码画面」：降级成文件条，点击用系统播放器打开。
  let vidNoFrame = {};
  function vidNoFrameKey(m, a) {
    return (m.id || '') + '|' + (a.name || '') + '|' + (a.path || '');
  }
  function vidMetaFail(m, a, e) {
    const v = e && e.currentTarget;
    if (v && v.videoWidth) return;
    vidNoFrame = { ...vidNoFrame, [vidNoFrameKey(m, a)]: true };
  }
</script>






      {#if startupError}
        <!-- 启动失败必须可见：服务未就绪时不许只留一个空对话（2026-10-27 实测） -->
        <div class="msg error-row startup-error">
          <div class="error-bubble">{startupError}</div>
          <button class="btn ghost" on:click={() => location.replace('/?t=' + Date.now())}>重试</button>
        </div>
      {/if}
      {#if messages.length === 0}
        <div class="empty-hint"><div class="empty-title">开始新的对话</div><div class="empty-sub">输入消息后按 Enter 发送，支持粘贴截图与拖拽文件</div></div>
      {/if}
      {#each messageChunks as c, ci (c.key)}
        <!-- 块级 content-visibility（单条 .msg 的规则已挪到 .cv-chunk）；末尾块强制 visible，避免启动/切换时估高不足停在半截 -->
        <div
          class="cv-chunk"
          class:cv-tail={ci === messageChunks.length - 1}
          style:contain-intrinsic-size={`auto ${c.n * 140}px`}
        >
          {#each c.msgs as m (m.id)}
        {#if m.role === 'user'}
          {#if isBgTaskWakeMsg(m.content)}
            <div class="steer-line" title="系统通知：后台执行完成后自动唤醒">
              <span class="steer-line-badge">{wakeBadgeLabel(m.content)}</span>
              <span class="steer-line-text">{parseBgTaskWakeSummary(m.content)}</span>
            </div>
          {:else if m.steered}
            <!-- 引导消息：静默轻量行（引导不打断、不占对话气泡位） -->
            <div class="steer-line" title="引导消息：不打断当时的对话，静默并入了那一轮">
              <span class="steer-line-badge">已引导</span>
              <span class="steer-line-text">{m.content}</span>
            </div>
          {:else}
          <div class="msg user" data-mid={m.id} class:selecting={msgSelectMode} on:click={() => dispatch('selectrow', m)}>
            {#if msgSelectMode && !m.queued}
              <span class="msg-check" title="选中这条消息">
                <input type="checkbox" checked={msgSelected.includes(m.id)} tabindex="-1" />
              </span>
            {/if}
            <div class="msg-stack">
              {#if m.attachments && m.attachments.length > 0}
                <!-- 同一条消息里既有图片/视频又有文档时走卡片排版（2026-11-27）：
                     图片缩成缩略图、文件条撑成同尺寸卡片，避免「大图配小条」 -->
                {@const attHasMedia = m.attachments.some((a) => a.mime && (a.mime.startsWith('image/') || a.mime.startsWith('video/')))}
                {@const attHasFile = m.attachments.some((a) => !a.mime || !(a.mime.startsWith('image/') || a.mime.startsWith('video/') || a.mime.startsWith('audio/')))}
                <div class="msg-attachments" class:att-mixed={attHasMedia && attHasFile}>
                  {#each m.attachments as a}
                    <!-- 本轮消息带 data（data URL，即时显示）；刷新/重开会话后只剩元数据，
                         走 /api/workspace/raw 从 .attachments/ 读回（2026-11-10 修「刷新丢附件」） -->
                    {@const src = a.data || (a.path ? `/api/workspace/raw?path=${encodeURIComponent(a.path)}` : '')}
                    {#if a.mime && a.mime.startsWith('image/')}
                      <img
                        class="msg-att-img"
                        {src}
                        alt={a.name}
                        title="点击查看原图"
                        on:click={() => dispatch('imgpreview', src)}
                      />
                    {:else if a.mime && a.mime.startsWith('video/')}
                      {#if vidNoFrame[vidNoFrameKey(m, a)]}
                        {@const vidIcon = fileTypeIconSvg(a.name || a.path)}
                        <!-- 解不出画面（多为 H.265，本机 WebView2 缺解码器）：降级成文件条，
                             点击用系统默认播放器打开——预览不了不等于用不了 -->
                        <button
                          class="msg-att-file msg-att-file-act"
                          title="该视频的编码本机无法预览画面（多为 H.265/HEVC），点击用系统播放器打开"
                          on:click|stopPropagation={() => dispatch('attexternal', a)}
                        >{#if vidIcon}<span class="att-ico att-ft-ico" aria-hidden="true">{@html vidIcon}</span>{:else}<svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m8 12.5 6.5-6.5a2.8 2.8 0 0 1 4 4L9 19.5a4.5 4.5 0 0 1-6.4-6.4l8.5-8.5"/></svg>{/if} <span class="att-fname">{a.name}</span></button>
                      {:else}
                        <!-- preload=metadata + playsinline：帧信息尽早加载、内联播放（2026-11-10）。
                             src 带 #t=0.1：强制解码并显示首帧——有些环境（WebView2+手机录屏 mp4）
                             元数据读得到却不出首帧，渲染成空画面+底部播放条（2026-11-11）。
                             data URL 不能带 fragment，只对 http src 追加。 -->
                        <video
                          class="msg-att-video"
                          controls
                          preload="metadata"
                          playsinline
                          src={src.startsWith('data:') ? src : src + '#t=0.1'}
                          on:loadedmetadata={(e) => vidMetaFail(m, a, e)}
                          on:error={() => (vidNoFrame = { ...vidNoFrame, [vidNoFrameKey(m, a)]: true })}
                        >
                          <track kind="captions" />
                        </video>
                      {/if}
                    {:else if a.mime && a.mime.startsWith('audio/')}
                      <audio class="msg-att-audio" controls {src}></audio>
                    {:else}
                      {@const attIcon = fileTypeIconSvg(a.name || a.path)}
                      <div class="msg-att-file" title={a.name}>
                        {#if attIcon}
                          <span class="att-ico att-ft-ico" aria-hidden="true">{@html attIcon}</span>
                        {:else}
                          <svg class="att-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m8 12.5 6.5-6.5a2.8 2.8 0 0 1 4 4L9 19.5a4.5 4.5 0 0 1-6.4-6.4l8.5-8.5"/></svg>
                        {/if}
                        <span class="att-fname">{a.name}</span>
                      </div>
                    {/if}
                  {/each}
                </div>
              {/if}
              {#if bubbleConvTags(m.content, m.convs).length || (m.files && m.files.length) || (m.abilities && m.abilities.length)}
                <!-- 引用对话/回答、文件、能力标签与附件同口径：挂在气泡上方、右对齐，不进气泡 -->
                <div class="msg-attachments msg-tag-row">
                  {#each bubbleConvTags(m.content, m.convs) as cv}
                    <span class="conv-tag" title={cv.kind === 'quote' ? '已把这条回答作为引用附在消息里' : `已把对话「${cv.title}」作为上下文发给模型`}><span class="conv-tag-text">{cv.kind === 'quote' ? '回答' : '对话'} · {cv.title}</span></span>
                  {/each}
                  {#each m.files || [] as f (f.path)}
                    {@const refIcon = fileTypeIconSvg(f.path)}
                    <span class="conv-tag" title={`已把文件 ${f.path} 作为上下文发给模型`}>
                      {#if refIcon}
                        <span class="ft-tag-ico" aria-hidden="true">{@html refIcon}</span>
                      {:else}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M7 3.5h6.5L18 8v12.5H7z"/><path d="M13.5 3.5V8H18"/></svg>
                      {/if}
                      <span class="conv-tag-text">文件 · {f.path.split(/[\\/]/).pop()}</span>
                    </span>
                  {/each}
                  {#each m.abilities || [] as a (a.ref)}
                    <span class="conv-tag" title={`已把能力 ${a.ref} 附在消息里`}>
                      {#if a.kind === 'plugin' && a.icon}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{@html a.icon}</svg>
                      {:else if a.kind === 'plugin' || (a.ref && a.ref.startsWith('/wasm__'))}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/></svg>
                      {:else if a.kind === 'mcp'}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 21.5v-4.5"/><path d="M9 8V3M15 8V3"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/></svg>
                      {:else}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/><path d="M10 2v7l2.5-1.8L15 9V2"/></svg>
                      {/if}
                      <span class="conv-tag-text">{a.kind === 'mcp' ? 'MCP' : a.kind === 'plugin' ? '插件' : 'skill'} · {a.name}</span>
                    </span>
                  {/each}
                </div>
              {/if}              {#if m.content || m.queued || m.steered}
              <div class="bubble user-bubble">
              {#if m.content}
                <!-- /技能 与 @引用 发出去后仍带强调色（与输入框浮层同一套 token 与配色） -->
                {@const isOver = !!userMsgOverflow[m.id]}
                {@const isExp = !!userMsgExpanded[m.id]}
                <div
                  class="user-text"
                  class:clamped={isOver && !isExp}
                  use:observeUserText={m.id}
                >{@html userMsgHtml(m.content)}</div>
                {#if isOver}
                  <div class="user-fold-bar">
                    <button
                      type="button"
                      class="user-fold-btn"
                      on:click|stopPropagation={() => toggleUserFold(m.id)}
                    >
                      <span>{isExp ? '收起' : '展开全部'}</span>
                      <svg class:open={isExp} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>
                    </button>
                  </div>
                {/if}
              {/if}
              {#if m.queued}
                <div class="queued-row">
                  <span class="queued-badge">排队中 · 这一轮结束后自动发送</span>
                  <button class="queued-send" on:click={() => dispatch('sendnow', { id: m.id, mode: 'interrupt' })} title="停止当前这一轮，这条消息作为新一轮重新开始">立即发送</button>
                  <button class="queued-send" on:click={() => dispatch('sendnow', { id: m.id, mode: 'steer' })} title="不打断：跑完当前这步就并入本轮。静默生效，不占对话气泡">引导</button>
                  <button class="queued-send queued-cancel" on:click={() => dispatch('cancelqueued', m.id)} title="取消这条排队消息，不发送">取消</button>
                </div>
              {:else if m.steered}
                <div class="queued-row"><span class="queued-badge steered">已引导当前回答</span></div>
              {/if}
            </div>
              {/if}
            {#if !msgSelectMode && !m.queued}
              <!-- 操作条在消息下方：时间贴行边、功能贴另一边；图标+tooltip，不占正文 -->
              <div class="msg-meta user-meta">
                {#if m.ts}<span class="msg-ts">{fmtTs(m.ts)}</span>{/if}
                <span class="msg-acts" on:click|stopPropagation>
                  {#if m.content}
                    <MsgCopyButton text={m.content} label="复制这条消息" />
                  {/if}
                  <button class="msg-act" title="回滚：文件恢复到这条消息之前，并删掉这条和它之后的所有消息" aria-label="回滚" on:click|stopPropagation={() => dispatch('rollback', m)}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 4v5h5"/></svg>
                  </button>
                  <button class="msg-act" title="编辑并重发（会先停止正在跑的输出）" aria-label="编辑" on:click|stopPropagation={() => dispatch('beginedit', m)}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>
                  </button>
                  <button class="msg-act" title="从这条消息分叉：复制到这条消息为止的对话到新会话，原对话不动" aria-label="分叉" on:click|stopPropagation={() => dispatch('fork', m)}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M5 6.5h11"/><circle cx="18.3" cy="6.5" r="1.7"/><path d="M5 6.5c5.5 0 3.5 11 9.5 11"/><circle cx="18.3" cy="17.5" r="1.7"/></svg>
                  </button>
                  <button class="msg-act" title="多选消息：批量删除" aria-label="多选" on:click|stopPropagation={() => dispatch('enterselect')}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><path d="M14 6.5h7"/><path d="M14 17.5h7"/></svg>
                  </button>
                </span>
              </div>
            {/if}
            </div>
          </div>
          {/if}
        {:else if m.role === 'assistant'}
          {@const shots = shotsFromParts(messageParts(m), embeddedShotUrls(m))}
          {@const answer = finalAnswerText(m)}
          <div class="msg assistant" data-mid={m.id} class:selecting={msgSelectMode} on:click={() => dispatch('selectrow', m)}>
            {#if msgSelectMode && !m.streaming}
              <span class="msg-check" title="选中这条回复">
                <input type="checkbox" checked={msgSelected.includes(m.id)} tabindex="-1" />
              </span>
            {/if}
            <div class="msg-stack">
            <div class="bubble asst-bubble">
              {#if m.streaming && m.workStartedAt}
                <div class="turn-bar live">
                  <span>正在工作</span>
                  <span class="turn-time">{fmtDurCn(nowTick - m.workStartedAt)}</span>
                </div>
              {:else if m.workMs && !completedHasProcess(messageParts(m))}
                <!-- 纯问答轮（无思考/无工具）：与过程块同一行轻量样式，只是没有过程可展开 -->
                <div class="process-head static">
                  <span class="process-title">{processSummary([], m.workMs)}</span>
                </div>
              {/if}
              <!-- 过程（思考 + 工具）与正文按真实发生顺序渲染：连续的过程合成一个可展开块，
                   正文把前后过程隔开。多步任务就是「过程 → 说明 → 过程 → 最终回答」。
                   流式期间过程默认展开；收尾后默认收起，只留总结与结尾语。 -->
              {#each buildMessageBlocks(messageParts(m), m.streaming) as b, bi}
                {@const pk = `${m.id}:${m.streaming ? 'live' : 'done'}:${bi}`}
                {@const open = processOpenMap[pk] !== undefined ? processOpenMap[pk] : !!m.streaming}
                {#if b.kind === 'steer'}
                  {#if isBgTaskWakeMsg(b.text)}
                    <div class="steer-line" title="系统通知：后台执行完成后自动唤醒">
                      <span class="steer-line-badge">{wakeBadgeLabel(b.text)}</span>
                      <span class="steer-line-text">{parseBgTaskWakeSummary(b.text)}</span>
                    </div>
                  {:else}
                    <!-- 流式中的引导：真实位置隔断（完成态跟随过程折叠成摘要徽标） -->
                    <div class="steer-line" title="引导消息：不打断当时的对话，静默并入了那一轮">
                      <span class="steer-line-badge">已引导</span>
                      <span class="steer-line-text">{b.text}</span>
                    </div>
                  {/if}
                {:else if b.kind === 'process'}
                  <div class="process" class:open={open} class:live={m.streaming}>
                    <button
                      class="process-head"
                      type="button"
                      on:click={() => toggleProcess(pk, open)}
                      title={open ? '收起过程' : '展开思考与工具调用'}
                    >
                      <span class="process-title">{processSummary(b.items, !m.streaming && bi === 0 ? m.workMs : 0)}</span>
                      <svg class="process-caret" class:open={open} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>
                    </button>
                    {#if open}
                      <div class="process-body" use:processScrollWindow={m.streaming && processIsLive(b.items)}>
                        {#each b.items as it, ii (ii)}
                          {@const ik = `${pk}:${ii}`}
                          {#if it.type === 'steer'}
                            <!-- 展开后引导行出现在真实位置（折叠时只看摘要徽标） -->
                            <div class="steer-line" title="引导消息：不打断当时的对话，静默并入了那一轮">
                              <span class="steer-line-badge">已引导</span>
                              <span class="steer-line-text">{it.text}</span>
                            </div>
                          {:else if it.type === 'thinking'}
                            {@const tOpen = thinkOpenMap[ik] === true}
                            {@const tLive = m.streaming && !it.done}
                            {@const tPreview = !tOpen ? (tLive ? thinkingStreamLine(it.text) : thinkingPreviewLine(it.text, false)) : ''}
                            <div class="think-item" class:expanded={tOpen} class:live={tLive}>
                              <button
                                class="think-label flow-row"
                                class:open={tOpen}
                                class:live={tLive}
                                type="button"
                                on:click={() => toggleThink(ik, tOpen)}
                                title={tOpen ? '收起这段思考' : '点击展开完整思考过程'}
                              >
                                <span class="row-lead" aria-hidden="true">
                                  {#if tOpen}
                                    <svg class="lead-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>
                                  {:else}
                                    <svg class="lead-idle think-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5a3 3 0 0 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18Z"/><path d="M12 5a3 3 0 1 1 5.997.125 4 4 0 0 1 2.526 5.77 4 4 0 0 1-.556 6.588A4 4 0 1 1 12 18Z"/><path d="M12 5v13"/></svg>
                                    <svg class="lead-hover" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>
                                  {/if}
                                </span>
                                <span class="row-title think-title">{it.ms ? `思考 ${fmtDurCn(it.ms)}` : (tLive ? '思考中' : '思考')}</span>
                                {#if !tOpen && tPreview}
                                  <span
                                    class="row-summary think-summary"
                                    class:streaming={tLive}
                                    use:thinkStreamGlide={{ active: tLive, text: tPreview }}
                                  >
                                    <span class="think-summary-text">{tPreview}</span>
                                  </span>
                                {/if}
                              </button>
                              {#if tOpen}
                                <div
                                  class="think-text scroll-fade"
                                  class:streaming={tLive}
                                  use:followScroll={tLive}
                                  use:scrollFade
                                  bind:this={thinkBoxEls[ik]}
                                  on:followchange={(e) => (thinkFollowMap = { ...thinkFollowMap, [ik]: e.detail.following })}
                                >{it.text}</div>
                                {#if thinkFollowMap[ik] === false}
                                  <button class="think-jump" title="回到底部（继续跟随）" on:click={() => jumpScroll(thinkBoxEls[ik])}>
                                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v13"/><path d="m6 12 6 6 6-6"/></svg>
                                  </button>
                                {/if}
                              {/if}
                            </div>
                          {:else if it.type === 'tool'}
                            {@const tm = toolMeta(it.name, it.args, it.preview)}
                            <!-- 直接读 toolFold（Svelte 只对模板里直接引用的变量建依赖；
                                 包进函数读不到变更——2026-10-26 真机实测过同款坑） -->
                            {@const tOpen = toolFold[`${m.id}:${it.toolIndex}`] === true}
                            {@const previewPath = toolPreviewPath(it)}
                            {@const fileEntries = tOpen ? parseToolFileEntries(it.name, it.args, it.preview) : []}
                            {@const rawMode = toolRawMap[ik] === true}
                            <div class="tool-item">
                              <button
                                class="tool-row flow-row"
                                class:open={tOpen}
                                class:running={it.status === 'running'}
                                class:fail={it.status === 'fail'}
                                type="button"
                                on:click={() => toggleToolDetail(m.id, it.toolIndex, tOpen)}
                                title={tOpen ? '收起详情' : '点击展开详情'}
                              >
                                <span class="row-lead tool-ico" class:running={it.status === 'running'} aria-hidden="true">
                                  {#if tOpen}
                                    <svg class="lead-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>
                                  {:else}
                                    <span class="lead-idle">{@html tm.iconSvg}</span>
                                    <svg class="lead-hover" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>
                                  {/if}
                                </span>
                                <span class="row-title tool-name">{tm.label}</span>
                                {#if tm.subject}
                                  {#if tm.isFile && previewPath}
                                    <!-- Antigravity 风格文件胶囊：彩色类型图标 + 清晰文件名 + #L行号，一键进右侧预览 -->
                                    <span
                                      class="file-chip"
                                      role="button"
                                      tabindex="-1"
                                      title="在右侧预览：{previewPath}"
                                      on:click|stopPropagation={() => dispatch('openpreview', previewPath)}
                                    >
                                      <span class="file-chip-ico" aria-hidden="true">{@html tm.fileIconSvg}</span>
                                      <span class="file-chip-name">{tm.subject}</span>
                                      {#if tm.range}<span class="tool-range">{tm.range}</span>{/if}
                                    </span>
                                  {:else if previewPath}
                                    <span
                                      class="row-summary tool-subject linkable"
                                      role="button"
                                      tabindex="-1"
                                      title="在右侧预览：{previewPath}"
                                      on:click|stopPropagation={() => dispatch('openpreview', previewPath)}
                                    >{tm.subject}</span>
                                  {:else}
                                    <span class="row-summary tool-subject" title={tm.rawSubject || tm.subject}>{tm.subject}</span>
                                  {/if}
                                {/if}
                                {#if tm.range && !(tm.isFile && previewPath)}
                                  <span class="tool-range">{tm.range}</span>
                                {/if}
                                {#if tm.inlineFiles && tm.inlineFiles.length > 0}
                                  <span class="inline-files">
                                    {#each tm.inlineFiles as inf}
                                      <span
                                        class="file-chip inline-file-chip"
                                        role="button"
                                        tabindex="-1"
                                        title="在右侧预览：{inf.path}"
                                        on:click|stopPropagation={() => dispatch('openpreview', inf.path)}
                                      >
                                        <span class="file-chip-ico" aria-hidden="true">{@html inf.iconSvg}</span>
                                        <span class="file-chip-name">{inf.name}</span>
                                        {#if inf.line}<span class="tool-range">#L{inf.line}</span>{/if}
                                      </span>
                                    {/each}
                                    {#if tm.extraFilesCount > 0}
                                      <span class="tool-meta">+{tm.extraFilesCount}</span>
                                    {/if}
                                  </span>
                                {/if}
                                {#if tm.meta}
                                  <span class="tool-meta">{tm.meta}</span>
                                {/if}
                                {#if it.adds !== null && it.adds !== undefined}
                                  <!-- 本次改动增删行数（write_file/edit_file 结果前缀解析而来），有路径时可点击直达 git diff -->
                                  {#if previewPath}
                                    <span
                                      class="tool-diff linkable"
                                      role="button"
                                      tabindex="-1"
                                      title="查看本次改动：{previewPath}"
                                      on:click|stopPropagation={() => dispatch('opengitdiff', { path: previewPath, name: it.name, args: it.args, adds: it.adds, dels: it.dels, diffId: it.diffId || null })}
                                    >
                                      <span class="tool-diff-add">+{it.adds}</span>
                                      <span class="tool-diff-del">-{it.dels}</span>
                                    </span>
                                  {:else}
                                    <span class="tool-diff">
                                      <span class="tool-diff-add">+{it.adds}</span>
                                      <span class="tool-diff-del">-{it.dels}</span>
                                    </span>
                                  {/if}
                                {/if}
                                {#if it.status === 'fail'}
                                  <span class="tool-fail-x" aria-label="失败" title="执行失败">
                                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>
                                  </span>
                                {/if}
                              </button>
                              {#if tOpen}
                                {@const showArgs = hasNonEmptyArgs(it.args)}
                                {@const fmtOut = it.preview ? formatToolPreview(it.preview) : null}
                                <div class="tool-detail">
                                  {#if fileEntries.length > 0 && !rawMode}
                                    <div class="file-hit-head">
                                      <span class="file-hit-count">共 {fileEntries.length} 项 · 点击文件在右侧预览</span>
                                      <button
                                        class="file-hit-toggle"
                                        type="button"
                                        on:click={() => toggleToolRaw(ik, rawMode)}
                                      >原始输出</button>
                                    </div>
                                    <div class="file-hit-list scroll-fade" use:scrollFade>
                                      {#each fileEntries as fe}
                                        <button
                                          class="file-hit-row"
                                          type="button"
                                          title="在右侧预览：{fe.path}"
                                          on:click={() => dispatch('openpreview', fe.path)}
                                        >
                                          <span class="file-chip-ico" aria-hidden="true">{@html fe.iconSvg}</span>
                                          <span class="file-hit-name">{fe.name}</span>
                                          {#if fe.line}<span class="tool-range">#L{fe.line}</span>{/if}
                                          {#if fe.snippet}
                                            <span class="file-hit-snip">{fe.snippet}</span>
                                          {:else if fe.dir}
                                            <span class="file-hit-dir">{fe.dir}</span>
                                          {/if}
                                        </button>
                                      {/each}
                                    </div>
                                  {:else}
                                    {#if fileEntries.length > 0}
                                      <div class="file-hit-head">
                                        <span class="file-hit-count">原始输出</span>
                                        <button
                                          class="file-hit-toggle"
                                          type="button"
                                          on:click={() => toggleToolRaw(ik, rawMode)}
                                        >文件列表</button>
                                      </div>
                                    {/if}
                                    {#if showArgs}
                                      <div class="tool-sec">
                                        <div class="tool-sec-label">参数</div>
                                        <!-- 参数是流式补长的（模型边吐边涨，写入类工具最长），
                                             和思考框同一套跟随：默认贴底，上滑固定 -->
                                        <pre
                                          class="tool-pre scroll-fade"
                                          use:followScroll={m.streaming && it.status === 'running'}
                                          use:scrollFade
                                          bind:this={toolPreEls[ik]}
                                          on:followchange={(e) =>
                                            (toolFollowMap = { ...toolFollowMap, [ik]: e.detail.following })}
                                        >{@html highlightText(prettyArgs(it.args), 'json')}</pre>
                                        {#if m.streaming && it.status === 'running' && toolFollowMap[ik] === false}
                                          <button class="tool-jump" title="回到底部（继续跟随）" on:click={() => jumpScroll(toolPreEls[ik])}>
                                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v13"/><path d="m6 12 6 6 6-6"/></svg>
                                          </button>
                                        {/if}
                                      </div>
                                    {/if}
                                    {#if fmtOut}
                                      <div class="tool-sec">
                                        <div class="tool-sec-label">结果</div>
                                        <pre class="tool-pre scroll-fade" use:scrollFade>{@html highlightText(fmtOut.text, fmtOut.lang)}</pre>
                                      </div>
                                    {/if}
                                    {#if !fmtOut && it.status === 'running'}<div class="tool-wait">执行中…</div>{/if}
                                    {#if !showArgs && !fmtOut && it.status !== 'running'}<div class="tool-wait">无输出</div>{/if}
                                  {/if}
                                </div>
                              {/if}
                            </div>
                          {:else if it.type === 'compact'}
                            <div
                              class="compact-divider in-process"
                              class:running={it.state === 'running'}
                              class:failed={it.state === 'failed'}
                            >{it.text}</div>
                          {:else if it.type === 'content'}
                            <!-- 完成态折叠进来的中途正文：与下方最终正文 .content 同格式 -->
                            {#each splitContentSegments(it.text) as seg (seg.key)}
                              {#if seg.type === 'embed'}
                                <InteractiveEmbed
                                  kind={seg.kind}
                                  code={seg.code || ''}
                                  src={seg.src || ''}
                                  path={seg.path || ''}
                                  title={seg.title || ''}
                                  lang={seg.lang || 'widget'}
                                  closed={seg.closed}
                                  on:openpreview={(e) => dispatch('openpreview', e.detail)}
                                />
                              {:else}
                                <div class="content process-note" on:click={(e) => dispatch('contentclick', e)}>{@html md(seg.text)}</div>
                              {/if}
                            {/each}
                          {/if}
                        {/each}
                      </div>
                    {/if}
                  </div>
                {:else if b.text}
                  <!-- doc-cite：agent 回复里 /api/workspace/... 的文件引用，点击落到右侧预览标签 -->
                  {#each splitContentSegments(b.text) as seg (seg.key)}
                    {#if seg.type === 'embed'}
                      <InteractiveEmbed
                        kind={seg.kind}
                        code={seg.code || ''}
                        src={seg.src || ''}
                        path={seg.path || ''}
                        title={seg.title || ''}
                        lang={seg.lang || 'widget'}
                        closed={seg.closed}
                        on:openpreview={(e) => dispatch('openpreview', e.detail)}
                      />
                    {:else}
                      <div class="content" on:click={(e) => dispatch('contentclick', e)}>{@html md(seg.text)}</div>
                    {/if}
                  {/each}
                {/if}
              {/each}
              {#if !m.streaming && shots.length}
                <!-- browser 截图只在收尾摊开（最后一张=收尾验证图）；中途截图静默给
                     模型自查，想看走工具行点主语开侧栏预览（2026-11-07 口径：
                     「静默让模型自己看，最后收尾才展示，别两张一样的图刷屏」）。
                     点在图上开大图，复用 md-img 的点击预览 -->
                <div class="msg-shots">
                  {#each [shots[shots.length - 1]] as src}
                    <div class="tool-shot" on:click={(e) => dispatch('contentclick', e)}>
                      <img class="md-img" {src} alt="页面截图" loading="eager" data-md-img="1" />
                    </div>
                  {/each}
                </div>
              {/if}
              {#if m.streaming && !messageParts(m).length}
                <div class="typing"><span class="typing-dot"></span><span class="typing-dot"></span><span class="typing-dot"></span></div>
              {/if}
            </div>
            {#if !m.streaming}
              {@const tc = turnChangedFiles(m)}
              {#if tc.files.length > 0}
                {@const tcOpen = !!turnChangesOpen[m.id]}
                <div class="turn-changes" on:click|stopPropagation>
                  <div class="tc-head">
                    <button class="tc-toggle" type="button" on:click={() => toggleTurnChanges(m.id)} aria-expanded={tcOpen}>
                      <span class="tc-count">{tc.files.length} 个文件已改动</span>
                      {#if tc.adds > 0}<span class="tc-add">+{tc.adds}</span>{/if}
                      {#if tc.dels > 0}<span class="tc-del">-{tc.dels}</span>{/if}
                      <svg class="tc-caret" class:open={tcOpen} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>
                    </button>
                  </div>
                  {#if tcOpen}
                    <div class="tc-list">
                      {#each tc.files as f (f.path)}
                        {@const sp = splitPathParts(f.path)}
                        {@const tcIcon = fileTypeIconSvg(f.path)}
                        <button class="tc-row" type="button" on:click={() => dispatch('opengitdiff', { path: f.path, name: f.name, args: f.args, adds: f.adds, dels: f.dels, diffId: f.diffId || null, diffIds: f.diffIds || (f.diffId ? [f.diffId] : []), ops: f.ops || null, fromTurnSummary: true })} title={f.path}>
                          {#if tcIcon}
                            <span class="tc-file-ico tc-file-ft" aria-hidden="true">{@html tcIcon}</span>
                          {:else}
                            <svg class="tc-file-ico" class:add={f.status === 'A'} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5L14.5 2z"/><polyline points="14 2 14 8 20 8"/></svg>
                          {/if}
                          <span class="tc-name">{sp.name}</span>
                          {#if sp.dir}<span class="tc-dir">{sp.dir}</span>{/if}
                          <span class="tc-stats">
                            {#if f.adds > 0}<span class="tc-add">+{f.adds}</span>{/if}
                            {#if f.dels > 0}<span class="tc-del">-{f.dels}</span>{/if}
                          </span>
                        </button>
                      {/each}
                    </div>
                  {/if}
                </div>
              {/if}
            {/if}
            {#if m.ts || (!m.streaming && (m.stats || answer))}
            <div class="msg-meta">
              {#if m.ts}<span class="msg-ts">{fmtTs(m.ts)}</span>{/if}
              {#if (!m.streaming && !msgSelectMode && answer) || (m.stats && !m.streaming)}
                <!-- 回答操作：复制 / 引用这条回答 / 详细信息（复制与引用只对收尾态出现，
                     流式期间文本还在变；多选态让位给勾选） -->
                <span class="msg-acts" on:click|stopPropagation>
                  {#if !m.streaming && !msgSelectMode && answer}
                    <MsgCopyButton text={answer} label="复制这条回答" />
                    <button class="msg-act" title="引用这条回答：附到输入区，随下一条消息一起带给模型" aria-label="引用" on:click|stopPropagation={() => dispatch('quote', m)}>
                      <svg viewBox="0 0 24 24" fill="currentColor"><path d="M6.5 5.5C4.6 5.5 3 7.1 3 9c0 1.9 1.6 3.5 3.5 3.5.3 0 .6 0 .9-.1-.6 1.9-2 3.3-3.9 3.9l.6 1.8c3.4-1.1 5.6-4 5.6-7.6V9c0-1.9-1.6-3.5-3.5-3.5Z"/><path d="M17.5 5.5C15.6 5.5 14 7.1 14 9s1.6 3.5 3.5 3.5c.3 0 .6 0 .9-.1-.6 1.9-2 3.3-3.9 3.9l.6 1.8c3.4-1.1 5.6-4 5.6-7.6V9c0-1.9-1.6-3.5-3.5-3.5Z"/></svg>
                    </button>
                  {/if}
                  {#if m.stats && !m.streaming}
                    <!-- 信息卡入口：首 token 延迟/输出耗时/渠道/模型/tokens/缓存命中。
                         放回答下方右下角 -->
                    <button class="msg-act" title="这条回复的详细信息" aria-label="回答详情" on:click|stopPropagation={() => dispatch('stats', m)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/></svg>
                    </button>
                  {/if}
                </span>
              {/if}
            </div>
            {/if}
            </div>
          </div>
        {:else if m.role === 'system' && m.kind === 'compact_marker'}
          <!-- 静默压缩标记行（2026-11-07）：「正在压缩→压缩后」同位更新，全程唯一可见痕迹；
               失败态带原因 +「重试」按钮（2026-11-10） -->
          <div class="compact-divider" data-mid={m.id} class:running={m.state === 'running'} class:failed={compactFailed(m)}>
            {m.content}{#if compactFailed(m)}<button class="compact-retry" on:click|stopPropagation={() => dispatch('retrycompact', m)}>重试</button>{/if}
          </div>
        {:else if m.role === 'error'}
          <!-- 报错行：与重启后落盘恢复的 [错误] 系统消息同款灰字（
               实时红气泡和重启后灰字两副面孔太突兀，统一成后者）。
               落盘侧已带 [错误] 前缀（server 落 [错误] {e}），实时侧这里补齐前缀 -->
          <div class="msg system" data-mid={m.id}><div class="sys-text">[错误] {m.content}</div></div>
        {:else if m.role === 'cp'}
          <!-- 检查点消息只给改动条提供基线（dockCp），不渲染 -->
        {:else}
          <div class="msg system" data-mid={m.id}><div class="sys-text">{m.content ?? ''}</div></div>
        {/if}
        {/each}
        </div>
      {/each}
      {#if tailCompactMarker}
        <!-- 压缩标记作为最后一条：移出分块单独渲染，零高度浮在底部留白区（见样式注释） -->
        <div class="compact-divider tail" data-mid={tailCompactMarker.id} class:running={tailCompactMarker.state === 'running'} class:failed={compactFailed(tailCompactMarker)}>
          {tailCompactMarker.content}{#if compactFailed(tailCompactMarker)}<button class="compact-retry" on:click|stopPropagation={() => dispatch('retrycompact', tailCompactMarker)}>重试</button>{/if}
        </div>
      {/if}
      {#if scrollSpacerPx > 0}
        <!-- 编辑/回滚后的临时底部留白：保住 scrollTop 不被浏览器钳位；内容长出来自动收掉 -->
        <div class="scroll-spacer" style:height={`${scrollSpacerPx}px`}></div>
      {/if}

<style>
  .turn-changes {
    margin: 8px 0 6px;
    border: 1px solid var(--g2);
    border-radius: 10px;
    background: transparent;
    overflow: hidden;
  }
  .tc-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 12px;
  }
  .tc-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--g6);
    font-size: 12.5px;
    cursor: pointer;
    text-align: left;
  }
  .tc-toggle:hover {
    color: var(--g7);
  }
  .tc-count {
    font-weight: 500;
  }
  .tc-add {
    color: var(--tint-green-fg, #4ade80);
    font-family: var(--mono);
    font-size: 11.5px;
  }
  .tc-del {
    color: var(--tint-red-fg, #f87171);
    font-family: var(--mono);
    font-size: 11.5px;
  }
  .tc-caret {
    width: 13px;
    height: 13px;
    color: var(--g5);
    transition: transform 0.15s ease;
    flex: none;
  }
  .tc-caret.open {
    transform: rotate(180deg);
  }
  .tc-file-ico {
    width: 14px;
    height: 14px;
    color: var(--g5);
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .tc-file-ico :global(svg),
  .att-ft-ico :global(svg),
  .ft-tag-ico :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .att-ft-ico,
  .ft-tag-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .tc-file-ico.add {
    color: var(--tint-green-fg, #4ade80);
  }
  .tc-list {
    position: relative;
    display: flex;
    flex-direction: column;
  }
  .tc-list::before,
  .tc-row + .tc-row::before {
    content: '';
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .tc-row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    padding: 8px 12px;
    border: none;
    background: transparent;
    color: var(--g7);
    font-size: 12px;
    cursor: pointer;
    text-align: left;
  }
  .tc-row:hover {
    color: var(--g9);
  }
  .tc-name {
    color: var(--g8);
    font-weight: 500;
    flex: none;
  }
  .tc-dir {
    color: var(--g5);
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
    min-width: 0;
  }
  .tc-stats {
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: none;
  }
</style>


