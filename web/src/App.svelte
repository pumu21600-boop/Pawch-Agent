<script>
  import { onMount, afterUpdate, onDestroy, tick } from 'svelte';
  import { apiGet, apiPost } from './lib/api';
  import { fileTypeIconSvg } from './lib/fileIcons.js';
  import { glideIndicator } from './lib/glide.js';
  import './lib/chatview/chat.css';
  import './lib/composer/composer.css';
  import Galaxy from './Galaxy.svelte';
  // Office 预览（2026-12-05 对齐 ZCode）：docx-preview / pptx-renderer / SheetJS canvas，
  // 全部在 PreviewPane 里按文件类型动态 import；首包不带这些大依赖。
  import ImagePreview from './lib/ImagePreview.svelte';
  import MicroTweakOverlay from './lib/micro/MicroTweakOverlay.svelte';
  import { createMicroEngine } from './lib/micro/microEngine.js';
  import { createThemeController } from './lib/appearance/themeController.ts';
  import { createSettingsController } from './lib/settings/settingsController.ts';
  import { createUiOps } from './lib/plugins/uiOps.ts';
  import { createSubagentComputerController } from './lib/plugins/subagentComputerController.ts';
  import { createCapabilitiesController, RP_TAB_ICONS } from './lib/plugins/capabilitiesController.ts';
  import { createGitReviewController } from './lib/panel/gitReviewController.ts';
  import { createRightPanelController } from './lib/panel/rightPanelController.ts';
  import { createSessionController } from './lib/session/sessionController.ts';
  import { createWorkspaceProjectsController } from './lib/session/workspaceProjectsController.ts';
  import { createLiveStashController } from './lib/chatview/liveStash.ts';
  import { createStreamController } from './lib/chatview/streamController.ts';
  import { createScrollAnchorController } from './lib/chatview/scrollAnchor.ts';
  import { createMessageActionsController } from './lib/chatview/messageActionsController.ts';
  import { createComposerHelpers } from './lib/composer/composerHelpers.ts';
  import { createHostBridge, extTip, sandboxProbeTip } from './lib/plugins/hostBridge.js';
  import { createWebBrowserController, resolveWebModeFrom, normalizeWebDeviceMode, clampWebViewport, computeWebViewportRect, webViewportKeyOf } from './lib/panel/webBrowserController.js';
  import { createWebShellController } from './lib/panel/webShellController.ts';
  import { touchMapKey, pruneSessionMsgs, prunePreviewCache } from './lib/session/memoryCache.js';
  import {
    LIVE_SID_KEY,
    COMPOSER_KEY,
    FILE_DRAFT_KEY,
    fileDraftKeyOf,
    readStorageMap,
    writeStorageMap,
    pruneFileDrafts,
    computeFileDraftPatch,
    readLiveStashRecord,
    writeLiveStashRecord,
    clearLiveStashRecord,
  } from './lib/session/draftStorage.js';
  import StatsModal from './lib/modals/StatsModal.svelte';
  import FoldersModal from './lib/modals/FoldersModal.svelte';
  import CtxPickerModal from './lib/modals/CtxPickerModal.svelte';
  import SubagentModal from './lib/modals/SubagentModal.svelte';
  import ComputerModal from './lib/modals/ComputerModal.svelte';
  // 输入框附件预览（2026-11-10）：图片/音视频浮层直看，文档给系统程序打开
  import AttachmentPane from './lib/panel/AttachmentPane.svelte';
  // 助手消息 markdown 渲染（「星号太多」：escape-first 安全渲染）
  import { md, highlightText } from './lib/md.js';
  // 当前任务基线的解析（2026-12-02）：只认本轮用户消息之后的 cp，防止拿上一轮
  // 检查点当基线；纯函数单测见 web/test/baseline.test.mjs。
  import { currentBaselineFrom } from './lib/baseline.js';
  import { buildCssRulesPayload, parseCssRulesText, summarizeCssRules } from './lib/cssRules.js';
  import { MAX_ATTACHMENT_BYTES, MAX_IMAGE_DIM, fitImageBounds, inferAttachmentMime } from './lib/attachments.js';
  import { threadLedger } from './lib/session/threadStateLedger.js';
  // 聊天展示层纯逻辑（2026-10-30 UI 轮）：分段/合并/工具人话化。
  // 不碰 DOM，Node 单测见 web/test/chat.test.mjs（npm test / CI 门禁）。
  import {
    fmtDurCn,
    appendThinking,
    settleThinking,
    appendContent,
    addToolPart,
    settleToolArgs,
    settleToolPart,
    trimParts,
    partsFromStoredMessage,
    messageParts,
    mergeAssistantRun,
    fileUserIndexOf,
    deleteTargetsFromView,
    outboxNotYetSent,
    attachToolPreview,
    attachApprovalToToolPart,
    settleApprovalOnParts,
    parseTodoArgs,
    latestTodoCall,
    filesTouchedInMessages,
    attachAskToToolPart,
    settleAskOnParts,
    buildMessageBlocks,
    completedHasProcess,
    processSummary,
    processIsLive,
    toolMeta,
    highlightComposer,
    insertRefAt,
    pruneRefTokens,
    tokensIn,
    usedConvs,
    bindConvTokens,
    parseArgs,
    prettyArgs,
    splitConvBlocks,
  splitRefLine,
    finalAnswerText,
    quoteSnippet,
  } from './lib/chat.js';
  import RenameModal from './lib/RenameModal.svelte';
  import ConfirmModal from './lib/ConfirmModal.svelte';
  import PluginMakerModal from './lib/PluginMakerModal.svelte';
  import ArtifactsPane from './lib/panel/ArtifactsPane.svelte';
  import TracePane from './lib/panel/TracePane.svelte';
  import BoardPane from './lib/panel/BoardPane.svelte';
  import UsagePane from './lib/panel/UsagePane.svelte';
  import AndroidPane from './lib/panel/AndroidPane.svelte';
  import GeneralTab from './lib/GeneralTab.svelte';
  import PreviewPane from './lib/panel/PreviewPane.svelte';
  import GitPane from './lib/panel/GitPane.svelte';
  import SubagentPane from './lib/panel/SubagentPane.svelte';
  import BgTaskPane from './lib/panel/BgTaskPane.svelte';
  import WebPane from './lib/panel/WebPane.svelte';
  import PluginHostPane from './lib/panel/PluginHostPane.svelte';
  import TodoDock from './lib/composer/TodoDock.svelte';
  import BgTasksModal from './lib/modals/BgTasksModal.svelte';
  import ApprovalDock from './lib/composer/ApprovalDock.svelte';
  import ComposerChips from './lib/composer/ComposerChips.svelte';
  import ComposerField from './lib/composer/ComposerField.svelte';
  import ComposerBar from './lib/composer/ComposerBar.svelte';
  import ChatMessages from './lib/chatview/ChatMessages.svelte';
  import Sidebar from './lib/session/Sidebar.svelte';
  import { connectUiEvents } from './lib/events.js';
  import { setI18nLang } from './lib/i18n.js';
  import { previewKind, previewTruncated } from './lib/panel/preview.js';
  import ModelPicker from './lib/ModelPicker.svelte';
  import MemoryTab from './lib/MemoryTab.svelte';
  import SkillsTab from './lib/SkillsTab.svelte';
  import McpTab from './lib/McpTab.svelte';
  import AppearanceTab from './lib/AppearanceTab.svelte';
  import ModelTab from './lib/ModelTab.svelte';
  import RolesTab from './lib/RolesTab.svelte';
  import ToolsTab from './lib/ToolsTab.svelte';
  import ExtTab from './lib/ExtTab.svelte';
  import ScheduleTab from './lib/ScheduleTab.svelte';
  import DataTab from './lib/DataTab.svelte';
  import AboutTab from './lib/AboutTab.svelte';
  import TerminalPanel from './lib/TerminalPanel.svelte';
  import Select from './Select.svelte'; // git 面板范围选择器（自绘下拉：选中态可走统一口径，原生 select 弹层画不了）
  import { fmtBytes, relTime, fmtTok, norm, configLabel, cfgMediaBadge, normPath, relShort, contentText, webNormalizeUrl, riskLabelFor } from './lib/format.js';
  import { parseCssColor, parsedToHex, rgbToHex, rgbAlpha, hexWithAlpha, gradientFirstColor, rebuildGradient, resolveCssVars, findBgSource, structuralSelector, pathOf, findByPath, makeUid, ELEMENT_ALIASES, escalateCss, microCss, parseInsetRing, backdropClose } from './lib/dom.js';

  // —— 配置（改动即自动保存即时生效）——
  let providers = [];
  let configs = [];
  let activeConfigId = '';
  let providerId = 'deepseek';
  // 「API 格式」三选与「自动补后缀」勾选（模型配置页，随激活配置回显）
  let protocol = 'openai';
  let autoSuffix = true;
  let baseUrl = '';
  let model = '';
  let apiKey = '';
  let configName = '';
  let savedModels = [];
  let savedBaseUrl = ''; // 已保存的 base_url：只有「获取模型」打的就是这套端点时才据此收敛已选表
  let savedKeyUrl = '';   // 当前激活配置的已存 key 尾号
  let settingsMsg = '';
  let startupError = ''; // 启动流水线失败（服务未就绪/设置会话读不到）——必须可见
  let settingsOpen = false;
  // autoSaveTimer / pendingSave / inFlightSave 已收口至 lib/settings/settingsController.ts
  let approvalMode = (() => {
    // 三档（2026-10-03 并三档：sandbox 档取消，旧值迁移 read-only）；旧档名自动迁移
    const map = { suggest: 'read-only', sandbox: 'read-only', 'auto-edit': 'auto', 'full-auto': 'auto', local: 'full-access' };
    const saved = localStorage.getItem('approvalMode');
    return map[saved] || saved || 'auto';
  })(); // 审批三档：read-only / auto / full-access
  // M1：每会话各自的档位（切会话时圆点显示该会话真实在跑的档，而不是全局最后一次选的）
  let approvalBySession = {};
  $: approvalEffective = approvalBySession[currentSessionId || '@new'] || approvalMode;
  let chatPinned = true; // 是否钉在对话底部（决定是否自动滚屏）
  // 上下文占用（圆环+明细卡）。口径对齐 DSH token-meter：三个数语义分开——
  // projected=下一次请求的预估占用（圆环分子，实报锚点+带符号增量）、
  // pressure=最近一次渠道实报的 prompt（锚点，没拿到时为 null）、window=模型窗口（圆环分母）
  let ctxUsage = { projected: 0, pressure: null, window: 0, breakdown: null };
  // 当前生效的上下文窗口（渠道 context_length 覆盖全局预算后的值，由设置接口给出）：
  // 圆环分母的唯一事实源。不能跟着某一轮的 context_usage 走——跑着的时候改设置，
  // 那一轮手里还是旧窗口，每个 step 的 context_usage 会把圆环打回旧值（真机 2026-11-07）。
  let ctxWindow = 0;
  let globalCtxBudget = 0; // 全局上下文预算兜底（仅当设置页当前配置未覆盖 context_length 时学习）
  let compactPercent = 85; // 上下文压缩线（% 窗口，0–100；settings.compact_percent 缺省=85）
  let compactEnabled = true; // 自动压缩总开关（settings.compact_enabled，缺省开）
  let askWaitForever = true; // ask 提问是否一直等待（settings.ask_wait_forever，缺省 true）
  let askTimeoutSecs = 300; // ask 提问超时秒数（settings.ask_timeout_secs，仅否时生效）
  let browserReclaim = false; // 浏览器空闲回收总开关（settings.browser_idle_reclaim，缺省关）
  let browserReclaimMinutes = 10; // 空闲回收分钟数（settings.browser_idle_reclaim_minutes，缺省 10）
  let maxRetries = 5; // 瞬态报错/限流/5xx 自动重试次数（settings.max_retries，缺省 5，范围 0–20）
  let subagentMaxConcurrent = 10; // 子代理同时运行数量上限（settings.subagent_max_concurrent，缺省 10，范围 0–20，0=禁止）
  let subagentTimeoutSecs = 0; // 单个子代理最长运行秒数（settings.subagent_timeout_secs，缺省 0=无限制，范围 0–86400）
  let thinking = ''; // 思考开关：''=渠道默认 / on / off
  let thinkingStyle = 'auto'; // 生效的思考参数形态（thinkingFormat 词表）
  let capabilities = { tools: true, vision: false, video: false, audio: false }; //  模型能力标记（配置级：未覆盖模型的继承值）
  let modelParams = {}; // 每模型参数覆盖（键=模型 id）：同渠道不同模型各自调参
  // 输入框独立选择的配置、模型与思考档位（完全与设置页当前激活配置解耦，存 localStorage）
  const COMPOSER_MODEL_KEY = 'pawchComposerModel';
  let composerConfigId = '';
  let composerModel = '';
  let composerThinking = null; // null=尚未初始化（首次用配置默认值）；''/on/off/low/medium/high/max=显式选择
  let composerThinkingByConfig = {}; // configId → 上次调整的思考档位（切回该配置时恢复）
  let composerThinkingStyle = 'auto';
  try {
    const saved = JSON.parse(localStorage.getItem(COMPOSER_MODEL_KEY) || 'null');
    if (saved && typeof saved === 'object') {
      composerConfigId = typeof saved.configId === 'string' ? saved.configId : '';
      composerModel = typeof saved.model === 'string' ? saved.model : '';
      if (typeof saved.thinking === 'string') composerThinking = saved.thinking;
      if (saved.thinkingByConfig && typeof saved.thinkingByConfig === 'object') {
        composerThinkingByConfig = saved.thinkingByConfig;
      }
    }
  } catch {}
  function composerCtxWindowOf(cfg, m, fallback) {
    if (!cfg) return fallback;
    const mp = cfg.model_params && m && cfg.model_params[m];
    const mLen = Number(mp && mp.context_length) || 0;
    if (mLen > 0) return mLen;
    const cLen = Number(cfg.context_length) || 0;
    if (cLen > 0) return cLen;
    return fallback;
  }
  function applyComposerCtxWindow(win) {
    if (!win) return;
    ctxWindow = win;
    if (win !== ctxUsage.window) ctxUsage = { ...ctxUsage, window: win };
    const k = curKey();
    if (usageBySession[k]) {
      usageBySession = { ...usageBySession, [k]: { ...usageBySession[k], ctx: { ...usageBySession[k].ctx, window: win } } };
    }
  }
  function syncComposerFromConfig(cfg) {
    if (!cfg) return;
    composerThinkingStyle = cfg.effective_thinking_style || 'auto';
    if (composerThinking === null) {
      composerThinking = typeof cfg.thinking === 'string' ? cfg.thinking : '';
    }
    const win = composerCtxWindowOf(cfg, composerModel, globalCtxBudget || ctxWindow || 96000);
    applyComposerCtxWindow(win);
  }
  function persistComposerModel() {
    try {
      if (composerConfigId && typeof composerThinking === 'string') {
        composerThinkingByConfig = { ...composerThinkingByConfig, [composerConfigId]: composerThinking };
      }
      localStorage.setItem(
        COMPOSER_MODEL_KEY,
        JSON.stringify({
          configId: composerConfigId,
          model: composerModel,
          thinking: composerThinking,
          thinkingByConfig: composerThinkingByConfig,
        })
      );
    } catch {}
  }
  let roles = {}; //  角色路由映射
  // 内置功能开关（插件页「内置」组功能行；后端 settings.features，缺省全开）
  let features = { roles: true, css_tool: true, galaxy: true, computer: true };
  // —— 工作区 ——
  let workspace = '';
  let recentWorkspaces = [];
  // 多文件夹项目（2026-11-04，对齐 ZCode）：当前项目的额外根文件夹（绝对路径）。
  // 与主目录同权限参与文件面板/@ 引用/文件读写；git/产物/记忆仍只在主目录。
  let workspaceFolders = [];
  let foldersModal = false;
  let foldersMsg = '';
  let foldersBusy = false;
  let apiTotals = { prompt: 0, cached: 0 }; // 渠道真实用量累计（平均缓存命中率）
  // 027：用量按会话记账 —— key → { ctx, api }。后台会话的流写各自账本，
  // 切回会话时从账本恢复（跑完的会话不再发事件，不记账就会显示 0）。
  let usageBySession = {};
  let serverUsage = {}; // 服务端会话文件里的用量快照（重启/重开后恢复圆环；打开会话时刷新）

  // —— 获取模型弹窗 ——
  let modelModalOpen = false;
  let fetchedModels = [];

  // —— 模型快选（输入栏）——
  let modelMenuOpen = false;
  let menuExpandedCfg = ''; // 模型快选菜单里展开的配置组（默认展开当前配置）
  // —— 加号菜单（只剩 @ 与 / 两个入口）——
  // @ = 上下文（对话 + 文件，见 openCtxPicker）；/ = 能力（模板 + 技能 + MCP/插件工具，
  // 一个菜单分组列出，$ 技能菜单并进来不再单列）
  let plusMenuOpen = false;
  let abilityMenuOpen = false;
  let ctxPickerOpen = false;
  let ctxFiles = [];
  let ctxLoading = false;
  let ctxQuery = '';
  let ctxMsg = '';
  let composerInputEl;

  // —— 对话（027：按会话隔离）——
  // 每个会话各有自己的消息缓冲与运行流：A 会话在跑不影响切到 B 会话发消息，
  // A 的流式内容也只写回 A 的缓冲（切走再切回不丢、不串台）。
  let messages = []; // 当前显示会话的消息（sessionMsgs 的镜像）
  // 消息分块（2026-10-07 真机实测「拖侧栏巨卡」，CDP trace 定位）：content-visibility
  // 的每个盒子都会被浏览器内部 IntersectionObserver 跟踪，7778 条消息 = 7778 个盒，
  // 侧栏一变宽全部盒位移，每帧重算交叉就要 18ms+。按固定条数收拢成块后，IO 要跟踪的
  // 盒降到几十分之一，每帧开销回到 1ms 级；块内消息仍是独立 keyed 节点，流式增量
  // 只更新变动的那一条，初次加载同样受益（只有可见块参与布局绘制）。
  // 块的估位高度 = 块内条数 × 140px（沿用单条消息的估位口径，滚动条不跳）。
  const CV_CHUNK = 20;
  // 压缩标记行若是最后一条，从分块里拆出来单独渲染：cv-chunk 带 paint containment，
  // 零高度溢出的文案会被裁掉（2026-11-08 真机踩过）；且它作为 chat-body 直接子元素
  // 零高度渲染 = 不占滚动高度，标记出现/落定不再顶动对话区
  let tailCompactMarker = null;
  $: tailCompactMarker = (() => {
    const last = messages[messages.length - 1];
    return last && last.role === 'system' && last.kind === 'compact_marker' ? last : null;
  })();
  $: messageChunks = (() => {
    const list = tailCompactMarker ? messages.slice(0, -1) : messages;
    const out = [];
    for (let i = 0; i < list.length; i += CV_CHUNK) {
      const msgs = list.slice(i, i + CV_CHUNK);
      // key 兜底：块首消息万一没有 id，两个空 key 块也会撞 each_key_duplicate
      out.push({ key: msgs[0] && msgs[0].id != null ? msgs[0].id : 'chunk-' + i, n: msgs.length, msgs });
    }
    return out;
  })();
  let sessionMsgs = {}; // key（会话 id 或 '@new'）→ 消息数组
  let streams = {}; // key → { asstId, controller } 正在跑的那条流
  // 打开会话的请求序号（2026-12-01 审计 A16）：快速点 A、B 时，A 的慢响应晚到
  // 不能把当前会话覆盖回 A。每次 loadSession 取号，await 后过期就丢弃。
  // loadSessionSeq 已收口至 lib/session/sessionController.ts
  // 每会话最后收到的事件 seq：刷新后 /api/chat/attach 从这里接着补发+直播。
  // 一轮开始（后端 begin 重置 seq）时清掉旧值。
  let chatSeq = {};
  // 服务端在跑、但本页没有流的会话（别的窗口/页面重载后）：侧栏也给转圈，
  // 不然「原对话看着已结束，其实后台还在跑」，人就不知道该不该引导（2026-11-05 实测）。
  let serverRunning = {};
  // 侧栏会话行转圈的数据源：本页流 ∪ 服务端在跑列表（模板直接读这个 Set 才有依赖）
  $: runningIds = new Set([...Object.keys(streams), ...Object.keys(serverRunning)]);
  let outbox = {}; // key → [{ id, text, atts }] 排队待发（本轮结束后自动按序发出）
  // reconcileTimers 已收口至 lib/chatview/streamController.ts
  let streaming = false; // 当前显示会话是否在跑（syncCur 维护）
  let controller = null; // 当前显示会话的 AbortController（停止按钮用）
  let input = '';
  let seq = 0;
  let chatBody;
  let chatInputEl = null; // 输入框浮层（footer）：dock 长高时聊天区底部留白跟着走
  // localSteers 已收口至 lib/chatview/streamController.ts
  // 「已引导」静默标记（引导不打断、不发用户气泡——显示
  // 「已引导」轻提示，本轮结束清除；发完输入框立即可继续干别的）
  let guided = {}; // key → [{ text }]
  /// 划掉一条「已引导」提示（纯展示层；引导早已并入，不影响正在跑的那轮）
  function dismissGuided(key, idx) {
    const list = [...(guided[key] || [])];
    if (idx < 0 || idx >= list.length) return;
    list.splice(idx, 1);
    guided = { ...guided, [key]: list };
  }

  // —— 消息操作 ——
  // 回滚/删除共用服务端截断端点（/api/sessions/truncate，按文件里第 N 条 user 消息定位）；
  // 编辑=停流→回滚到该消息之前→以新文本重发；多选用于批量删除。
  let editTarget = null; // { id, backup:{input,atts,convs} } 正在输入框里编辑的消息（2026-11-30）
  let msgSelectMode = false;
  let msgSelected = []; // 选中的消息 id
  let statsModal = null; // 信息卡：正在展示的那条 assistant 消息
  let statsTab = 'source'; // 输出数据弹窗横滑页签：source | tokens | other

  const curKey = () => currentSessionId || '@new';
  // 刷新「当前会话」的三个镜像变量（切会话、流开始/结束时调用）
  function syncCur() {
    const k = curKey();
    const nextMsgs = sessionMsgs[k] || [];
    // 换了会话，或从「空占位」首次填充进历史消息：渲染完成后强制到最底
    if (k !== lastRenderedKey || (lastRenderedEmpty && nextMsgs.length > 0)) {
      pendingJumpBottom = true;
    }
    const wasStreaming = streaming;
    const nowStreaming = !!streams[k];
    streaming = nowStreaming;
    controller = streams[k] ? streams[k].controller : null;
    messages = sessionMsgs[k] || [];
    // 任务清单 dock：叉掉按**清单指纹**持久化（2026-11-22 用户定案）——同一条清单
    // 跨刷新/重启/切走再切回永不再出现；指纹变了=新任务，回到自动规则；
    // 发消息/起止流不重置（2026-11-13 两问口径不变）。
    if (k !== todoDockKey) {
      todoDockKey = k;
      const ref = latestTodoCall(messages)?.ref ?? null;
      const saved = todoManualLoad(k === '@new' ? null : k);
      if (saved && saved.ref === ref) {
        todoDockDismissed = !!saved.dismissed;
        todoDockPinned = saved.pinned === undefined ? null : saved.pinned;
      } else {
        todoDockPinned = null;
        todoDockDismissed = false;
      }
      todoSeenRef = ref;
      todoSeenTurn = todoTurnNo;
      todoAutoOpen = false;
    }
    // 草稿附件的「未能保留」通知：等这条会话的消息数组存在了再补（否则会建出
    // 一个只有通知的数组，loadSession 见到「已有缓存」就不重建历史了）。
    const pend = composerNotices[k];
    if (pend && (sessionMsgs[k] || k === '@new')) {
      delete composerNotices[k];
      pushMsg(k, { id: nextId(), role: 'system', content: pend });
    }
    // 切走会话：临时留白不跨会话
    if (scrollFreeze && scrollFreeze.key !== k) {
      scrollFreeze = null;
      scrollSpacerPx = 0;
    }
  }
  function setMsgs(key, arr, fromSnapshot = false) {
    const clean = dedupeMsgs(arr);
    const protectedKeys = [
      '@new',
      curKey(),
      ...Object.keys(streams || {}),
      ...Object.keys(outbox || {}).filter((k) => (outbox[k] || []).length > 0),
    ];
    sessionMsgs = pruneSessionMsgs(touchMapKey(sessionMsgs, key, clean), protectedKeys);
    if (!fromSnapshot) {
      threadLedger.markLiveWrite(key, clean);
    }
    if (key === curKey()) messages = clean;
  }
  // 同一 id 出现两行会让键控列表（消息分块 key=块首 id、块内 each key=m.id）在下一轮
  // flush 抛 each_key_duplicate——**整个界面停止更新而后台照跑**（2026-11-22 真机两次，
  // 用户观感：引导没提示、排队消息消失、刷新后工具调用折叠、点停止才「露出来」）。
  // 所有消息写入都汇到 setMsgs，这里就地兜底：首次出现的位置保留、内容取后到的
  // （后到=更新的状态），并上报 client-log 留排查线索，别让兜底把根因吞了。
  function dedupeMsgs(arr) {
    const seen = new Set();
    let dup = false;
    for (const m of arr) {
      if (!m || m.id == null) continue;
      if (seen.has(m.id)) {
        dup = true;
        break;
      }
      seen.add(m.id);
    }
    if (!dup) return arr;
    const out = [];
    const at = new Map();
    let dupId = '';
    for (const m of arr) {
      if (m && m.id != null && at.has(m.id)) {
        if (!dupId) dupId = String(m.id);
        out[at.get(m.id)] = m;
        continue;
      }
      if (m && m.id != null) at.set(m.id, out.length);
      out.push(m);
    }
    console.warn('[pawch] 消息数组出现重复 id，已去重兜底：', dupId);
    try {
      fetch('/api/client-log', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ kind: 'client', level: 'warn', message: 'msgs deduped id=' + dupId, stack: '', file: 'App.svelte setMsgs', line: 0, col: 0, url: location.href }),
      }).catch(() => {});
    } catch {}
    return out;
  }
  function updMsgs(key, fn) {
    setMsgs(key, fn(sessionMsgs[key] || []));
  }
  // 流式卡顿哨兵的上报（2026-11-23）：同一页最多 10 秒一条，防止饱和期刷屏
  let lastStreamSlowAt = 0;
  function warnSlowStream(ms, n) {
    const now = Date.now();
    if (now - lastStreamSlowAt < 10000) return;
    lastStreamSlowAt = now;
    try {
      fetch('/api/client-log', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          kind: 'client',
          level: 'warn',
          message: `流式事件批处理慢 ${Math.round(ms)}ms（${n} 条事件，含渲染）`,
          stack: '',
          file: 'App.svelte 流读取哨兵',
          line: 0,
          col: 0,
          url: location.href,
        }),
      }).catch(() => {});
    } catch {}
  }
  function pushMsg(key, msg) {
    updMsgs(key, (a) => [...a, msg]);
  }
  // 检查点 id 挂到本轮用户消息上（回滚锚点 + 当前任务基线）。已有 cp 的旧消息不覆盖：
  // 任务起点事件和收尾统计条都会走到这里，先到先得。
  function attachCpToLastUser(key, id) {
    if (!id) return;
    updMsgs(key, (a) => {
      for (let i = a.length - 1; i >= 0; i--) {
        if (a[i].role === 'user' && !a[i].queued && !a[i].cp) {
          const next = [...a];
          next[i] = { ...next[i], cp: id };
          return next;
        }
      }
      return a;
    });
  }
  function patchAsst(key, asstId, fn) {
    updMsgs(key, (a) => a.map((m) => (m.id === asstId ? fn({ ...m }) : m)));
  }
  // rekey 已剥离至 lib/session/sessionController.ts

  // —— 多模态媒体附件与大图预览 ——
  let pendingAttachments = []; // 待发送附件列表 [{ name, mime, data, size }]
  let previewImageModal = null; // 放大预览的图片 dataUrl
  // 输入栏附件预览（2026-12-06）：点 chip 在右侧栏打开；文档类走 /api/attachments/open
  let rpAttachment = null;
  let attPreviewErr = '';

  // 附件上传/粘贴/拖拽已剥离至 lib/composer/composerHelpers.ts
  let dropHover = false;

  // —— 恢复与续命 /  多会话 ——
  let sessions = []; // 会话列表（新→旧）
  let workspaceBorn = {}; // 工作区路径 → 目录创建时间（ms）：同名文件夹重建时区分旧会话
  let currentSessionId = null; // 当前会话（null=下次发送自动新建）
  let projectName = ''; // 工作区目录名

  // B1 Plan/Act 手动档已移除：项目类任务由模型按系统提示自动规划步骤清单（todo list），普通聊天不规划

  // 无边框壳窗口控制 API（壳注入；浏览器客户端没有 → 隐藏窗口按钮/热区）
  let winApi = null;
  let winMax = false; // 窗口是否最大化（按钮 ▢ ↔ 还原图标）
  function adoptWinApi() {
    if (!winApi && window.agentWinApi) winApi = window.agentWinApi;
    refreshWinMax();
  }
  function refreshWinMax() {
    if (winApi && winApi.isMaximized) {
      winApi.isMaximized().then((v) => { winMax = !!v; }).catch(() => {});
    }
  }
  onMount(() => {
    adoptWinApi();
    // 英文界面：等 DOM 挂载后补一次语言层启动（初始化可能早于 body 建好）
    setI18nLang(uiLanguage);
    // 第一件事：刷新回来就认领在跑的一轮（断线取消宽限 30 秒，越早越好——
    // 后面 loadProviders/loadSettings 重会话恢复要几秒）
    reviveAfterReload();
    // 输入区草稿：先按本标签页当前的 key 载入（随后恢复上次会话时由 setCurSession 换成那条的）
    restoreComposer(curKey());
    window.addEventListener('agentwinready', adoptWinApi);
    // 插件桥监听必须**同步**挂：右栏面板（trace/board/usage 等）iframe 一 load 完就发
    // pawch:hello/pawch:request（旧名 agent: 兼容一个版本），而下面那个 onMount 的启动流水线要 await
    // loadProviders→loadSettings→loadSessions（重会话恢复要几秒）。监听挂晚了，
    // 这期间到的消息全部丢失，面板卡「桥调用超时」且不重试（headless 全新 profile +
    // 7778 条消息会话必现；用户机器上偶发）。监听体不依赖这些数据，只管先接住。
    // 兜底轮询：注入事件若在监听注册前已发过（首屏加载竞态），靠它接住
    const t = setInterval(() => {
      adoptWinApi();
      if (winApi) clearInterval(t);
    }, 500);
    // 最大化态跟随：系统级 Win+↑ / 双击标题栏 / 壳外还原都会 resize，节流 300ms 查一次。
    // 顺带重算输入框高亮浮层宽度：窗口缩放不一定触发 ResizeObserver（真机踩过浮层
    // 停在旧宽度，选中时露出两层字），这里兜一道。
    let rzT = null;
    const onRz = () => { clearTimeout(rzT); rzT = setTimeout(() => { refreshWinMax(); syncComposerHl(); }, 300); };
    window.addEventListener('resize', onRz);
    // 点工具栏菜单外部 → 全部收起（问题1）。监听与清理都必须在**同步** onMount 里：
    // async onMount 的 await 续体跑在 mount 完成之后，那里调 onDestroy 会抛
    // 「Function called outside component initialization」（2026-10-08 修过一版但放错了
    // 位置——放在 async 续体里照抛，且抛出会打断后面的启动续体）。清理函数随同步
    // onMount 的返回值注册，HMR 下不累积。
    document.addEventListener('click', closeMenusOnOutside);
    // 所有刷新类按钮（设置页 + 右侧栏）：点一下图标转一圈，不铺底色、不做描边高亮
    const REFRESH_BTN_SEL =
      'button[title^="刷新"], button[aria-label^="刷新"], ' +
      'button[title^="重新加载"], button[aria-label^="重新加载"], ' +
      'button[title^="重新读取"], button[aria-label^="重新读取"], ' +
      'button[title^="重新检测"], button[aria-label^="重新检测"]';
    const onRefreshSpin = (e) => {
      const t = e.target;
      const btn = t instanceof Element ? t.closest(REFRESH_BTN_SEL) : null;
      if (!btn) return;
      const target = btn.querySelector('svg') || btn.querySelector('.refresh-glyph');
      if (!target) return;
      target.classList.remove('refresh-spin');
      void target.getBoundingClientRect(); // 重排，连点也能重新起转
      target.classList.add('refresh-spin');
      clearTimeout(target._refreshSpinTimer);
      target._refreshSpinTimer = setTimeout(() => target.classList.remove('refresh-spin'), 650);
    };
    document.addEventListener('click', onRefreshSpin, true);
    // Ctrl+T 思考三态轮换（ZCode 同款）；同样必须配对清理（HMR 不累积）
    document.addEventListener('keydown', thinkHotkey);
    // 刷新/关页前把正在跑的会话快照进 sessionStorage（重载后由 loadSession 兜回来）
    window.addEventListener('beforeunload', stashLiveState);
    // 设置字段的防抖尾巴别被一次刷新吃掉（beacon 兜底）
    window.addEventListener('pagehide', flushPendingSaveOnHide);
    // 输入框上方 dock（审批/提问/任务清单）长高时，聊天区底部留白跟着长：
    // footer 是绝对定位浮层，固定 170px 留白会让展开的清单盖住最后几条消息。
    let dockRo = null;
    if (typeof ResizeObserver !== 'undefined' && chatInputEl) {
      const fitChatBottom = () => {
        if (!chatBody) return;
        const footerH = chatInputEl.offsetHeight || 0;
        chatBody.style.paddingBottom = `${Math.max(170, footerH + 24)}px`;
        // 淡出 mask 按 footer 高度算；挂在 chat-main 上，.chat-body 和「回到底部」
        // 箭头都继承同一份（箭头要贴着输入框上沿）
        (chatBody.parentElement || chatBody).style.setProperty('--chat-footer-h', `${footerH}px`);
      };
      dockRo = new ResizeObserver(fitChatBottom);
      dockRo.observe(chatInputEl);
      fitChatBottom();
    }
    // 2026-10-08 修：三个根级监听器原无配对清理——生产态 App 只挂一次无感，
    // dev 的 HMR 每次热替换都销毁重建，message 监听累积会让插件桥的每次
    // pawch:request 被新旧实例各处理一次（reply 发两遍）。
    // 侧栏「运行中」转圈：本页的流即时，服务端在跑的（别的窗口/重载后）3 秒补一次
    refreshRunning();
    const runT = setInterval(() => {
      if (!document.hidden) refreshRunning();
    }, 3000);
    return () => {
      clearInterval(t);
      clearInterval(runT);
      clearTimeout(rzT);
      dockRo?.disconnect();
      syncGalaxyMicroStamps(false);
      window.removeEventListener('resize', onRz);
      window.removeEventListener('agentwinready', adoptWinApi);
      document.removeEventListener('click', closeMenusOnOutside);
      document.removeEventListener('click', onRefreshSpin, true);
      document.removeEventListener('keydown', thinkHotkey);
      window.removeEventListener('beforeunload', stashLiveState);
      window.removeEventListener('pagehide', flushPendingSaveOnHide);
    };
  });

  onMount(async () => {
    await initStartupData();
    void loadUiPrefs(); // 微调规则/自定义 CSS 以数据目录为准（localStorage 只作兜底）
    // 手风琴启动归一（同时只展开一个工作区）：老配置里可能存着
    // 多个展开态（改版前的行为），启动收敛成只展开当前项目
    expandedFlags = {
      ...expandedFlags,
      ...(workspace ? { [workspace]: true } : { __ungrouped__: true }),
    };
    localStorage.setItem('projExpanded', JSON.stringify(expandedFlags));
    refreshGit(); // 顶条显示当前分支/未提交数（非仓库时自动隐藏）
    loadVersion(); // 版本号（插件页信息行用；侧栏不再显示版本）
    loadExt(); // 021：组件总线扩展清单（有扩展时侧栏才出入口）
    // 单元素微调标记首屏补盖（会话恢复后元素才就位，故在加载完再盖一次）
    stampMicroUids();
    // 面板上次就是开着且停在「网页」时，补一次浏览器状态加载：openRightPanel 只在用户
    // 点工具栏开关时跑，刷新页面这条路不走它——不补的话 webActiveId 一直是空的，面板
    // 显示空态引导、壳里 webview 也不显示（用户刷新后看到的「网页没了」）
    if (rightPanelOpen && rpTab === 'web') loadWebState();
  });

  function closeMenusOnOutside(e) {
    const t = e.target;
    if (!(t instanceof Element)) return;
    // 目标已被点击过程拆掉 = 视为「点在外面」会误关刚开的菜单（与下方 onGlobalClick
    // 同一个坑，2026-11-14 实锤第二次）：真实鼠标点「选择能力」→ 处理器先收加号菜单
    // （Svelte 在监听器之间刷 DOM）→ 冒泡到这里时目标已断连、closest 够不着 .bar-menu
    // → closeBarMenus 把刚开的 ability 菜单又关掉——表现就是「点了没反应」。
    // 合成 .click() 不触发（整次 dispatch 在同一脚本内，flush 排在后面），所以此前探针漏网。
    if (!t.isConnected) return;
    // 能力弹窗是输入栏的内层浮层：点它内部（页签/搜索框/列表）不许被当成「点外面」。
    if (t.closest('.ability-modal')) return;
    if (t.closest('.bar-menu') || t.closest('.side-menu') || t.closest('.row-btn') || t.closest('.conv-more')) return;
    closeBarMenus();
    sideMenuOpen = false;
    sessMenuId = null;
    projMenuPath = null;
  }

  // 底栏浮层互斥：点过一个再点另一个时，前一个必须先收，否则两个 dropdown 会
  // 叠在一起（审批菜单 + 模型菜单实测重叠，右侧被盖掉一截）
  function closeBarMenus(keep = '') {
    if (keep !== 'plus') plusMenuOpen = false;
    if (keep !== 'ability') abilityMenuOpen = false;
    if (keep !== 'model') modelMenuOpen = false;
    if (keep !== 'think') thinkMenuOpen = false;
    if (keep !== 'approval') approvalMenuOpen = false;
  }
  // —— B 轮组件化：输入栏事件上行的根侧落点（原内联在 composer markup 里，逐字搬入） ——
  function togglePlusMenu() {
    const open = !plusMenuOpen;
    closeBarMenus(open ? 'plus' : '');
    plusMenuOpen = open;
    abilityMenuOpen = false;
  }
  function toggleApprovalMenu() {
    const open = !approvalMenuOpen;
    closeBarMenus(open ? 'approval' : '');
    approvalMenuOpen = open;
  }
  function toggleModelMenu() {
    const open = !modelMenuOpen;
    closeBarMenus(open ? 'model' : '');
    modelMenuOpen = open;
    if (open) menuExpandedCfg = composerConfigId || activeConfigId;
  }
  function toggleThinkMenu() {
    const open = !thinkMenuOpen;
    closeBarMenus(open ? 'think' : '');
    thinkMenuOpen = open;
  }
  // 自动压缩（2026-12-05 迁到 设置→通用）：开关 + 阈值
  function compactEnabledToggle() {
    compactEnabled = !compactEnabled;
    autoSave({ compact_enabled: compactEnabled }, 0);
  }
  function compactPercentSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 85 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 85;
    n = Math.min(100, Math.max(0, n));
    compactPercent = n;
    autoSave({ compact_percent: n }, 0);
  }
  // ask 提问等待策略（设置→通用）：一直等 / 到时自动继续
  function askWaitForeverSaved(v) {
    askWaitForever = v === true;
    autoSave({ ask_wait_forever: askWaitForever }, 0);
  }
  function askTimeoutSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 300 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 300;
    n = Math.min(86400, Math.max(10, n));
    askTimeoutSecs = n;
    autoSave({ ask_timeout_secs: n }, 0);
  }
  // 浏览器空闲回收（设置→通用）：缺省关；开着才在面板收起后按设定分钟回收
  function browserReclaimSaved(v) {
    browserReclaim = v === true;
    autoSave({ browser_idle_reclaim: browserReclaim }, 0);
  }
  function browserReclaimMinutesSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 10 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 10;
    n = Math.min(1440, Math.max(1, n));
    browserReclaimMinutes = n;
    autoSave({ browser_idle_reclaim_minutes: n }, 0);
  }
  function maxRetriesSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 5 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 5;
    n = Math.min(20, Math.max(0, n));
    maxRetries = n;
    autoSave({ max_retries: n }, 0);
  }
  function subagentMaxConcurrentSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 10 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 10;
    n = Math.min(20, Math.max(0, n));
    subagentMaxConcurrent = n;
    autoSave({ subagent_max_concurrent: n }, 0);
  }
  function subagentTimeoutSaved(v) {
    const raw = String(v ?? '').trim();
    let n = raw === '' ? 0 : Math.round(Number(raw));
    if (!Number.isFinite(n)) n = 0;
    n = Math.min(86400, Math.max(0, n));
    subagentTimeoutSecs = n;
    autoSave({ subagent_timeout_secs: n }, 0);
  }


  // applyWorkspace 已剥离至 lib/session/sessionController.ts

  let lastAutoScrollMsgs = null;
  let lastAutoScrollHeight = 0;
  let lastRenderedStreaming = false;
  afterUpdate(() => {
    const dragging = resizing || rpResizing || termResizing;
    // 打开会话（key 变化）或从空占位首次填满历史消息：强制到最底并恢复钉底，
    // 估位落定前持续校正。必须在锚定/钉底分支之前——换会话时旧视口状态（含 chatPinned）一律作废。
    // 注：loadSession 拉回历史后可能直接走 setMsgs() 而不经过 syncCur()，所以这里必须
    // 独立再判一次 `k !== lastRenderedKey || (lastRenderedEmpty && messages.length > 0)`，
    // 否则 pendingJumpBottom 会在空态帧被提前消费掉，导致长对话仅靠单帧 rAF 停在半截。
    const curK = curKey();
    const isStreaming = !!streams[curK];
    const streamJustEnded = curK === lastRenderedKey && lastRenderedStreaming && !isStreaming;
    const needOpenBottom =
      pendingJumpBottom ||
      curK !== lastRenderedKey ||
      (lastRenderedEmpty && messages.length > 0);
    if (needOpenBottom && chatBody) {
      pendingJumpBottom = false;
      chatPinned = true;
      lastAutoScrollMsgs = messages;
      chatBody.scrollTop = chatBody.scrollHeight;
      lastAutoScrollHeight = chatBody.scrollHeight;
      syncScrollTop();
      // 持续校正直到 content-visibility 估位 / 图片 / 内嵌 HTML 高度落定（用户主动滚动即中止）
      settleScrollAnchor({ bottom: true, ids: [] }, curK, 2500, false);
    }
    lastRenderedKey = curK;
    lastRenderedEmpty = messages.length === 0;
    lastRenderedStreaming = isStreaming;
    // 结构更新（压缩重建/回滚/编辑）的视口锚定：在 DOM 更新后、绘制前把
    // 更新前那条可见消息放回同一位置。这比「整表重建后按高度差猜、再钉底」稳：
    // 高度差会被 content-visibility 的估位和图片加载打乱，猜不准就会弹。
    if (pendingScrollAnchor) {
      applyScrollAnchor(pendingScrollAnchor);
      pendingScrollAnchor = null;
      lastAutoScrollMsgs = messages;
      if (chatBody) {
        lastAutoScrollHeight = chatBody.scrollHeight;
        syncScrollTop();
      }
    } else if (!dragging && chatPinned && chatBody) {
      const msgsChanged = messages !== lastAutoScrollMsgs;
      const streamingGrew = isStreaming && chatBody.scrollHeight > lastAutoScrollHeight + 1;
      if (msgsChanged || streamingGrew || streamJustEnded) {
        // 消息数组更新（新消息/流式正文/工具调用）、流式期间内容实际增高或刚收尾（收尾截图/改动卡刚挂载）且用户钉底时自动滚屏；
        // 非流式下展开工具块、输入框打字、右侧栏操作、定时轮询等无关重绘一律不强拽滚动条。
        lastAutoScrollMsgs = messages;
        chatBody.scrollTop = chatBody.scrollHeight;
        lastAutoScrollHeight = chatBody.scrollHeight;
        syncScrollTop();
        requestAnimationFrame(() => {
          if (!resizing && !rpResizing && !termResizing && chatPinned && chatBody) {
            chatBody.scrollTop = chatBody.scrollHeight;
            lastAutoScrollHeight = chatBody.scrollHeight;
            syncScrollTop();
          }
        });
        // 收尾阶段或新消息带未完成加载的媒体（如收尾才挂载的 .msg-shots 截图）时，
        // 持续对齐到底直到图片/内嵌 HTML 高度落定（用户主动滚动或点击控件立即中止）。
        if (!needOpenBottom && (streamJustEnded || (msgsChanged && hasPendingMedia(chatBody)))) {
          settleScrollAnchor({ bottom: true, ids: [] }, curK, 2500, false);
        }
      }
    }
    // 流式期间确保新生成的 .cv-chunk 也被 ResizeObserver 纳入跟随（异步排版/表格/图片撑高同样贴底）
    if (chatBody && isStreaming) syncStreamFollow(true);
    // 单元素微调标记：Svelte 重渲染会重建节点，这里按存下的路径补盖 data-mt
    if (!dragging) stampMicroUids();
    if (!dragging) syncScrollFreeze();
  });

  // —— 聊天视口滚动锚定与冻结控制器：已剥离至 lib/chatview/scrollAnchor.ts ——
  let jumpBottomVisible = false;
  let pendingScrollAnchor = null;
  let lastRenderedKey = null;
  let lastRenderedEmpty = true;
  let pendingJumpBottom = false;
  let scrollSpacerPx = 0;
  let scrollFreeze = null;
  let selfTruncatedAt = 0;
  let selfTruncatedKey = '';
  let selfCompactedAt = 0;
  let selfCompactedKey = '';

  const scrollAnchorCtrl = createScrollAnchorController({
    getState: () => ({
      chatBody,
      chatPinned,
      scrollFreeze,
      scrollSpacerPx,
    }),
    curKey: () => curKey(),
    isDragging: () => resizing || rpResizing || termResizing,
    setChatPinned: (v) => (chatPinned = v),
    setJumpBottomVisible: (v) => (jumpBottomVisible = v),
    setScrollFreeze: (v) => (scrollFreeze = v),
    setScrollSpacerPx: (v) => (scrollSpacerPx = v),
    setPendingScrollAnchor: (v) => (pendingScrollAnchor = v),
    setMsgs: (k, arr) => setMsgs(k, arr, true),
    tick,
  });
  const {
    abortSettle,
    hideJumpBottom,
    onUserSlide,
    onUserWheel,
    onUserMouseDown,
    onChatScroll,
    syncScrollTop,
    pinToBottom,
    onManualExpand,
    syncStreamFollow,
    stopStreamFollow,
    scrollToBottom,
    beginScrollFreeze,
    syncScrollFreeze,
    captureScrollAnchor,
    applyScrollAnchor,
    settleScrollAnchor,
    swapMsgsKeepScroll,
    hasPendingMedia,
  } = scrollAnchorCtrl;

  $: if (chatPinned) hideJumpBottom();
  $: syncStreamFollow(streaming && !!chatBody);

  // —— 上下文圆环——
  // 分子 = projected（下一次请求的预估占用），分母 = window（模型窗口）
  $: ctxPct = ctxUsage.window ? Math.min(100, Math.round((ctxUsage.projected / ctxUsage.window) * 100)) : 0;
  // 占用极少时百分比仍为 0，但弧保底 2%（实色弧可见，圆环"活"着）
  $: ctxArcPct = ctxUsage.projected > 0 && ctxPct === 0 ? 2 : ctxPct;
  $: ctxPctText = ctxUsage.projected > 0 && ctxPct === 0 ? '<1%' : ctxPct + '%';
  $: ctxCirc = 2 * Math.PI * 11.5;
  // 常态浅灰（同参考样式）；占用高时转警示色
  $: ctxColor = ctxPct >= 85 ? 'var(--tint-red-fg)' : ctxPct >= 60 ? 'var(--tint-yellow-fg)' : 'var(--g6)';
  // 构成行：估算构成**按圆环的百分比分摊**（DSH 同一根环的画法）——各行加起来正好是
  // 圆环那个数，不再各算各的分母；构成本身是近似值，只当构成看，不当总量
  $: ctxRows = (() => {
    const b = ctxUsage.breakdown || { messages: 0, tools: 0, system: 0, other: 0, tools_schema: 0 };
    const sum = Math.max(1, b.messages + b.tools + b.system + b.other + (b.tools_schema || 0));
    // 构成比（各行 / 上下文总量）：回答「上下文里装的是什么」。
    // 不要按圆环百分比分摊——窗口大时 ctxPct 舍入成 0，五行会一起变 0.0%（实测）
    const row = (label, v, color) => ({ label, v, color, pct: ((v / sum) * 100).toFixed(1) + '%' });
    return [
      row('消息', b.messages, 'var(--tint-blue-fg)'),
      row('工具结果', b.tools, 'var(--tint-cyan-fg)'),
      row('系统提示词', b.system, 'var(--tint-blue-fg)'),
      // 随请求发送的 tools JSON Schema（后端计入总量；旧后端无此字段按 0 兜底）
      row('工具定义', b.tools_schema || 0, 'var(--tint-green-fg)'),
      row('其他', b.other, 'var(--g5)'),
    ];
  })();
  // —— 输入框：思考模式选择器（常驻）——
  // 复用设置面板的 thinking 字段（唯一数据源）：off/on=明确设置；''=渠道默认
  let thinkMenuOpen = false;
  const THINK_LABELS = { '': '默认', on: '开', off: '关', low: '低', medium: '中', high: '高', max: '最大', minimal: '最低', xhigh: '最高' };
  // 思考三态机制（2026-11-01 改 ZCode「思考强度」样式）：关('off')/默认('')/开。
  // 开 = 'on'（渠道默认强度）或显式档位；切到「开」菜单不收起，下面才出现档位滑杆；
  // 档位到线上参数的映射在网关：anthropic=预算比例（低20%/中50%/高80%，GLM 端点归 effort 档）
  const THINKING_ON_VALUES = ['on', 'low', 'medium', 'high', 'max', 'xhigh', 'minimal'];
  $: composerThinkVal = composerThinking ?? '';
  $: thinkingOn = THINKING_ON_VALUES.includes(composerThinkVal);
  // 档位滑杆的档位表（按生效形态给；没有表 = 该渠道无档位，滑杆不出现）。
  // deepseek 官方规范档只有 低/高/最大（「中」是假档，发出去会被折算成 high）；
  // zai（GLM-5.3+）官方 reasoning_effort 三档 low/high/max，官方用词「最高」；
  // StepFun（生效形态=openai）官方 reasoning_effort 三档 low/medium/high
  const THINK_LEVELS = {
    deepseek: [
      { v: 'low', label: '低' },
      { v: 'high', label: '高' },
      { v: 'max', label: '最大' },
    ],
    zai: [
      { v: 'low', label: '低' },
      { v: 'high', label: '高' },
      { v: 'max', label: '最高' },
    ],
    anthropic: [
      { v: 'low', label: '低' },
      { v: 'medium', label: '中' },
      { v: 'high', label: '高' },
    ],
    openai: [
      { v: 'low', label: '低' },
      { v: 'medium', label: '中' },
      { v: 'high', label: '高' },
    ],
  };
  $: thinkLevels = THINK_LEVELS[composerThinkingStyle] || null;
  // 滑杆当前位置：显式档位按值定位；'on'（渠道默认强度）停在中间档
  $: thinkLevelIdx = (() => {
    if (!thinkLevels || !thinkLevels.length) return 0;
    const i = thinkLevels.findIndex((l) => l.v === composerThinkVal);
    return i >= 0 ? i : Math.floor((thinkLevels.length - 1) / 2);
  })();
  // ZCode 同款几何（ComposerModelMenu 原样移植）：行程=100%-28px（圆钮宽），
  // 填充延伸到圆钮圆心（14px 起步），档点 inset 14px 与圆钮圆心对齐
  $: thinkProgress = thinkLevels && thinkLevels.length > 1 ? (thinkLevelIdx / (thinkLevels.length - 1)) * 100 : 0;
  // 最高档：橙渐变层亮起（非最高档纯品牌橙填充，ZCode 结构）
  $: thinkMax = !!(thinkLevels && thinkLevels.length > 1 && thinkLevelIdx === thinkLevels.length - 1);
  // 原生 range 拖动/点选：离散步进，input 事件即落值（菜单保持展开，ZCode 面板同款）
  function thinkRangeInput(idx) {
    const l = thinkLevels && thinkLevels[idx];
    if (l) pickThinking(l.v, true);
  }
  // 「开」分段：已开就别动档位（把显式档位冲回渠道默认是倒退），只保持菜单展开
  function pickThinkOn() {
    if (!thinkingOn) pickThinking('on', true);
  }
  // 药丸显示：显式档位用该渠道自己的档位名（GLM 官方用词「最高」、DeepSeek「最大」）；
  // 若底层存的是 'on' 且该渠道有档位表，与面板滑杆默认停靠档位一致，显示具体档位名而非「开」
  $: pillThinkLabel =
    (thinkLevels && thinkLevels.find((l) => l.v === composerThinkVal))?.label ||
    (composerThinkVal === 'on' && thinkLevels && thinkLevels.length ? thinkLevels[thinkLevelIdx].label : null) ||
    THINK_LABELS[composerThinkVal] ||
    '默认';
  // Ctrl+T：思考三态轮换 关→默认→开→关（ZCode 同款快捷键，滑杆面板角上有提示）
  function thinkHotkey(e) {
    if (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
    if ((e.key || '').toLowerCase() !== 't') return;
    e.preventDefault();
    if (composerThinkVal === 'off') pickThinking('');
    else if (composerThinkVal === '') pickThinking('on', true);
    else pickThinking('off');
  }
  // 提示按输入框独立配置的「生效形态」给（覆盖 > 端点探测），auto/无参数渠道给可操作指引
  $: thinkHint =
    composerThinkingStyle === 'zai'
      ? 'GLM/豆包 thinking 对象参数'
      : composerThinkingStyle === 'deepseek'
        ? 'DeepSeek thinking 对象参数'
        : composerThinkingStyle === 'qwen'
          ? 'Qwen 系 enable_thinking 布尔'
          : composerThinkingStyle === 'anthropic'
            ? 'Anthropic Messages thinking：低/中/高=预算 20%/50%/80%'
            : composerThinkingStyle === 'qwen-chat-template'
            ? '本地推理服务 chat_template_kwargs（Qwen3 系模板）'
            : composerThinkingStyle === 'openai'
              ? 'OpenAI 风格 reasoning_effort 档位'
              : composerThinkingStyle === 'none'
                ? '形态=不发参数，思考由渠道决定'
                : '该渠道无标准开关参数——关不掉到设置改「思考参数形态」';
  function pickThinking(v, keepOpen = false) {
    composerThinking = v;
    // 「开启」不收起菜单——档位要等开启后才出现（三态机制）
    if (!keepOpen) thinkMenuOpen = false;
    // 只写输入框独立状态并持久化，绝不改动设置页激活配置
    persistComposerModel();
  }

  // —— 输入栏下拉菜单 ——
  // 点外面就收（加号菜单此前只能再点一次加号才收）。
  // 菜单本体和触发钮都在 .bar-menu 里，点它们不收；右栏加号菜单维持原样（点哪都收）。
  function onGlobalClick(e) {
    rpAddOpen = false;
    const t = e.target;
    if (!(t instanceof Element)) return;
    // 目标已不在文档里 = 点击过程中菜单 DOM 被框架拆掉（点「选择能力」会先收加号
    // 菜单再开能力菜单）：事件仍在冒泡，但 closest 已够不着 .bar-menu——
    // 当成「点在外面」会把刚开的菜单立刻关掉，看起来就是「点了没反应」（2026-11-07 实锤）。
    if (!t.isConnected) return;
    if (t.closest('.ability-modal')) return;
    if (t.closest('.bar-menu')) return;
    plusMenuOpen = false;
    abilityMenuOpen = false;
    approvalMenuOpen = false;
  }

  // —— 审批档位菜单（输入栏内）——
  let approvalMenuOpen = false;
  // 四档语义：
  // 只读 = 只读操作自动放行，写/执行逐次询问（shell 恒沙箱）
  // 自动 = 工作区与整台电脑都可动（越界写按高危先问），shell 恒沙箱
  // 完全访问 = 整台电脑可动且免审批，shell 本机直跑（需 config 总开关）
  // 审批档切换的请求序号：并发乱序时以「最后一次点击」为准，过期响应丢弃（F14）
  let approvalPickSeq = 0;
  async function pickApproval(m) {
    const key = currentSessionId || '@new';
    // 完全访问 = 脱沙箱本机直跑，首次切档前确认一次（记在本机 localStorage，之后不再打扰）
    if (m === 'full-access' && localStorage.getItem('fullAccessAcked') !== '1') {
      const ok = await confirmAsk(
        '完全访问会让命令以你的完整用户权限直接运行（不再受沙箱限制，能读写整台电脑、联网）。\n\n确定切换到完全访问？'
      );
      if (!ok) return;
      localStorage.setItem('fullAccessAcked', '1');
    }
    approvalMode = m;
    approvalBySession = { ...approvalBySession, [key]: m };
    approvalMenuOpen = false;
    localStorage.setItem('approvalMode', m);
    // M1：带当前会话 id——多会话并发时只切本会话的档（不带 session 才改全局默认）
    const seq = ++approvalPickSeq;
    apiPost('/api/approval-mode', { mode: m, session: currentSessionId || '' })
      .then((r) => {
        if (seq !== approvalPickSeq) return; // 过期响应：之后又有新点击，不许覆盖本地档位
        // 服务端可能把「完全访问」降级为「自动」（config 未开脱沙箱）：以服务端裁决为准
        if (r && r.mode && r.mode !== m) {
          approvalMode = r.mode;
          approvalBySession = { ...approvalBySession, [key]: r.mode };
          localStorage.setItem('approvalMode', r.mode);
        }
      })
      .catch((e) => console.warn('审批档位切换失败', e)); // 原来空吞错，失败至少留痕（F13）
  }

  // handleKey / composerTokenAt / autoRows / resetComposerHeight 已剥离至 lib/composer/composerHelpers.ts

  // scrollToBottom 已剥离至 lib/chatview/scrollAnchor.ts

  async function loadProviders() {
    const r = await apiGet('/api/providers');
    providers = r.providers || [];
  }

  async function loadSettings() {
    const s = await apiGet('/api/settings');
    applyState(s);
  }

  // —— 启动流水线韧性（2026-10-27 重启丢轨迹根因）——
  // 桌面壳重启时 webview 可能先于后端就绪：首屏 fetch 直接 Connection refused。
  // 原实现 `await loadProviders(); await loadSettings(); await loadSessions(true);`
  // 第一发失败就整条链中断——侧栏空、未选模型、打开一条空新对话，看起来就像
  // 历史/思考/工具调用全没了（服务其实几秒后就绪，手动刷新即可恢复）。
  // 现在先等 /api/version 可用（最多 30s），每一步再带退避重试；仍失败就显式
  // 把错误挂到聊天气泡里，并给「重试」按钮，绝不静默留白。
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  async function waitForService(timeoutMs = 30000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      try {
        const r = await fetch('/api/version', { cache: 'no-store' });
        if (r.ok) {
          sessionStorage.removeItem('pawch_auth_reloaded');
          return true;
        }
        // 401 = 页面本身是缓存/旧文档，没有同源 cookie。普通重试永远是 401，
        // 必须强制回源一次拿 Set-Cookie（2026-11-06 桌面端实锤：显示暂无会话/未选模型）。
        if (r.status === 401 && !sessionStorage.getItem('pawch_auth_reloaded')) {
          sessionStorage.setItem('pawch_auth_reloaded', '1');
          location.replace('/?t=' + Date.now());
          return false;
        }
      } catch (e) {
        /* 服务还没起：继续等 */
      }
      await sleep(400);
    }
    return false;
  }
  async function retryCall(fn, tries = 5, delay = 400) {
    let last;
    for (let i = 0; i < tries; i++) {
      try {
        return await fn();
      } catch (e) {
        last = e;
        if (i + 1 < tries) await sleep(delay * (i + 1));
      }
    }
    throw last;
  }
  async function initStartupData() {
    startupError = '';
    if (!(await waitForService(30000))) {
      startupError = '[启动失败] 后端服务未就绪（30 秒内 /api/version 无响应）。请点「重试」，或检查服务进程/5173 端口。';
      return false;
    }
    try {
      await retryCall(loadProviders);
    } catch (e) {
      startupError = `[启动警告] 读取供应商失败：${e.message || e}`;
    }
    try {
      await retryCall(loadSettings);
    } catch (e) {
      startupError = `[启动失败] 读取设置失败：${e.message || e}`;
      return false;
    }
    await loadSessions(true, true); // 内部失败会写 startupError（autoPick 分支）；刷新后原地恢复
    return !startupError;
  }

  // 正在编辑的字段不的服务端同步覆盖（2026-10-08 修）：settings_changed（外部改
  // settings.json/agent 自改）、SSE 重连、自身保存响应回来，三条路都会调 applyState，
  // 原来无条件整体重置——用户正在敲的 Base URL/配置名/参数被静默拽回旧值，未保存的
  // 字符全丢。范式同 loadWebState 守 addressBar：焦点在哪个输入框，那个字段就跳过。
  // （只守直接输入的文本框；Select 只有显式点选才变，变了就立即自动保存，无中间态。）
  function editingField(name) {
    try {
      return document.activeElement && document.activeElement.dataset
        ? document.activeElement.dataset.field === name
        : false;
    } catch (e) {
      return false;
    }
  }

  function applyState(s) {
    const prevWorkspace = workspace;
    savedBaseUrl = s.base_url || '';
    if (!editingField('baseUrl')) baseUrl = s.base_url || '';
    model = s.model || '';
    if (!editingField('configName')) configName = s.name || '';
    if (!editingField('compactPercent')) compactPercent = s.compact_percent ?? 85;
    compactEnabled = s.compact_enabled !== false;
    askWaitForever = s.ask_wait_forever !== false;
    const at = Number(s.ask_timeout_secs);
    askTimeoutSecs = Number.isFinite(at) && at > 0 ? Math.min(86400, Math.round(at)) : 300;
    browserReclaim = s.browser_idle_reclaim === true;
    const brm = Number(s.browser_idle_reclaim_minutes);
    browserReclaimMinutes = Number.isFinite(brm) && brm > 0 ? Math.min(1440, Math.max(1, Math.round(brm))) : 10;
    const mr = s.max_retries;
    maxRetries = mr !== undefined && mr !== null && Number.isFinite(Number(mr)) ? Math.min(20, Math.max(0, Math.round(Number(mr)))) : 5;
    const smc = s.subagent_max_concurrent;
    subagentMaxConcurrent = smc !== undefined && smc !== null && Number.isFinite(Number(smc)) ? Math.min(20, Math.max(0, Math.round(Number(smc)))) : 10;
    const sto = s.subagent_timeout_secs;
    subagentTimeoutSecs = sto !== undefined && sto !== null && Number.isFinite(Number(sto)) ? Math.min(86400, Math.max(0, Math.round(Number(sto)))) : 0;
    // 圆环分母改为跟随输入框独立配置/模型（见下方 configs 校验后的 applyComposerCtxWindow）
    providerId = s.provider_id || 'deepseek';
    protocol = s.protocol || 'openai';
    autoSuffix = s.auto_suffix !== false;
    savedModels = s.models || [];
    thinking = s.thinking || '';
    thinkingStyle = s.thinking_style || 'auto';
    capabilities = s.capabilities || { tools: true, vision: false, video: false, audio: false };
    modelParams = s.model_params || {};
    roles = s.roles || {};
    features = s.features || { roles: true, css_tool: true, galaxy: true, computer: true };
    workspaceAliases = s.workspace_aliases || {};
    workspace = s.workspace || '';
    workspaceFolders = (s.workspace_folders && s.workspace_folders[workspace]) || [];
    recentWorkspaces = s.recent_workspaces || [];
    // 圆环常驻：会话未开始时也用配置预算初始化（context_window 或全局默认 96000）
    if (!ctxUsage.window) {
      ctxUsage = { ...ctxUsage, window: ctxWindow || s.context_length || 96000 };
    }
    configs = s.configs || [];
    activeConfigId = s.active_config_id || '';
    if (Number(s.global_context_budget) > 0) {
      globalCtxBudget = Number(s.global_context_budget);
    }
    // 输入框模型/配置/思考/圆环全部与设置页激活配置解耦：
    // 仅在首次未选、原配置已删除，或原模型已从该配置移除时回退
    {
      const c = configs.find((x) => x.id === composerConfigId);
      if (!c) {
        composerConfigId = activeConfigId;
        composerModel = model;
        composerThinking = thinking;
        persistComposerModel();
      } else {
        const list = Array.isArray(c.models) ? c.models : [];
        if (list.length && !list.includes(composerModel)) {
          composerModel = list[0];
          persistComposerModel();
        } else if (!composerModel && c.model) {
          composerModel = c.model;
          persistComposerModel();
        }
      }
      const compCfg = configs.find((x) => x.id === composerConfigId);
      syncComposerFromConfig(compCfg);
    }
    // key 按配置独占：hint 直接用当前激活配置的，与其他配置无关
    savedKeyUrl = s.key_hint || '';
  }

  // 当前激活配置是否已有 key（随配置切换刷新，不随地址输入实时变化）
  $: typingHint = savedKeyUrl;

  // —— 设置保存 / 配置管理 / 模型拉取与勾选：已剥离至 web/src/lib/settings/settingsController.ts ——
  const settingsCtrl = createSettingsController({
    getState: () => ({
      apiKey,
      baseUrl,
      savedBaseUrl,
      providerId,
      providers,
      configs,
      activeConfigId,
      model,
      savedModels,
      fetchedModels,
      composerConfigId,
    }),
    setApiKey: (v) => (apiKey = v),
    setBaseUrl: (v) => (baseUrl = v),
    setSavedKeyUrl: (v) => (savedKeyUrl = v),
    setSettingsMsg: (v) => (settingsMsg = v),
    setModel: (v) => (model = v),
    setSavedModels: (v) => (savedModels = v),
    setFetchedModels: (v) => (fetchedModels = v),
    setModelModalOpen: (v) => (modelModalOpen = v),
    setModelMenuOpen: (v) => (modelMenuOpen = v),
    setComposerConfigId: (v) => (composerConfigId = v),
    setComposerModel: (v) => (composerModel = v),
    getComposerThinkingForConfig: (cfgId) =>
      Object.prototype.hasOwnProperty.call(composerThinkingByConfig, cfgId)
        ? composerThinkingByConfig[cfgId]
        : null,
    setComposerThinking: (v) => (composerThinking = v),
    applyState,
    configLabel,
    confirmAsk: (msg) => confirmAsk(msg),
    persistComposerModel,
    syncComposerFromConfig,
  });
  const {
    flashSaved,
    autoSave,
    flushPendingSave,
    sendSettings,
    flushPendingSaveOnHide,
    clearKey,
    manageConfig,
    newConfig,
    deleteConfig,
    onProviderChange,
    fetchModels,
    isChecked,
    queueModelSave,
    toggleModel,
    selectAllModels,
    selectNoModels,
    pickModel,
    pickCrossModel,
  } = settingsCtrl;

  // —— 输入框引用高亮（引用能力/技能后那段文字要用强调色）——
  // textarea 不支持局部着色，用同字号同排版的浮层叠在上面对齐渲染：引用 token 上色，
  // 其余字符用透明色占位只为保住换行位置。**字体/行高/内边距/断词规则必须和
  // .composer-input 一字不差**，否则浮层字和输入框光标会错位。
  let composerHlEl = null;
  let composerHl = '';
  let refTokens = [];
  let composerComposing = false;
  $: composerHl = highlightComposer(input, refTokens);
  $: if (composerInputEl) observeComposerHl(composerInputEl);

  let ctxTab = 'files'; // 'conv' | 'files'
  let ctxSessions = [];
  let ctxSessionsLoading = false;
  let pendingConvs = []; // 待发送的引用对话 [{ id, title, text }]
  let pendingFiles = []; // 待发送的文件引用 [{ path }]（输入区 chip，发送时拼成 @path）
  let pendingAbilities = []; // 待发送的能力引用 [{ ref, name, kind:'skill'|'mcp' }]
  /// 添加能力弹窗点行：不插 /ref，改成输入区 chip。
  /// 图标与弹窗行一致：skill=闪电、MCP=插头、插件=该插件自己的图标（安卓=安卓头）。
  function addAbilityRef(raw) {
    const info = raw && typeof raw === 'object' ? raw : { ref: raw };
    const ref = String(info.ref || '').trim();
    if (!ref) return;
    const kind = info.kind || (ref.startsWith('/mcp__') || ref.startsWith('/wasm__') ? 'mcp' : 'skill');
    let name = ref.replace(/^\//, '');
    if (ref.startsWith('/mcp__')) name = ref.slice(6);
    else if (ref.startsWith('/wasm__')) name = ref.slice(7).replace(/__/g, ' / ');
    if (!pendingAbilities.some((a) => a.ref === ref)) {
      pendingAbilities = [...pendingAbilities, { ref, name, kind, icon: String(info.icon || '') }];
    }
    tick().then(() => composerInputEl && composerInputEl.focus());
    persistComposer(curKey());
  }
  function removePendingConv(id) {
    pendingConvs = pendingConvs.filter((c) => c.id !== id);
    persistComposer(curKey()); // 移除立即落草稿：不然刷新/切会话又把引用带回来
  }
  /// 引用一条回答：挂进输入区（与引用对话同一套 chip），发送时整块拼进消息正文。
  /// 同一条回答重复点=替换不叠加；kind='quote' 决定拼块用「引用回答」而不是「引用对话」。
  function quoteAnswer(m) {
    const text = finalAnswerText(m);
    if (!text.trim()) return;
    const id = `quote:${m.id}`;
    pendingConvs = [
      ...pendingConvs.filter((c) => !(c.kind === 'quote' && c.id === id)),
      { id, kind: 'quote', title: quoteSnippet(text), text },
    ];
    persistComposer(curKey());
    plusMenuOpen = false;
    abilityMenuOpen = false;
    tick().then(() => composerInputEl && composerInputEl.focus());
  }
  /// 引用块：拼在发送正文之后（放进 message 与本地 history，模型与界面同一份）
  function convBlocks(convs) {
    if (!convs || !convs.length) return '';
    return (
      '\n\n' +
      convs
        .map((c) =>
          c.kind === 'quote'
            ? `【引用回答】\n${c.text}\n【引用回答结束】`
            : `【引用对话：${c.title}】\n${c.text}${c.omitted ? '\n（该对话较长，此处只保留了最近部分）' : ''}\n【引用对话结束】`
        )
        .join('\n\n')
    );
  }

  // 2026-10-04 修：原来 loadMcp/loadSkills 不 await，菜单先于数据打开——第一次开
  // 能力菜单 MCP/技能组永远空的（数据到了要开第二次才见）。当时改成等加载完再开；
  // 2026-11-07 真机实锤反过来也伤人：任一接口慢/挂住（MCP 预连、服务忙），
  // 点「选择能力」就完全没有反应。改成菜单**先开**，数据后台补上——Svelte 响应式
  // 会把到了的技能/MCP 直接填进开着的菜单，加载中给一行占位。
  function openAbilityMenu() {
    plusMenuOpen = false;
    abilityMenuOpen = true;
    if (!skillsData.length && !skillsLoading) loadSkills();
    if (!mcpServers.length && !wasmPlugins.length && !mcpLoading) loadMcp();
  }
  // 「/」菜单分组：技能=自己建的非插件技能；
  // 插件=**全部已启用插件**（第四轮实测「只列了那几个，全都要呀」）。
  // 点任意一行都往输入框插一个 /引用（带技能的插技能名，纯面板插件插插件标题；
  // 2026-10-02 真机实测「很多插件点了不插入输入框」后统一）——面板归右侧栏「+」菜单。
  $: ownSkills = (skillsData || []).filter((sk) => sk.source !== 'plugin' && sk.enabled !== false);
  $: pluginSkills = (skillsData || []).filter((sk) => sk.source === 'plugin' && sk.enabled !== false);
  let pluginMenu = ''; // 展开中的插件名（/ 菜单）

  // —— 顶栏右侧：终端面板 + 产物/预览右侧栏 ——
  let worktreeBySession = {}; // session_id → { repo_root, path, branch, base_branch }
  let worktreeOptIn = {}; // key → boolean（发送前勾选 Worktree）
  let worktreeBusy = false;
  $: activeWorktree = worktreeBySession[currentSessionId || '@new'] || null;
  $: worktreeEnabled = !!activeWorktree || !!worktreeOptIn[currentSessionId || '@new'];

  function toggleWorktreeOpt() {
    const k = curKey();
    if (worktreeBySession[k]) return;
    worktreeOptIn = { ...worktreeOptIn, [k]: !worktreeOptIn[k] };
    plusMenuOpen = false;
  }

  function clearSessionWorktreeState(sid) {
    const nextWt = { ...worktreeBySession };
    delete nextWt[sid];
    worktreeBySession = nextWt;
    if (worktreeOptIn[sid]) {
      const nextOpt = { ...worktreeOptIn };
      delete nextOpt[sid];
      worktreeOptIn = nextOpt;
    }
    if (sid === currentSessionId) {
      rvBaseline = '';
      rvTaskEnd = '';
      rvOverview = null;
      rvFiles = [];
      rvDiff = {};
      refreshGitPane(false);
    }
  }

  async function mergeSessionWorktree() {
    if (!currentSessionId || worktreeBusy) return;
    worktreeBusy = true;
    try {
      const r = await apiPost('/api/session/worktree/merge', { session_id: currentSessionId });
      if (!r.ok) {
        await confirmAsk(r.error || '合并 Worktree 失败', true);
        return;
      }
      clearSessionWorktreeState(currentSessionId);
    } catch (e) {
      await confirmAsk(`合并失败：${e.message || e}`, true);
    } finally {
      worktreeBusy = false;
    }
  }

  async function discardSessionWorktree(keepBranch = false) {
    if (!currentSessionId || worktreeBusy) return;
    if (!keepBranch) {
      const ok = await confirmAsk('确定丢弃该隔离分支及其中所有未合并改动吗？');
      if (!ok) return;
    }
    worktreeBusy = true;
    try {
      const r = await apiPost('/api/session/worktree/discard', {
        session_id: currentSessionId,
        keep_branch: !!keepBranch,
      });
      if (!r.ok) {
        await confirmAsk(r.error || '清理 Worktree 失败', true);
        return;
      }
      clearSessionWorktreeState(currentSessionId);
    } catch (e) {
      await confirmAsk(`清理失败：${e.message || e}`, true);
    } finally {
      worktreeBusy = false;
    }
  }

  let termBySession = {}; // key（currentSessionId || '@new'）→ { lines, input, running, open }
  let termInput = '';
  let termLastKey = null;
  function termStateOf(k) {
    return termBySession[k] || { lines: [], input: '', running: false, open: false };
  }
  function patchTermState(k, fn) {
    const cur = termStateOf(k);
    termBySession = { ...termBySession, [k]: fn(cur) };
  }
  function setTerminalOpen(v, key = currentSessionId || '@new') {
    patchTermState(key, (s) => ({ ...s, open: !!v }));
  }
  $: termKey = currentSessionId || '@new';
  $: if (termKey !== termLastKey) {
    if (termLastKey !== null) {
      patchTermState(termLastKey, (s) => ({ ...s, input: termInput }));
    }
    termLastKey = termKey;
    termInput = termStateOf(termKey).input;
  }
  $: termCurState = termBySession[termKey] || { lines: [], input: '', running: false, open: false };
  $: termLines = termCurState.lines;
  $: termRunning = termCurState.running;
  $: terminalOpen = !!termCurState.open;
  // 右侧面板开合与页签列表按会话隔离（对话 A 打开浏览器/Git/预览面板，切到对话 B 不跟着打开）：
  // 持久化走 sessionStorage['rpBySession']（刷新本页保留各会话状态，重开软件从关着开始）。
  localStorage.removeItem('rpOpen');
  const RP_BUILTIN = [
    { key: 'artifacts', kind: 'artifacts', title: '产物' },
    { key: 'git', kind: 'git', title: 'git' },
    { key: 'web', kind: 'web', title: '浏览器' },
    { key: 'trace', kind: 'trace', title: '时间线' },
    { key: 'board', kind: 'board', title: '项目文件' },
    { key: 'usage', kind: 'usage', title: '使用统计' },
    { key: 'android', kind: 'android', title: '安卓模拟器' },
  ];
  function rpDefaultTabs() {
    return [];
  }
  function rpNormalizeTabs(raw) {
    if (!Array.isArray(raw) || !raw.length) return rpDefaultTabs();
    return raw
      .map((t) => (t && t.key === 'review' ? { ...t, key: 'git', kind: 'git', title: 'git' } : t))
      .filter((t) => t && t.key && t.kind && t.kind !== 'ext' && t.kind !== 'attachment');
  }
  try {
    localStorage.removeItem('rpTabs');
    localStorage.removeItem('rpTab');
    sessionStorage.removeItem('rpOpen');
    sessionStorage.removeItem('rpTabs');
    sessionStorage.removeItem('rpTab');
  } catch {}
  let rpBySession = (() => {
    try {
      const raw = JSON.parse(sessionStorage.getItem('rpBySession') || 'null');
      if (raw && typeof raw === 'object' && !Array.isArray(raw)) {
        const out = {};
        for (const [k, v] of Object.entries(raw)) {
          if (!v || typeof v !== 'object') continue;
          const tabs = rpNormalizeTabs(v.tabs);
          const want = String(v.tab || '').replace(/^review$/, 'git');
          const tab = tabs.some((t) => t.key === want) ? want : (tabs[0] || {}).key || '';
          out[k] = { open: !!v.open, tabs, tab };
        }
        return out;
      }
    } catch {}
    return {};
  })();
  function rpStateOf(k) {
    const s = rpBySession[k];
    if (!s) return { open: false, tabs: rpDefaultTabs(), tab: '' };
    return { open: !!s.open, tabs: Array.isArray(s.tabs) ? s.tabs : [], tab: s.tab || '' };
  }
  let rightPanelOpen = false;
  let rpTabs = rpDefaultTabs();
  let rpTab = '';
  let rpLastKey = null;
  let rpAddOpen = false; // 标签栏 + 号的添加菜单
  // 切换会话时自动保存旧会话右侧栏状态并恢复目标会话状态（新对话首轮分配 session_id 时迁移 @new 状态）
  $: if (termKey !== rpLastKey) {
    if (rpLastKey !== null) {
      if (
        rpLastKey === '@new' &&
        termKey !== '@new' &&
        !rpBySession[termKey] &&
        streaming &&
        (rightPanelOpen || rpTabs.length > 0)
      ) {
        rpBySession = {
          ...rpBySession,
          [termKey]: { open: rightPanelOpen, tabs: rpTabs, tab: rpTab },
          '@new': { open: false, tabs: rpDefaultTabs(), tab: '' },
        };
      } else {
        rpBySession = {
          ...rpBySession,
          [rpLastKey]: { open: rightPanelOpen, tabs: rpTabs, tab: rpTab },
        };
      }
    }
    rpLastKey = termKey;
    const next = rpStateOf(termKey);
    rightPanelOpen = !!next.open;
    rpTabs = next.tabs;
    rpTab = next.tab;
    rpAddOpen = false;
    if (rightPanelOpen && rpTab === 'git') loadReview();
    if (rightPanelOpen && rpTab === 'artifacts') loadArtifacts();
  }
  // 附件 chip 被移除/发送/编辑清空后，右栏的附件标签跟着关掉，别留一张“已移除”的空页
  $: if (rpAttachment && !pendingAttachments.some((a) => a === rpAttachment)) {
    const had = rpTabs.some((t) => t.key === 'att');
    rpAttachment = null;
    if (had) closeRpTab('att');
  }
  let rpFiles = [];
  let traceReload = 0; // 时间线重拉令牌：任务收尾时递增（组件监听它重拉）
  // 「产物」空态/失败的原因（resolveBaseline 没基线、读取出错）——空也要说人话
  let rpArtifactsNote = '';
  // 旧会话历史由检查点回溯而来：可能不全，列表上方给一句说明
  let rpBackfilled = false;
  // —— git 面板（审查+提交合成一个标签）——
  // 两张汇总卡切换文件树：
  // task=本任务改动（影子仓库相对任务起点检查点）
  // cum=累计改动（真仓库相对上游分叉点/HEAD，含已提交+工作区+未跟踪）
  let rvSource = 'work';
  let rvBaseline = ''; // source='task' 时的基线；点「审查」进面板会带上它自己的
  // 任务结束快照：和 rvBaseline 组成任务闭区间；已完成任务用两个快照之间的
  // diff，避免后来别的会话改工作区后把历史改动算进本任务（2026-12-04）。
  let rvTaskEnd = '';
  let rvOverview = null; // /api/git/overview：摘要/状态计数/两张卡/归属集合/时间线
  let rvCumBase = ''; // 累计卡基线（merge-base 或 HEAD，后端算）
  let rvFiles = [];
  let rvLoading = false;
  let rvError = '';
  let rvOpen = {}; // path → 是否展开 diff
  let rvDiff = {}; // path → { loading, text, error }
  let rvMenu = null; // 行右键菜单 { x, y, path }
  // 基线陈旧警告（后端 stale_subtree_warning）：基线里的顶层目录已不在当前工作区，
  // 清单里的「删除」很可能是目录被挪走造成的，不是本任务改的
  let rvWarn = '';
  // 产物面板同源警告（与 rvWarn 同一句话，两个面板各自展示）
  let rpWarn = '';
  // 基线过期（2026-10-31 真机实测「产物不是当前工作区的」）：stale 警告触发时任务档
  // 清单全是基线残留鬼影，不再展示，给「重新以当前状态为起点」按钮重拍
  let rpStale = false; // 已废弃：过期气泡机制整体撤除（2026-10-31），保留变量防旧引用报错
  let rvStale = false;
  let rpStaleCount = 0;
  let rvStaleCount = 0;
  let rpStaleClosed = false; // 用户关掉气泡后本次不再打扰（切会话/工作区即重置）
  let rvStaleClosed = false;
  let rpStaleErr = ''; // 重拍失败就地可见（此前藏在看不见的 note 里=用户「点了没用」）
  let rvStaleErr = '';
  // 用户手动重拍的基线：优先级压过消息流里的旧检查点（会话/工作区切换时清掉）
  let manualBaseline = '';
  // 打开 git 面板并把某个文件展开（产物行「审查」按钮用；变更条撤了，入口只剩产物行）。
  // 审查不是另开的 diff 标签，就是面板里那一行展开。
  let rvFocusPath = '';
  let rvFocusSeq = 0;
  let rvFocusTool = null;
  function normRelPath(p) {
    return String(p || '').replace(/\\/g, '/').replace(/^\.\//, '');
  }
  // —— Git Review / Diff / Commit / Dock 检查点刷新：已剥离至 lib/panel/gitReviewController.ts ——
  const gitReviewCtrl = createGitReviewController({
    getState: () => ({
      rpTabs,
      rightPanelOpen,
      rpTab,
      rvSource,
      rvBaseline,
      rvTaskEnd,
      rvFiles,
      rvLoading,
      rvOpen,
      rvDiff,
      rvOverview,
      rvCumBase,
      rvFocusSeq,
      rpPreviewCache,
      gitMissing,
      dockCp,
      currentSessionId,
      commitSel,
      commitMsg,
      commitBusy,
    }),
    setRpTabs: (v) => (rpTabs = v),
    setRightPanelOpen: (v) => (rightPanelOpen = v),
    setTerminalOpen: (v) => setTerminalOpen(v),
    activateRpTab: (k, r) => activateRpTab(k, r),
    normRelPath: (p) => normRelPath(p),
    setRvSource: (v) => (rvSource = v),
    setRvBaseline: (v) => (rvBaseline = v),
    setRvSource: (v) => (rvSource = v),
    setRvTaskEnd: (v) => (rvTaskEnd = v),
    setRvFiles: (v) => (rvFiles = v),
    setRvLoading: (v) => (rvLoading = v),
    setRvError: (v) => (rvError = v),
    setRvWarn: (v) => (rvWarn = v),
    setRvStale: (v) => (rvStale = v),
    setRvOpen: (v) => (rvOpen = v),
    setRvDiff: (v) => (rvDiff = v),
    setRvOverview: (v) => (rvOverview = v),
    setRvCumBase: (v) => (rvCumBase = v),
    setRvFocusPath: (v) => (rvFocusPath = v),
    setRvFocusTool: (v) => (rvFocusTool = v),
    setRvFocusSeq: (v) => (rvFocusSeq = v),
    setCommitSel: (v) => (commitSel = v),
    setCommitMsg: (v) => (commitMsg = v),
    setCommitBusy: (v) => (commitBusy = v),
    setCommitErr: (v) => (commitErr = v),
    setDockCp: (v) => (dockCp = v),
    rpSet: (p, patch) => rpSet(p, patch),
    openPreviewTab: (p, keep) => openPreviewTab(p, keep),
    toast: (m) => toast(m),
    taskRunning: () => taskRunning(),
    resolveTaskEnd: (b) => resolveTaskEnd(b),
    resolveBaseline: () => resolveBaseline(),
    currentBaseline: () => currentBaseline(),
    initCommitSel: (files, ov) => initCommitSel(files, ov),
    refreshGit: () => refreshGit(),
  });
  const {
    gitFetchJson,
    openGitPanel,
    openReviewDiff,
    openToolDiff,
    openGitFileDiffTab,
    loadReview,
    loadGitOverview,
    refreshGitPane,
    rvLoadOpenDiffs,
    toggleRv,
    loadRvDiff,
    toggleCommitFile,
    doCommit,
    refreshDock,
  } = gitReviewCtrl;
  // 统一 diff 文本 → 带行号的渲染行（左右两个行号列 + 增删着色）
  // rvParse 已随 git 标签迁入 lib/panel/GitPane.svelte（2026-11-15 阶段 A-3）
  let rpLoading = false;
  let rpPreviewPath = ''; // 最近预览的文件（产物列表高亮用）
  let rpSelPath = ''; // 产物列表当前选中行（单击只选中不打开，双击才预览——同项目文件树）
  let artMenu = null; // 产物行右键菜单 { x, y, path }
  /// 产物相对路径 → 绝对路径（多文件夹项目的额外根本身就是绝对路径，原样返回）
  function wsAbs(p) {
    if (/^[a-zA-Z]:[\\/]/.test(String(p)) || String(p).startsWith('\\\\')) return p;
    if (!workspace) return p;
    const sep = workspace.includes('\\') ? '\\' : '/';
    return workspace.replace(/[\\/]+$/, '') + sep + String(p).replace(/\//g, sep);
  }
  function openArtMenu(e, path) {
    // 边缘收进来：菜单 7 项约 220px 高、宽约 150px，右面板贴边时别开出屏幕外
    artMenu = {
      x: Math.max(4, Math.min(e.clientX, window.innerWidth - 160)),
      y: Math.max(4, Math.min(e.clientY, window.innerHeight - 240)),
      path,
    };
  }
  function openRvMenu(detail) {
    rvMenu = {
      x: Math.max(4, Math.min(detail.x, window.innerWidth - 160)),
      y: Math.max(4, Math.min(detail.y, window.innerHeight - 230)),
      path: detail.path,
      file: detail.file || null,
    };
  }
  async function artInsert(path) {
    try {
      // 与「添加上下文」一致：挂文件 chip，不再往正文插 @路径
      pickCtxFile(path);
    } catch { /* 输入框不可用时静默：插入不是关键操作 */ }
  }
  let rpPreviewCache = {}; // path → { loading, content, error, editing, draft, base, editNote, saving, savedAt }（标签切换不重拉）

  // —— 文件预览的未保存修改：刷新/关标签/重开程序都不丢 ——
  // 按「工作区 + 相对路径」存（不同工作区的同名文件不串）；同时存编辑起点内容。
  // 恢复时若磁盘内容已经变了，仍然恢复草稿，但明确提示「保存会覆盖」。
  function fileDraftKey(path) {
    return fileDraftKeyOf(workspace, path);
  }
  function fileDraftMap() {
    return readStorageMap(localStorage, FILE_DRAFT_KEY);
  }
  function fileDraftWrite(map) {
    writeStorageMap(localStorage, FILE_DRAFT_KEY, map);
  }
  function forgetPreviewDraft(path) {
    const map = fileDraftMap();
    const k = fileDraftKey(path);
    if (map[k]) {
      delete map[k];
      fileDraftWrite(map);
    }
  }
  /// 关页/刷新前把「正在编辑且有改动」的标签落盘；已保存/已取消的清掉。
  function persistFileDrafts() {
    const map = fileDraftMap();
    const now = Date.now();
    for (const [path, c] of Object.entries(rpPreviewCache)) {
      if (!c) continue;
      const k = fileDraftKey(path);
      if (c.editing && typeof c.draft === 'string' && c.draft !== (c.content || '')) {
        map[k] = { draft: c.draft, base: typeof c.base === 'string' ? c.base : c.content || '', ts: now };
      } else if (!c.editing) {
        delete map[k];
      }
    }
    fileDraftWrite(pruneFileDrafts(map));
  }
  function restorePreviewDraft(path, content) {
    const map = fileDraftMap();
    const k = fileDraftKey(path);
    const res = computeFileDraftPatch(map[k], content);
    if (res.status === 'none') return;
    if (res.status === 'matched') {
      delete map[k];
      fileDraftWrite(map);
      return;
    }
    rpSet(path, res.patch);
  }

  // —— 网页（右侧面板「网页」页签）——
  // 截图轮询改 screencast 帧端点（内存直出）；面板可见时 600ms 自动刷帧
  // 桌面壳在跑时，页面是壳窗口里的 child webview（真页面真交互）——面板只留
  //      占位区并把矩形报给后端（壳里的 webview 摆到这块）；浏览器直开 5173 时
  //      仍是 screencast 帧流，两条路径由后端 state.mode + 是否在 Tauri 里共同决定。
  let allWebTabs = []; // 后端全量标签（含 session_id）
  let webTabs = []; // 当前会话可见标签：{ id, agent, title, url, loading, suspended, visible, session_id }
  let webLastSessionKey = null;
  // 服务端标签清单按 target id 唯一；建页竞态（2026-11-20 并发 agent 建页，日志里
  // 两条 browser.tab.new 同毫秒、同 id）会漏出重复 id。标签条按 id 做 keyed each，
  // 重复 key 抛 each_key_duplicate 会中断整轮 Svelte 更新——右栏面板不渲染、窗口
  // 按钮跟着错位。入前端时先按 id 去重，保序留第一条。
  function uniqWebTabs(list) {
    const seen = new Set();
    return (Array.isArray(list) ? list : []).filter((t) => {
      if (!t || !t.id || seen.has(t.id)) return false;
      seen.add(t.id);
      return true;
    });
  }
  function filterWebTabsForSession(list, sid) {
    const arr = uniqWebTabs(list);
    return arr.filter((t) => !t.session_id || (sid && t.session_id === sid));
  }
  function applyFilteredWebTabs(keepActive = true) {
    const tabs = filterWebTabsForSession(allWebTabs, currentSessionId);
    const stale =
      tabs.length !== webTabs.length ||
      tabs.some((t, i) => {
        const o = webTabs[i];
        return (
          !o ||
          o.id !== t.id ||
          o.title !== t.title ||
          o.url !== t.url ||
          o.agent !== t.agent ||
          o.session_id !== t.session_id
        );
      });
    if (stale || !keepActive) {
      webTabs = tabs;
    }
    if (!keepActive || !tabs.some((t) => t.id === webActiveId)) {
      webActiveId = tabs.length ? tabs[tabs.length - 1].id : '';
    }
    const act = tabs.find((t) => t.id === webActiveId) || null;
    const addrEl = document.querySelector('.web-address');
    if (document.activeElement !== addrEl && !webBusy && !(!act && webError)) {
      webAddress = act ? (act.url === 'about:blank' ? '' : act.url || '') : '';
    }
    return { tabs, act, stale };
  }
  $: if ((currentSessionId || '') !== webLastSessionKey) {
    webLastSessionKey = currentSessionId || '';
    if (allWebTabs.length || webTabs.length) {
      const { act } = applyFilteredWebTabs(true);
      const actBlank = !act || !act.url || act.url === 'about:blank';
      if (rpTab === 'web' && rightPanelOpen) {
        if (webActiveId && !actBlank) webActivate(webActiveId);
        else if (webNative) webNotifyHidden();
      }
    }
  }
  // —— 思考/工具：过程块的展开态（2026-10-30 排布重做）——
  // —— 任务清单 dock（贴输入框上方、展开向上、与提问上下堆叠）——
  // 清单语义=当前会话最后一次 todo 调用（整表替换）。
  // 手动态规则（2026-11-13 立规则；2026-11-22 补持久化并定案）：
  // - **叉掉按清单指纹生效**：同一条清单（条目内容同）跨刷新/重启/切会话永不再出现
  //   （细行/面板都算出现）——叉掉态存 localStorage，之前只存内存，一刷新就复活
  //   （2026-11-22 用户两次实锤）；
  // - **模型写了条目不同的新清单 = 新任务，正常出现**（流式期间到来的自动展开，
  //   2026-11-13 口径）——用户明确：限制新清单出现不合理；
  // - 条目只更新状态不算新清单；发消息本身不展开旧清单。
  let todoDockPinned = null; // null=跟随自动规则；true/false=用户手动展开/收起
  let todoDockDismissed = false; // 用户叉掉：新的清单调用出现前不再自动冒出
  let todoDockKey = null; // 上一次同步的会话 key（切会话重置手动态）
  let todoSeenRef = null; // 最近一次见过的清单指纹（条目内容拼接，不含状态）
  let todoSeenTurn = -1; // 该清单所属的流式轮（跨轮判定）
  let todoSeenStreaming = false; // 上一刻的流式态（轮计数用）
  let todoTurnNo = 0; // 流式轮计数（false→true 加一）
  let todoAutoOpen = false; // 本轮出现过新清单调用（唯一的自动展开资格）
  // 手动态持久化（2026-11-22 用户实锤「叉掉之后刷新又显示出来」）：之前只存内存，
  // 刷新即丢、重建消息后叉掉态清零、dock 复活。按「会话 + 清单指纹」存 localStorage
  // ——同一条清单的叉掉/手动收展跨刷新、跨切会话保留；指纹变了（新一轮真写了
  // 新任务）才回到自动规则（2026-11-13 口径不变）。@new 未定会话不存。
  const TODO_MANUAL_KEY = 'pawchTodoDockManual';
  function todoManualLoad(sid) {
    if (!sid) return null;
    try {
      return JSON.parse(localStorage.getItem(TODO_MANUAL_KEY) || '{}')[sid] || null;
    } catch {
      return null;
    }
  }
  function todoManualSave(sid, ref, dismissed, pinned) {
    if (!sid || ref == null) return;
    try {
      const all = JSON.parse(localStorage.getItem(TODO_MANUAL_KEY) || '{}');
      all[sid] = { ref, dismissed: !!dismissed, pinned: pinned === null ? null : !!pinned };
      localStorage.setItem(TODO_MANUAL_KEY, JSON.stringify(all));
    } catch {}
  }
  $: currentTodoCall = latestTodoCall(messages);
  // 显式空清单（模型清零）= 藏 dock；currentTodo null = 没有清单
  $: currentTodo = currentTodoCall && currentTodoCall.todos.length ? { todos: currentTodoCall.todos } : null;
  $: todoDoneN = currentTodo ? currentTodo.todos.filter((t) => t.status === 'completed').length : 0;
  $: todoHasUnfinished = !!currentTodo && currentTodo.todos.some((t) => t.status !== 'completed');
  $: todoCur = currentTodo
    ? currentTodo.todos.find((t) => t.status === 'in_progress') ||
      currentTodo.todos.find((t) => t.status !== 'completed') ||
      currentTodo.todos[currentTodo.todos.length - 1]
    : null;
  $: todoDockVisible = !!currentTodo && !todoDockDismissed;
  $: todoDockOpen = todoDockVisible && (todoDockPinned !== null ? todoDockPinned : todoAutoOpen && todoHasUnfinished);
  // 轮计数先行（Svelte 5 legacy 同 flush 按声明序执行：先记轮，再看清单出处）
  $: trackTodoTurn(streaming);
  $: trackTodoCall(currentTodoCall ? currentTodoCall.ref : null);
  function trackTodoTurn(stream) {
    if (stream && !todoSeenStreaming) {
      todoTurnNo += 1;
      todoAutoOpen = false; // 新轮开始：上一轮的自动展开资格清零
    }
    if (!stream) todoAutoOpen = false;
    todoSeenStreaming = stream;
  }
  function trackTodoCall(ref) {
    if (ref === todoSeenRef) return;
    // 叉掉按**清单指纹**生效：同一条清单（条目内容同）跨刷新/重启永不再出现；
    // 模型写了条目不同的新清单 = 新任务，按原自动规则出现（流式期间到来的自动展开）
    // ——2026-11-22 用户定案：限制新清单出现不合理。
    if (todoSeenRef === null || todoSeenTurn !== todoTurnNo) {
      const saved = todoManualLoad(currentSessionId || null);
      if (saved && saved.ref === ref) {
        todoDockDismissed = !!saved.dismissed;
        todoDockPinned = saved.pinned === undefined ? null : saved.pinned;
      } else {
        todoDockDismissed = false;
        todoDockPinned = null;
        todoManualSave(currentSessionId || null, ref, false, null);
      }
    }
    todoSeenRef = ref;
    todoSeenTurn = todoTurnNo;
    todoAutoOpen = todoSeenStreaming; // 流式期间到来的清单才有自动展开资格
  }
  function toggleTodoDock() {
    todoDockPinned = !todoDockOpen;
    todoManualSave(curKey() === '@new' ? null : curKey(), todoSeenRef, todoDockDismissed, todoDockPinned);
  }
  function dismissTodoDock() {
    todoDockDismissed = true;
    todoManualSave(curKey() === '@new' ? null : curKey(), todoSeenRef, true, todoDockPinned);
  }
  let nowTick = Date.now(); // 实时计时滴答（流式期间每秒更新）
  let tickTimer = null;
  let wasAnyStreaming = false;
  let memoryReclaimTimer = null;
  let lastReclaimSessionId = null;
  function scheduleMemoryReclaim(delayMs = 2500) {
    if (memoryReclaimTimer) clearTimeout(memoryReclaimTimer);
    memoryReclaimTimer = setTimeout(() => {
      memoryReclaimTimer = null;
      if (anyStreaming) return;
      try {
        if (typeof performance !== 'undefined' && typeof performance.clearResourceTimings === 'function') {
          performance.clearResourceTimings();
        }
      } catch {}
      const api = winApi || (typeof window !== 'undefined' ? window.agentWinApi : null);
      if (api && typeof api.reclaimMemory === 'function') {
        api.reclaimMemory().catch(() => {});
      }
    }, delayMs);
  }
  $: anyStreaming = Object.values(sessionMsgs).some((arr) => arr.some((m) => m.role === 'assistant' && m.streaming));
  $: if (anyStreaming && !tickTimer) tickTimer = setInterval(() => (nowTick = Date.now()), 1000);
  $: if (!anyStreaming && tickTimer) {
    clearInterval(tickTimer);
    tickTimer = null;
  }
  $: {
    if (wasAnyStreaming && !anyStreaming) {
      scheduleMemoryReclaim(2500);
    }
    wasAnyStreaming = anyStreaming;
  }
  $: if (currentSessionId !== lastReclaimSessionId) {
    const hadPrev = lastReclaimSessionId !== null;
    lastReclaimSessionId = currentSessionId;
    if (hadPrev && !anyStreaming) scheduleMemoryReclaim(2000);
  }
  /// 轮收尾：停表（工作用时冻结；还开着的思考阶段也关表累加），过程块默认收起、留结尾语
  function endTurn(m) {
    const closed = m.thinkPhaseStart ? Date.now() - m.thinkPhaseStart : 0;
    const settled = settleThinking(m.parts || [], closed).map((p) =>
      p.type === 'tool' && p.status === 'running'
        ? { ...p, status: 'fail', preview: p.preview || '已中断' }
        : p,
    );
    const tools = Array.isArray(m.tools)
      ? m.tools.map((t) => (t.status === 'running' ? { ...t, status: 'fail' } : t))
      : m.tools;
    return {
      ...m,
      streaming: false,
      parts: settled,
      tools,
      workMs: m.workMs || (m.workStartedAt ? Date.now() - m.workStartedAt : 0),
      thinkMs: (m.thinkMs || 0) + closed,
      thinkPhaseStart: 0,
      // 轮次终结 = 挂着的提问也终结了（回答/跳过/停止）：提问卡不能在 dock 里挂着等
      question: m.question && m.question.answered === null ? { ...m.question, answered: { dismissed: true } } : m.question,
    };
  }
  /// 流式滚动区自动跟随（思考框、工具参数区共用）：内容增长时贴底；用户上滚 →
  /// 停（followchange 通知界面）；滚回最底 → 恢复。只在流式（active=true）时启动——
  /// 历史里展开一段长内容应该从顶部读起，不能一打开就跳到底。
  /// 2026-10-31 修「上滑被强行拽回」：靠「是否贴底」判意图在流式下永远输——
  /// MutationObserver 每次新内容都把位置拽回底部，scroll 事件到达时几何上总在
  /// 底部。改为滚轮/触摸一出手立即停跟（同步，先于任何拽回），scroll 事件只按
  /// 方向判（向上=用户、向下到底=恢复），跟随拽回不误伤。
  /// 复制到剪贴板：优先异步 Clipboard API，拒绝/不可用时退回 execCommand
  /// （无头/权限被拒时前者会失败，不能让「复制」变摆设）
  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try {
        ok = document.execCommand('copy');
      } catch {}
      ta.remove();
      return ok;
    }
  }
  /// 回复正文的点击委托：代码块「复制」与站内文件引用（doc-cite）落预览标签。
  async function onContentClick(e) {
    const t = e.target instanceof HTMLElement ? e.target : null;
    if (!t) return;
    const copy = t.closest('button.md-copy');
    if (copy) {
      e.preventDefault();
      const pre = copy.closest('.md-codeblock')?.querySelector('pre');
      if (!pre) return;
      if (!copy.dataset.origHtml) copy.dataset.origHtml = copy.innerHTML;
      const prevTimer = Number(copy.dataset.copyTimer || 0);
      if (prevTimer) clearTimeout(prevTimer);
      const ok = await copyText(pre.innerText);
      copy.classList.remove('is-copied', 'is-copy-err');
      if (ok) {
        copy.classList.add('is-copied');
        copy.innerHTML =
          '<svg class="md-copy-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"></path></svg>';
        copy.setAttribute('title', '已复制');
        copy.setAttribute('aria-label', '已复制');
      } else {
        copy.classList.add('is-copy-err');
        copy.setAttribute('title', '复制失败');
        copy.setAttribute('aria-label', '复制失败');
      }
      copy.dataset.copyTimer = String(
        setTimeout(() => {
          copy.classList.remove('is-copied', 'is-copy-err');
          if (copy.dataset.origHtml) copy.innerHTML = copy.dataset.origHtml;
          copy.setAttribute('title', '复制代码');
          copy.setAttribute('aria-label', '复制代码');
          delete copy.dataset.copyTimer;
        }, 1200)
      );
      return;
    }
    const img = t.closest('img.md-img');
    if (img) {
      e.preventDefault();
      previewImageModal = img.src;
      return;
    }
    const a = t.closest('a.doc-cite');
    if (!a) return;
    e.preventDefault();
    const p = new URL(a.href, location.origin).searchParams.get('path');
    if (p) openPreviewTab(p);
  }
  // 工具结果里的截图：browser 截图会把 `![页面截图](/api/workspace/raw?path=...)`
  // 写在结果最前面。**只在收尾展示**（多步任务中途的截图是模型自查用的，静默让
  // 模型自己看；气泡里摊出整轮的每一张只会重复刷屏——真机 2026-11-07「两张一样的图」）：
  let webActiveId = '';
  let webAddress = '';
  let webBusy = false;
  let webError = ''; // 建页/导航失败的面板内提示（不再静默）
  let webShotT = 0; // 帧缓存穿透参数（自动刷新与动作后递增触发 <img> 重载）
  let webBodyW = 0;
  let webBodyH = 0; // 面板内容区实际尺寸（驱动浏览器视口跟随，截图铺满无黑边）
  let webBodyEl = null; // 面板内容区元素（：量矩形给壳里的 child webview 定位）
  let webStateReady = false; // 浏览器状态已加载过一次
  let webMode = 'headless'; // 后端宿主模式：shell / headless
  let webMenuOpen = false;
  let webDeviceMenuOpen = false;
  let webDialog = null;
  let shellModalLive = false;
  let webModalSrc = '';
  let webViewportKey = '';
  let webDeviceMode = (() => {
    try {
      return normalizeWebDeviceMode(localStorage.getItem('pawch.webDeviceMode'));
    } catch {
      return 'auto';
    }
  })();
  let webViewportZoom = 1;
  let rpWidth = Number(localStorage.getItem('rpWidth')) || 420;
  let rpResizing = false;
  let rpWebDragSnap = false;

  const webShellCtrl = createWebShellController({
    getState: () => ({
      currentSessionId,
      webNative,
      webActive,
      webActiveId,
      webTabs,
      webShowShot,
      webMode,
      webMenuOpen,
      webDeviceMenuOpen,
      webStateReady,
      webBodyEl,
      rpTab,
      rightPanelOpen,
      rpResizing,
      rpWebDragSnap,
      shellModalLive,
      webModalSrc,
      webViewportKey,
      webDeviceMode,
      webShotT,
      browserOn,
      winApi,
    }),
    setState: (patch) => {
      if ('webMenuOpen' in patch) webMenuOpen = patch.webMenuOpen;
      if ('webDeviceMenuOpen' in patch) webDeviceMenuOpen = patch.webDeviceMenuOpen;
      if ('webMode' in patch) webMode = patch.webMode;
      if ('webDialog' in patch) webDialog = patch.webDialog;
      if ('webStateReady' in patch) webStateReady = patch.webStateReady;
      if ('allWebTabs' in patch) allWebTabs = patch.allWebTabs;
      if ('webTabs' in patch) webTabs = patch.webTabs;
      if ('webError' in patch) webError = patch.webError;
      if ('webActiveId' in patch) webActiveId = patch.webActiveId;
      if ('webAddress' in patch) webAddress = patch.webAddress;
      if ('rightPanelOpen' in patch) rightPanelOpen = patch.rightPanelOpen;
      if ('shellModalLive' in patch) shellModalLive = patch.shellModalLive;
      if ('webModalSrc' in patch) webModalSrc = patch.webModalSrc;
      if ('webViewportKey' in patch) webViewportKey = patch.webViewportKey;
      if ('webDeviceMode' in patch) webDeviceMode = normalizeWebDeviceMode(patch.webDeviceMode);
      if ('webViewportZoom' in patch) webViewportZoom = patch.webViewportZoom;
      if ('webShotT' in patch) webShotT = patch.webShotT;
    },
    uniqWebTabs: (list) => uniqWebTabs(list),
    applyFilteredWebTabs: (keepActive) => applyFilteredWebTabs(keepActive),
    addRpTab: (tab) => addRpTab(tab),
  });
  const {
    apiJson,
    webApi,
    inTauriShell,
    resolveWebMode,
    webMenuOverlay,
    webToggleMenu,
    webToggleDeviceMenu,
    webToggleRpAddMenu,
    webCloseMenu,
    shellModalOn,
    shellModalOff,
    shellSuppressSync,
    webActivate,
    webNotifyHidden,
    loadWebState,
    webStartAgentWatch,
    webStopAgentWatch,
    hasAgentWatch,
    webWatchRect,
    webQueueViewport,
    webSyncViewport,
  } = webShellCtrl;

  function setWebDeviceMode(mode) {
    const next = normalizeWebDeviceMode(mode);
    webDeviceMode = next;
    try { localStorage.setItem('pawch.webDeviceMode', next); } catch {}
    if (webBodyEl) {
      const layout = computeWebViewportRect(clampWebViewport(webBodyEl.getBoundingClientRect()), next);
      webViewportZoom = layout.zoom;
    } else {
      webViewportZoom = 1;
    }
    webViewportKey = '';
    webSyncViewport(false, true);
  }

  function toggleRpAddMenu(btn) {
    // 壳模式且当前正展示真实网页时，与「⋯」和四态视口菜单一样走置顶透明 child webview（wv-menu）：
    // 原生 WebView2 纹丝不动、不隐藏不切截图，彻底消除点「+」菜单时的浏览器闪烁；
    // 空白页或其它右栏标签页没有原生网页压盖，直接展开常规 HTML 菜单。
    if (webNative && rpTab === 'web' && webShowShot && btn) {
      rpAddOpen = false;
      const items = rpAddable.map((p) => ({
        key: p.key,
        title: p.title,
        svg: p.kind === 'ext' ? menuExtIcon(p.name) : (RP_TAB_ICONS[p.kind] || RP_TAB_ICONS.file),
      }));
      try { localStorage.setItem('pawch.rpAddItems', JSON.stringify(items)); } catch {}
      webToggleRpAddMenu(btn);
      return;
    }
    rpAddOpen = !rpAddOpen;
  }

  let lastRpAddPickTs = 0;
  function handleRpAddPick(payload) {
    if (!payload || typeof payload.key !== 'string') return;
    if (payload.ts && payload.ts === lastRpAddPickTs) return;
    if (payload.ts) lastRpAddPickTs = payload.ts;
    const found = rpAddable.find((p) => p.key === payload.key);
    if (found) addRpTab(found);
  }

  // 壳模式浮层菜单（menu.html）是独立同源 child webview：选中视口模式或「+」添加面板后
  // 写 localStorage + BroadcastChannel，主窗口毫秒级响应，不依赖 2s 轮询。
  const onWebDeviceStorage = (e) => {
    if (e && e.key === 'pawch.webDeviceMode' && e.newValue) {
      setWebDeviceMode(e.newValue);
    } else if (e && e.key === 'pawch.rpAddPick' && e.newValue) {
      try { handleRpAddPick(JSON.parse(e.newValue)); } catch {}
    } else if (e && e.key === 'pawch.webAction' && e.newValue) {
      loadWebState();
    }
  };
  let webDeviceBc = null;
  let rpAddBc = null;
  let webActionBc = null;
  if (typeof window !== 'undefined') {
    window.addEventListener('storage', onWebDeviceStorage);
    try {
      if (typeof BroadcastChannel !== 'undefined') {
        webDeviceBc = new BroadcastChannel('pawch-web-device');
        webDeviceBc.onmessage = (ev) => {
          if (ev?.data?.mode) setWebDeviceMode(ev.data.mode);
        };
        rpAddBc = new BroadcastChannel('pawch-rp-add');
        rpAddBc.onmessage = (ev) => {
          handleRpAddPick(ev?.data);
        };
        webActionBc = new BroadcastChannel('pawch-web-action');
        webActionBc.onmessage = () => {
          loadWebState();
        };
      }
    } catch {}
  }

  // 离开网页页签/关面板：壳模式让壳关浮层（幂等），无头模式收起 HTML 下拉
  $: if (rpTab !== 'web' || !rightPanelOpen) {
    if (webNative) webMenuOverlay({ open: false });
    else if (webMenuOpen || webDeviceMenuOpen) {
      webMenuOpen = false;
      webDeviceMenuOpen = false;
    }
  }
  $: webNative = webMode === 'shell' && inTauriShell();
  $: if (typeof MutationObserver !== 'undefined') {
    if (!globalThis.__pawchModalObs) {
      let modalRaf = 0;
      globalThis.__pawchModalObs = new MutationObserver(() => {
        if (modalRaf) return;
        modalRaf = requestAnimationFrame(() => {
          modalRaf = 0;
          shellSuppressSync();
        });
      });
      globalThis.__pawchModalObs.observe(document.body, { childList: true, subtree: true });
    }
  }
  $: webActive = webTabs.find((t) => t.id === webActiveId) || null;
  $: if (rpLastKey === termKey) {
    rpBySession[termKey] = { open: rightPanelOpen, tabs: rpTabs, tab: rpTab };
    try {
      sessionStorage.setItem('rpBySession', JSON.stringify(rpBySession));
    } catch {}
  }
  $: webShowShot = !!(webActive && webActive.url && webActive.url !== 'about:blank');
  $: webShowing = rpTab === 'web' && rightPanelOpen && !!webActiveId && webShowShot;
  $: if (webShowing && webBodyW) {
    webViewportKey = '';
    webQueueViewport();
  }
  $: if (rpTab === 'web' && rightPanelOpen && webBodyW && webActive && webShowShot) webQueueViewport();
  // 弹窗（如设置）开着时后台首次打开/加载网页：立刻触发 shellSuppressSync 拉起实时垫底帧预览，
  // 既不挡弹窗又能实时看到网页操作进度。
  $: if (webNative && rpTab === 'web' && rightPanelOpen && webShowShot && webActive) shellSuppressSync();
  // 离开网页面板/关右侧栏时清空可见页；停在空白页（!webShowShot）时仅藏掉白底原生窗口，仍保留当前选中 tabId 供 browser list / close others 识别
  $: if (rpTab !== 'web' || !rightPanelOpen) {
    webNotifyHidden('');
  } else if (webNative && !webShowShot) {
    webNotifyHidden(webActiveId || '');
  }
  webStartAgentWatch();
  $: if (!browserOn && hasAgentWatch()) {
    webStopAgentWatch();
  } else if (browserOn && !hasAgentWatch()) {
    webStartAgentWatch();
  }
  onDestroy(() => {
    stopStreamFollow();
    webStopAgentWatch();
    if (typeof window !== 'undefined') window.removeEventListener('storage', onWebDeviceStorage);
    if (webDeviceBc) { try { webDeviceBc.close(); } catch {} webDeviceBc = null; }
    if (rpAddBc) { try { rpAddBc.close(); } catch {} rpAddBc = null; }
    if (webActionBc) { try { webActionBc.close(); } catch {} webActionBc = null; }
  });

  let webFrameTimer = null;
  // 仅无头模式需要轮询递增 webShotT；壳模式弹窗让位由 webShellCtrl 的离屏预解码双缓冲负责（零闪烁）
  $: if (rpTab === 'web' && rightPanelOpen && webShowShot && !webNative && !webFrameTimer) {
    webFrameTimer = setInterval(() => { webShotT += 1; }, 600);
  } else if ((rpTab !== 'web' || !rightPanelOpen || !webShowShot || webNative) && webFrameTimer) {
    clearInterval(webFrameTimer);
    webFrameTimer = null;
  }

  $: if (webNative && rpTab === 'web' && rightPanelOpen && webBodyEl) webWatchRect(true);
  $: if (!(webNative && rpTab === 'web' && rightPanelOpen)) webWatchRect(false);
  let webSyncHeartbeat = null;
  $: if (rpTab === 'web' && rightPanelOpen && webActive && webStateReady && !webSyncHeartbeat) {
    webSyncHeartbeat = setInterval(() => webQueueViewport(), 1000);
  } else if (!(rpTab === 'web' && rightPanelOpen && webActive && webStateReady) && webSyncHeartbeat) {
    clearInterval(webSyncHeartbeat);
    webSyncHeartbeat = null;
  }
  // —— 内置浏览器控制：已剥离至 web/src/lib/panel/webBrowserController.js ——
  const webCtrl = createWebBrowserController({
    getState: () => ({
      webActive,
      webBusy,
      webNative,
      webAddress,
      webShotT,
      currentSessionId,
    }),
    setState: (patch) => {
      if ('webShotT' in patch) webShotT = patch.webShotT;
      if ('webError' in patch) webError = patch.webError;
      if ('webDialog' in patch) webDialog = patch.webDialog;
      if ('webBusy' in patch) webBusy = patch.webBusy;
      if ('webActiveId' in patch) webActiveId = patch.webActiveId;
      if ('webAddress' in patch) webAddress = patch.webAddress;
    },
    webApi,
    webCloseMenu,
    loadWebState,
    webActivate,
  });
  const {
    webMenuAction,
    webDialogAction,
    webNewTab,
    webOpenUrlInNewTab,
    webCloseTab,
    selectWebTab,
    webGo,
    webAction,
    webShotClick,
    webShotWheel,
  } = webCtrl;
  window.__pawchOpenWebTab = webOpenUrlInNewTab;

  async function runTerm(cmd) {
    const skey = currentSessionId || '@new';
    const idx = termStateOf(skey).lines.length;
    if (skey === termKey) termInput = '';
    patchTermState(skey, (s) => ({
      ...s,
      running: true,
      input: '',
      lines: [...s.lines, { cmd, out: '', ok: true }],
    }));
    try {
      const r = await apiPost('/api/shell', {
        command: cmd,
        session_id: skey === '@new' ? '' : skey,
      });
      patchTermState(skey, (s) => ({
        ...s,
        lines: s.lines.map((l, i) =>
          i === idx ? { ...l, out: (r.output || '').trim(), ok: r.ok !== false } : l
        ),
      }));
    } catch (e) {
      patchTermState(skey, (s) => ({
        ...s,
        lines: s.lines.map((l, i) =>
          i === idx ? { ...l, out: `请求失败: ${e.message || e}`, ok: false } : l
        ),
      }));
    }
    patchTermState(skey, (s) => ({ ...s, running: false }));
  }

  // 当前任务基线 = 消息流里**当前这一轮**的检查点（口径与单测见 lib/baseline.js）。
  function currentBaseline() {
    return currentBaselineFrom(messages);
  }

  /// 产物基线：本会话消息流里的检查点 → 本会话自己的检查点（mine）。
  /// **不再兜底「全局最新」**（2026-10-02 实测）：别的会话的任务起点当基线，本会话
  /// 早于该起点的改动（如上一轮会话造的 test.pdf）全被算成「基线里已有的」——
  /// 产物面板假空。会话确实没有检查点（早于 2026-10-02 非 git 工作区修复前跑的）
  /// 就明说没有基线，别拿别人的起点充数。
  /// 任务是否还在跑（决定「本任务改动」用起点→工作区，还是起点→结束快照）
  function sessionRunning() {
    const key = currentSessionId || '@new';
    return !!streams[key];
  }
  /// 任务是否可能仍在跑：本地有流，或最后一条不是助手收尾（断线重连后没有本地流
  /// 但服务端还在跑的场景）。用于决定用闭区间还是起点→工作区。
  function taskRunning() {
    if (sessionRunning()) return true;
    const last = messages && messages.length ? messages[messages.length - 1] : null;
    return !!last && last.role !== 'assistant';
  }
  /// 给定任务起点，找它之后最早的一条「任务结束快照」（后端按 Agent-Session 归属算）。
  async function resolveTaskEnd(startId) {
    if (!startId) return '';
    try {
      const q = currentSessionId
        ? `?session=${encodeURIComponent(currentSessionId)}&start=${encodeURIComponent(startId)}`
        : `?start=${encodeURIComponent(startId)}`;
      const r = await gitFetchJson(`/api/checkpoints${q}`);
      return (r.task_end && r.task_end.id) || '';
    } catch {
      return '';
    }
  }
  async function resolveBaseline(opts = {}) {
    // 用户手动重拍的基线最优先（基线过期后点「重新以当前状态为起点」就是它）
    if (manualBaseline) return { id: manualBaseline, end: '', note: '' };
    if (!opts.sessionFirst) {
      const inStream = currentBaseline();
      if (inStream) return { id: inStream, end: await resolveTaskEnd(inStream), note: '' };
    }
    try {
      const q = currentSessionId ? `?session=${encodeURIComponent(currentSessionId)}` : '';
      const r = await gitFetchJson(`/api/checkpoints${q}`);
      // 产物面板（sessionFirst）取会话**最早**的检查点=会话起点：「这个会话产出过什么」
      // 按整条会话算。危险工具的执行前快照会把 mine 刷爆（2026-10-31 实测：16 个全是
      // shell/edit 快照），最新一条只是最后一个任务的切片——用它当基线，会话早先的
      // 产物全部隐身（真机实测「切回产生 index.html 的会话看不到产物」）。
      if (opts.sessionFirst) {
        if (r.first && r.first.id) return { id: r.first.id, end: '', note: '' };
        const mineAll = r.mine || [];
        if (mineAll.length) return { id: mineAll[mineAll.length - 1].id, end: '', note: '' };
        return { id: '', end: '', note: currentSessionId ? '该会话运行时还没有检查点（产物归因需要任务起点快照）' : '新对话还没有任务记录' };
      }
      // 任务档基线取「最新一条任务起点」：中途危险工具快照（shell/edit…）会挤在
      // mine 前面，拿它当基线会把整轮改动切碎（任务跑动中尤其明显）。
      const task = r.task || (r.mine || [])[0];
      if (task) return { id: task.id, end: (r.task_end && r.task_end.id) || '', note: '' };
      return { id: '', end: '', note: currentSessionId ? '该会话运行时还没有检查点（产物归因需要任务起点快照）' : '新对话还没有任务记录' };
    } catch (e) {
      return { id: '', end: '', note: `读取检查点失败: ${e.message || e}` };
    }
  }

  // 产物面板 = 「这个会话改到过哪些文件」：只读后端按会话记的产物账本。
  // 不再拿工作区全局 diff / 会话起点基线做差——会话活得久，别的会话后来写进
  // 同一工作区的文件会全算到它头上（2026-11-06 校园网会话里冒出便利店 index.html
  // 与整目录截图，实测）。旧会话没有账本时只回退到消息里明确 write_file/edit_file
  // 的路径，绝不回退到全局 diff。
  async function loadArtifacts() {
    rpLoading = true;
    rpWarn = '';
    rpStale = false;
    rpStaleErr = '';
    rpBackfilled = false;
    // 旧会话兜底：对话里明确写过的文件（精确但可能不全——shell/截图产生的改动看不到）
    const derived = filesTouchedInMessages(messages, workspace);
    try {
      if (!currentSessionId) {
        rpFiles = derived;
        rpArtifactsNote = derived.length ? '' : '新对话还没有产物。agent 改动工作区文件后会列在这里。';
        rpLoading = false;
        return;
      }
      const r = await apiGet(`/api/artifacts?session=${encodeURIComponent(currentSessionId)}`);
      if (r.error) {
        rpFiles = derived;
        rpArtifactsNote = `读取产物记录失败: ${r.error}`;
        rpLoading = false;
        return;
      }
      const seen = new Map();
      for (const f of r.files || []) seen.set(f.path, f);
      for (const f of derived) if (!seen.has(f.path)) seen.set(f.path, f);
      rpFiles = [...seen.values()];
      rpBackfilled = !!r.backfilled;
      if (r.tracked) {
        rpArtifactsNote = r.note || (rpFiles.length ? '' : '本会话还没有改动过工作区里的文件。');
      } else {
        rpArtifactsNote = r.note || '这个会话早于产物归属记录：这里只列出对话里明确写过的文件，shell 命令和截图产生的改动从下一轮任务开始记录。';
      }
    } catch (e) {
      rpFiles = derived;
      rpArtifactsNote = `读取产物记录失败: ${e.message || e}`;
    }
    rpLoading = false;
  }

  // —— 右侧面板（拖拽调宽 / 标签管理 / 预览编辑 / 作用域重置 / 重拍基线）：已剥离至 lib/panel/rightPanelController.ts ——
  const rightPanelCtrl = createRightPanelController({
    RP_BUILTIN,
    getState: () => ({
      rpTabs,
      rpTab,
      rightPanelOpen,
      terminalOpen,
      rpWidth,
      rpResizing,
      rpWebDragSnap,
      rpStripEl,
      rpPreviewCache,
      webNative,
      webActive,
      webShowShot,
      shellModalLive,
      webBodyEl,
      webShotT,
      winApi,
      browserOn,
      androidOn,
      currentSessionId,
    }),
    setRpTabs: (v) => (rpTabs = v),
    setRpTab: (v) => (rpTab = v),
    setRpAddOpen: (v) => (rpAddOpen = v),
    setRightPanelOpen: (v) => (rightPanelOpen = v),
    setTerminalOpen: (v) => setTerminalOpen(v),
    setRpWidth: (v) => (rpWidth = v),
    setRpResizing: (v) => (rpResizing = v),
    setRpWebDragSnap: (v) => (rpWebDragSnap = v),
    setRpPreviewPath: (v) => (rpPreviewPath = v),
    setRpPreviewCache: (v) => (rpPreviewCache = v),
    setWebShotT: (v) => (webShotT = v),
    setWebViewportKey: (v) => (webViewportKey = v),
    webSyncViewport: (imm, force) => webSyncViewport(imm, force),
    setRvBaseline: (v) => (rvBaseline = v),
    setRvSource: (v) => (rvSource = v),
    setRvTaskEnd: (v) => (rvTaskEnd = v),
    setRvOverview: (v) => (rvOverview = v),
    setRvCumBase: (v) => (rvCumBase = v),
    setRvFiles: (v) => (rvFiles = v),
    setRvOpen: (v) => (rvOpen = v),
    setRvDiff: (v) => (rvDiff = v),
    setRvWarn: (v) => (rvWarn = v),
    setRpFiles: (v) => (rpFiles = v),
    setRpSelPath: (v) => (rpSelPath = v),
    setArtMenu: (v) => (artMenu = v),
    setRpArtifactsNote: (v) => (rpArtifactsNote = v),
    setRpBackfilled: (v) => (rpBackfilled = v),
    setRpWarn: (v) => (rpWarn = v),
    setManualBaseline: (v) => (manualBaseline = v),
    setRpStale: (v) => (rpStale = v),
    setRvStale: (v) => (rvStale = v),
    setRpStaleClosed: (v) => (rpStaleClosed = v),
    setRvStaleClosed: (v) => (rvStaleClosed = v),
    setRpStaleErr: (v) => (rpStaleErr = v),
    setRvStaleErr: (v) => (rvStaleErr = v),
    tick,
    loadArtifacts: () => loadArtifacts(),
    refreshGitPane: (imm) => refreshGitPane(imm),
    loadWebState: () => loadWebState(),
    confirmAsk: (m) => confirmAsk(m),
    forgetPreviewDraft: (p) => forgetPreviewDraft(p),
    restorePreviewDraft: (p, c) => restorePreviewDraft(p, c),
    touchMapKey,
    prunePreviewCache,
    previewKind,
    previewTruncated,
    rpOpenExtByName: (n) => rpOpenExtByName(n),
  });
  const {
    rpSet,
    loadPreview,
    startEditPreview,
    cancelEditPreview,
    savePreview,
    activateRpTab,
    addRpTab,
    closeRpTab,
    openPreviewTab,
    openRightPanel,
    rpOpenPanelByName,
    rpClosePanelByName,
    resetScopedPanels,
    rebaseline,
    startRpResize,
  } = rightPanelCtrl;

  // —— git 面板数据：dockCp = 「本任务改动」的基线（实时会话用消息流里的检查点；
  // 旧会话回退到影子仓库基线）。基线优先取**本会话自己的**检查点（带 Agent-Session
  // 归属），没有才用全局最新一个——同一项目多条会话来回切时互不串。
  let dockCp = null; // { id, files, additions, deletions } additions/deletions 可为 null（旧会话未知）
  let gitInfo = null; // { is_repo, git_missing, branch, head, dirty, upstream, ahead, behind, files: [{status, path}] }
  async function refreshGit() {
    try {
      const sidQ = currentSessionId ? `?session_id=${encodeURIComponent(currentSessionId)}` : '';
      gitInfo = await apiGet(`/api/git/status${sidQ}`);
    } catch (e) {
      gitInfo = null;
    }
  }
  // 缺 git（git.exe 六步发现链全空）与「工作区不是 git 仓库」是两回事，界面都要照实说
  // （没检测到 git 时不许静默变样，要连安装方法一起讲）
  $: gitMissing = !!(gitInfo && gitInfo.git_missing);
  function gitSourceLabel(s) {
    return s === 'system' ? '系统安装' : s === 'portable' ? '便携版（exe 同级）' : s === 'bundled' ? '内置运行时' : s || '未知';
  }
  const GIT_INSTALL_HINT = '装一个 Git for Windows（https://git-scm.com/downloads）后重启本软件即可恢复';

  // —— 手动提交（git 面板「未提交改动」档内联完成，不必弹窗、不必让 AI 代劳）——
  // 勾选态挂在未提交清单上：已跟踪改动默认勾，未跟踪文件（日志、构建产物等）默认不勾
  let commitMsg = '';
  let commitSel = {}; // path → 是否勾选（暂存）
  let commitBusy = false;
  let commitErr = '';
  // 清单重拉后按 path 沿用旧勾选；只有「未提交」文件参与本次 commit——
  // 累计档里已提交的文件不出现勾选框。已跟踪的未提交文件默认勾；**真仓库里未跟踪的
  // 文件默认不勾**（防日志/构建产物误入 commit）——任务档的 '?' 不能当判据，那边
  // 只代表「不在影子基线里」，文件可能其实早就在真仓库跟踪着。
  function initCommitSel(files, ov = null) {
    const dirty = new Set((ov && ov.dirty) || []);
    const untracked = new Set((ov && ov.untracked_paths) || []);
    const next = {};
    for (const f of files || []) {
      const eligible = ov ? dirty.has(f.path) : true;
      const dflt = eligible && !untracked.has(f.path);
      next[f.path] = f.path in commitSel ? commitSel[f.path] && eligible : dflt;
    }
    commitSel = next;
  }
  // Svelte 5 legacy 坑：模板里调函数不建立函数体内变量的依赖——计数必须用 $: 派生，
  // 直接调 commitSelCount() 的话勾选变了按钮文字不重算（真机实测）
  $: commitSelN = rvFiles.filter((f) => commitSel[f.path]).length;

  // —— 主题外观、壁纸、自定义 CSS 与 UI 偏好：已剥离至 web/src/lib/appearance/themeController.ts ——
  const sysDark = window.matchMedia('(prefers-color-scheme: dark)');
  let themeMode = ['dark', 'light', 'system'].includes(localStorage.getItem('theme'))
    ? localStorage.getItem('theme')
    : 'light';
  let theme = themeMode === 'system' ? (sysDark.matches ? 'dark' : 'light') : themeMode;
  let customCss = localStorage.getItem('customCss') || '';
  let editMode = localStorage.getItem('microEditMode') === '1';
  $: localStorage.setItem('microEditMode', editMode ? '1' : '0');
  let toastMsg = '';
  let toastTimer = 0;
  function toast(text) {
    toastMsg = text;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toastMsg = ''), 1600);
  }
  let microPanel = null;
  let microTweaks = (() => {
    try {
      const raw = JSON.parse(localStorage.getItem('microTweaks') || '{}');
      if (localStorage.getItem('microTweaksBgMigrated') !== '2') {
        for (const k of Object.keys(raw || {})) {
          const t = raw[k];
          if (t && typeof t === 'object') {
            delete t.bg;
            delete t.bgOpacity;
          }
        }
        try { localStorage.setItem('microTweaks', JSON.stringify(raw)); } catch (e) {}
        try { localStorage.setItem('microTweaksBgMigrated', '2'); } catch (e) {}
      }
      return raw;
    } catch (e) {
      return {};
    }
  })();

  let uiPrefsLoaded = false;
  let uiPrefsPath = '';
  let uiLanguage = (localStorage.getItem('pawchUiLang') === 'en' ? 'en' : 'zh');
  let wallpaper = localStorage.getItem('wallpaper') || '';
  let wallpaperKind = localStorage.getItem('wallpaperKind') || 'image';
  let wallpaperEnabled = localStorage.getItem('wallpaperEnabled') !== '0';
  let wallpaperOpacity = Number(localStorage.getItem('wallpaperOpacity') ?? 30);
  const rawFloatOpacity = Number(localStorage.getItem('floatOpacity') ?? 80);
  let floatOpacity = Math.max(0, Math.min(100, Number.isFinite(rawFloatOpacity) ? Math.round(rawFloatOpacity) : 80));
  let wallpaperMsg = '';
  let cssImportInput;

  const themeCtrl = createThemeController({
    sysDark,
    getState: () => ({
      themeMode,
      theme,
      customCss,
      microTweaks,
      wallpaper,
      wallpaperKind,
      wallpaperOpacity,
      floatOpacity,
      wallpaperEnabled,
      wallpaperMsg,
      uiLanguage,
      uiPrefsLoaded,
    }),
    setThemeMode: (v) => (themeMode = v),
    setTheme: (v) => (theme = v),
    setCustomCss: (v) => (customCss = v),
    setMicroTweaks: (v) => (microTweaks = v),
    setWallpaper: (v) => (wallpaper = v),
    setWallpaperKind: (v) => (wallpaperKind = v),
    setWallpaperOpacity: (v) => (wallpaperOpacity = v),
    setFloatOpacity: (v) => (floatOpacity = v),
    setWallpaperEnabledState: (v) => (wallpaperEnabled = v),
    setWallpaperMsg: (v) => (wallpaperMsg = v),
    setUiLanguageState: (v) => (uiLanguage = v),
    setUiPrefsLoaded: (v) => (uiPrefsLoaded = v),
    setUiPrefsPath: (v) => (uiPrefsPath = v),
    setSettingsMsg: (v) => (settingsMsg = v),
    apiJson,
    microCss,
    escalateCss,
    applyFrameMicro: () => applyFrameMicro(),
    unstampAll: () => unstampAll(),
    buildCssRulesPayload,
    summarizeCssRules,
    parseCssRulesText,
    confirmAsk: (msg) => confirmAsk(msg),
  });
  const {
    applyThemeMode,
    toggleTheme,
    applyUiLanguage,
    setUiLanguage,
    applyCustomCss,
    persistMicroTweaks,
    saveUiPrefs,
    loadUiPrefs,
    migrateLegacyImageWallpaper,
    setWallpaperEnabled,
    onWallpaperPick,
    clearWallpaper,
    onWallpaperVideoMeta,
    onWallpaperVideoError,
    exportCssRules,
    onImportCssRules,
  } = themeCtrl;

  $: if (typeof document !== 'undefined') { uiLanguage; applyUiLanguage(); setI18nLang(uiLanguage); }

  // —— 界面微调引擎：已剥离至 web/src/lib/micro/microEngine.js ——
  const microEngine = createMicroEngine({
    getState: () => ({ editMode, microPanel, microTweaks }),
    setMicroPanel: (v) => (microPanel = v),
    setMicroTweaks: (v) => (microTweaks = v),
    setSettingsMsg: (v) => (settingsMsg = v),
    toast,
    persistMicroTweaks,
    applyCustomCss,
  });
  const {
    microFramesBound,
    stampMicroUids,
    unstampAll,
    syncGalaxyMicroStamps,
    onMicroContext,
    openMicroPanel,
    setMicroState,
    useBgHost,
    microPreview,
    microHexInput,
    microHexBlur,
    applyMicro,
    resetMicro,
    clearAllMicro,
    cancelMicro,
    bindMicroFrames,
    applyFrameMicro,
  } = microEngine;
  $: syncGalaxyMicroStamps(galaxyOpen);

  // iframe（重）加载：编辑模式开着就补挂监听；微调规则回放到新文档（无论编辑模式开关）
  document.addEventListener(
    'load',
    (e) => {
      if (!e.target || e.target.tagName !== 'IFRAME') return;
      if (editMode) bindMicroFrames();
      setTimeout(() => applyFrameMicro(), 150);
    },
    true
  );

  // 启动时应用：微调规则 + 手动 CSS
  applyCustomCss();
  // (hmr-probe)

  // —— 对话 ——
  // 发送（027）：当前显示会话没在跑 → 直接发；正在跑 → **排队**（不发出去），
  // 气泡上出现「立即发送」按钮，点它 = 引导当前这一轮（并进去、不打断）。
  // 别的会话在跑不影响这里（每条会话各有自己的流）。
  // —— SSE 流式分发 / 发送队列 / 引导与打断 / 重附着：已剥离至 lib/chatview/streamController.ts ——
  const streamCtrl = createStreamController({
    LIVE_SID_KEY,
    getState: () => ({
      currentSessionId,
      editTarget,
      input,
      pendingAttachments,
      pendingConvs,
      pendingFiles,
      pendingAbilities,
      sessionMsgs,
      streams,
      outbox,
      guided,
      chatSeq,
      worktreeBySession,
      worktreeOptIn,
      composerConfigId,
      activeConfigId,
      composerModel,
      model,
      configs,
      baseUrl,
      composerThinkVal,
      approvalBySession,
      approvalMode,
      workspace,
      ctxWindow,
      ctxUsage,
      rpTab,
      controller,
    }),
    curKey: () => curKey(),
    setInput: (v) => (input = v),
    setRefTokens: (v) => (refTokens = v),
    setPendingAttachments: (v) => (pendingAttachments = v),
    setPendingConvs: (v) => (pendingConvs = v),
    setPendingFiles: (v) => (pendingFiles = v),
    setPendingAbilities: (v) => (pendingAbilities = v),
    setPlusMenuOpen: (v) => (plusMenuOpen = v),
    setAbilityMenuOpen: (v) => (abilityMenuOpen = v),
    setModelMenuOpen: (v) => (modelMenuOpen = v),
    setCurrentTitle: (v) => (currentTitle = v),
    setStreams: (v) => (streams = v),
    setOutbox: (v) => (outbox = v),
    setGuided: (v) => (guided = v),
    setChatSeq: (fn) => (chatSeq = fn(chatSeq)),
    setWorktreeBySession: (v) => (worktreeBySession = v),
    clearSessionWorktreeState: (sid) => clearSessionWorktreeState(sid),
    setSessionMsgs: (v) => (sessionMsgs = v),
    setUsageBySession: (fn) => (usageBySession = fn(usageBySession)),
    setCtxUsage: (v) => (ctxUsage = v),
    setApiTotals: (v) => (apiTotals = v),
    bumpTraceReload: () => (traceReload += 1),
    saveComposerEdit: () => saveComposerEdit(),
    usedConvs,
    convBlocks,
    tick,
    resetComposerHeight: () => resetComposerHeight(),
    persistComposer: (k) => persistComposer(k),
    nextId: () => nextId(),
    pushMsg: (k, msg) => pushMsg(k, msg),
    updMsgs: (k, fn) => updMsgs(k, fn),
    patchAsst: (k, id, fn) => patchAsst(k, id, fn),
    syncCur: () => syncCur(),
    pinToBottom: () => pinToBottom(),
    rekey: (from, to) => rekey(from, to),
    endTurn: (m) => endTurn(m),
    contentText,
    appendContent,
    appendThinking,
    settleThinking,
    trimParts,
    settleToolArgs,
    addToolPart,
    settleToolPart,
    attachApprovalToToolPart,
    settleApprovalOnParts,
    refreshGitPane: (imm) => refreshGitPane(imm),
    attachCpToLastUser: (k, id) => attachCpToLastUser(k, id),
    refreshDock: () => refreshDock(),
    loadArtifacts: () => loadArtifacts(),
    startCompactMarker: (k, id, t) => startCompactMarker(k, id, t),
    settleCompactMarker: (k, id, t, st) => settleCompactMarker(k, id, t, st),
    warnSlowStream: (ms, n) => warnSlowStream(ms, n),
    loadSessions: () => loadSessions(),
    clearLiveStash: () => clearLiveStash(),
    restoreQueuedOutbox: (k, items) => restoreQueuedOutbox(k, items),
    swapMsgsKeepScroll: (k, next) => swapMsgsKeepScroll(k, next),
    withRunningCompacts: (k, msgs) => withRunningCompacts(k, msgs),
    rebuildFromSession: (msgs) => rebuildFromSession(msgs),
  });
  const {
    send,
    pendingRefText,
    queueOut,
    markQueued,
    deliver,
    sendNow,
    cancelQueued,
    stop,
    ensureIdle,
    drainOutbox,
    reconcileServerQueued,
    attachLiveSession,
    wakeFromBgTask,
  } = streamCtrl;

  // —— 当前会话的异步后台任务胶囊 + 弹窗（与子代理、电脑操作同级形态）——
  const BG_TASKS_DISMISSED_KEY = 'pawchBgTasksDismissed';
  function loadBgTasksDismissed() {
    try {
      const a = JSON.parse(localStorage.getItem(BG_TASKS_DISMISSED_KEY) || '[]');
      return Array.isArray(a) ? a.filter((x) => typeof x === 'string') : [];
    } catch {
      return [];
    }
  }
  let bgTasks = [];
  let bgTasksModalOpen = false;
  let bgTasksChipHidden = [];
  let bgTasksDismissed = loadBgTasksDismissed();
  async function loadBgTasks() {
    const sid = currentSessionId || '';
    if (!sid) {
      bgTasks = [];
      return;
    }
    try {
      const r = await apiGet(`/api/bg-tasks?session=${encodeURIComponent(sid)}`);
      const next = Array.isArray(r?.tasks) ? r.tasks : [];
      const key = sid || '@new';
      if (next.some((t) => t && t.status === 'running') && bgTasksChipHidden.includes(key)) {
        bgTasksChipHidden = bgTasksChipHidden.filter((k) => k !== key);
      }
      bgTasks = next;
    } catch {}
  }
  async function killBgTask(id) {
    if (!id) return;
    try {
      await apiPost('/api/bg-tasks/kill', { id });
      await loadBgTasks();
    } catch {}
  }
  function dismissBgTask(id) {
    if (!id) return;
    if (!bgTasksDismissed.includes(id)) {
      const next = [...bgTasksDismissed, id].slice(-200);
      bgTasksDismissed = next;
      try {
        localStorage.setItem(BG_TASKS_DISMISSED_KEY, JSON.stringify(next));
      } catch {}
    }
    const key = 'bgtask:' + id;
    if (rpTabs.some((t) => t.key === key)) closeRpTab(key);
  }
  function dismissBgTasksChip() {
    const key = currentSessionId || '@new';
    if (!bgTasksChipHidden.includes(key)) {
      bgTasksChipHidden = [...bgTasksChipHidden, key];
    }
  }
  function openBgTaskTab(t) {
    if (!t || !t.id) return;
    const key = 'bgtask:' + t.id;
    if (!rpTabs.some((x) => x.key === key)) {
      rpTabs = [
        ...rpTabs,
        {
          key,
          kind: 'bgtask',
          taskId: t.id,
          title: t.label || t.id,
          snapshot: { ...t },
        },
      ];
    }
    rightPanelOpen = true;
    terminalOpen = false;
    activateRpTab(key);
  }
  $: if (currentSessionId !== undefined) {
    void loadBgTasks();
  }
  $: bgTaskPanelRows = bgTasks.filter((t) => t && !bgTasksDismissed.includes(t.id));
  $: bgTasksActive = bgTaskPanelRows.filter((t) => t && t.status === 'running');
  $: bgTasksStripVisible = bgTasksActive.length > 0 && !bgTasksChipHidden.includes(currentSessionId || '@new');
  $: bgTasksChipVisible = !bgTasksActive.length && bgTaskPanelRows.length > 0 && !bgTasksChipHidden.includes(currentSessionId || '@new');
  // —— 消息操作（回滚/编辑/删除/多选）——
  function fmtMs(ms) {
    if (ms == null) return '—';
    return ms >= 1000 ? (ms / 1000).toFixed(1) + ' 秒' : ms + ' ms';
  }
  function fmtTokUnit(n) {
    return n == null ? '—' : Number(n).toLocaleString('zh-CN') + ' token';
  }

  // 会话在跑就先停（编辑的前提：上下文要改写，继续输出没有意义），等服务端收尾

  // 服务端截断（409=服务端还在收尾，退避重试）。cp=任务起点基线 id：带上时先恢复
  // 工作区文件再截对话（回滚=文件+对话一起）。expect=目标 user 消息的内容前缀：
  // 服务端删前核对第 N 条是不是它——视图与文件序数一旦错位就「响」而不是删错段
  // （防线二；真机 2026-11-08 两次数据损失后加）
  // —— 对话消息操作控制器：已剥离至 lib/chatview/messageActionsController.ts ——
  let askUi = {};
  const msgActionsCtrl = createMessageActionsController({
    getState: () => ({
      currentSessionId,
      sessionMsgs,
      input,
      refTokens,
      pendingAttachments,
      pendingConvs,
      pendingFiles,
      pendingAbilities,
      editTarget,
      composerInputEl,
      composerComposing,
      chatPinned,
      scrollFreeze,
      chatBody,
      msgSelectMode,
      msgSelected,
      dockCp,
      askUi,
    }),
    setState: (patch) => {
      if ('input' in patch) input = patch.input;
      if ('refTokens' in patch) refTokens = patch.refTokens;
      if ('pendingAttachments' in patch) pendingAttachments = patch.pendingAttachments;
      if ('pendingConvs' in patch) pendingConvs = patch.pendingConvs;
      if ('pendingFiles' in patch) pendingFiles = patch.pendingFiles;
      if ('pendingAbilities' in patch) pendingAbilities = patch.pendingAbilities;
      if ('editTarget' in patch) editTarget = patch.editTarget;
      if ('chatPinned' in patch) chatPinned = patch.chatPinned;
      if ('scrollFreeze' in patch) scrollFreeze = patch.scrollFreeze;
      if ('scrollSpacerPx' in patch) scrollSpacerPx = patch.scrollSpacerPx;
      if ('msgSelectMode' in patch) msgSelectMode = patch.msgSelectMode;
      if ('msgSelected' in patch) msgSelected = patch.msgSelected;
      if ('askUi' in patch) askUi = patch.askUi;
    },
    setSelfCompacted: (k, at) => {
      selfCompactedKey = k;
      selfCompactedAt = at;
    },
    setSelfTruncated: (k, at) => {
      selfTruncatedKey = k;
      selfTruncatedAt = at;
    },
    curKey: () => curKey(),
    setMsgs: (k, arr) => setMsgs(k, arr),
    updMsgs: (k, fn) => updMsgs(k, fn),
    pushMsg: (k, m) => pushMsg(k, m),
    nextId: () => nextId(),
    syncCur: () => syncCur(),
    swapMsgsKeepScroll: (k, next) => swapMsgsKeepScroll(k, next),
    rebuildFromSession: (msgs) => rebuildFromSession(msgs),
    loadSessions: () => loadSessions(),
    confirmAsk: (m, okOnly) => confirmAsk(m, okOnly),
    resetComposerHeight: () => resetComposerHeight(),
    persistComposer: (k) => persistComposer(k),
    hydrateFileSizes: (paths) => hydrateFileSizes(paths),
    pendingRefText: () => pendingRefText(),
    beginScrollFreeze: (k) => beginScrollFreeze(k),
    ensureIdle: (k) => ensureIdle(k),
    deliver: (k, text, atts, extra) => deliver(k, text, atts, extra),
    contentText: (c) => contentText(c),
    refreshDock: () => refreshDock(),
    refreshGitPane: (force) => refreshGitPane(force),
  });
  const {
    truncateRequest,
    fileUserIndex,
    reloadSessionView,
    retryCompact,
    startCompactMarker,
    settleCompactMarker,
    withRunningCompacts,
    truncateViewBefore,
    attachmentsForComposer,
    beginEdit,
    restoreToComposer,
    cancelComposerEdit,
    saveComposerEdit,
    enterSelect,
    exitSelect,
    toggleSelect,
    selectRow,
    selectedDeleteTargets,
    deleteSelected,
    undoCheckpoint,
    undoFileCheckpoint,
    patchMessageApproval,
    decideApproval,
    askQs,
    askUiOf,
    setAskIdx,
    setAskItem,
    pickAskOption,
    answerAsk,
    submitAskOther,
    submitAskAll,
    nextAsk,
  } = msgActionsCtrl;

  // 生成上下文摘录的复制按钮已撤（2026-11-23）：复制改在单条消息的操作条上，
  // 多选只留批量删除。

  // reconcileServerQueued 已剥离至 lib/chatview/streamController.ts


  // —— 顶栏标题（仅对话标题；审批/备份状态在输入区与改动条上，不再重复展示）——
  // currentTitle：直接跟随当前会话（新会话首条消息即时上屏，不等标题生成）
  let currentTitle = '';
  // 注意：必须用 $: 响应式声明——模板里直接调 currentSessionTitle() 不会因 currentTitle 变化而重渲染（Svelte 5 legacy 不跨函数追踪依赖）
  $: displayTitle =
    currentTitle ||
    (sessions.find((x) => x.id === currentSessionId)?.title ?? '') ||
    '新的对话';

  // —— 多会话与工作区生命周期控制器：已剥离至 lib/session/sessionController.ts ——
  const sessionCtrl = createSessionController({
    getState: () => ({
      currentSessionId,
      currentTitle,
      sessions,
      workspace,
      sessionMsgs,
      messages,
      streams,
      outbox,
      guided,
      worktreeBySession,
      worktreeOptIn,
      termBySession,
      computerLogBySession,
      usageBySession,
      serverUsage,
      approvalBySession,
      ctxWindow,
      ctxUsage,
      rpTabs,
      expandedFlags,
      chatPinned,
      scrollFreeze,
      chatBody,
      selfTruncatedKey,
      selfTruncatedAt,
      selfCompactedKey,
      selfCompactedAt,
    }),
    curKey: () => curKey(),
    setCurrentSessionId: (v) => (currentSessionId = v),
    setCurrentTitle: (v) => (currentTitle = v),
    setProjectName: (v) => (projectName = v),
    setSessions: (v) => (sessions = v),
    setWorkspaceBorn: (v) => (workspaceBorn = v),
    setSessionMsgs: (v) => (sessionMsgs = v),
    setMessages: (v) => (messages = v),
    setStreams: (v) => (streams = v),
    setStreaming: (v) => (streaming = v),
    setController: (v) => (controller = v),
    setOutbox: (v) => (outbox = v),
    setGuided: (v) => (guided = v),
    setWorktreeBySession: (v) => (worktreeBySession = v),
    setWorktreeOptIn: (v) => (worktreeOptIn = v),
    setTermBySession: (v) => (termBySession = v),
    setComputerLogBySession: (v) => (computerLogBySession = v),
    saveComputerLogs: () => saveComputerLogs(),
    setUsageBySession: (v) => (usageBySession = v),
    setServerUsage: (v) => (serverUsage = v),
    setApprovalBySession: (v) => (approvalBySession = v),
    setApprovalMode: (v) => (approvalMode = v),
    setCtxUsage: (v) => (ctxUsage = v),
    setApiTotals: (v) => (apiTotals = v),
    setDockCp: (v) => (dockCp = v),
    setStartupError: (v) => (startupError = v),
    setExpandedFlags: (v) => (expandedFlags = v),
    setSettingsOpen: (v) => (settingsOpen = v),
    setSubagentPanelOpen: (v) => (subagentPanelOpen = v),
    setRpTabs: (v) => (rpTabs = v),
    setEditTarget: (v) => (editTarget = v),
    setSessMenuId: (v) => (sessMenuId = v),
    setChatSeq: (fn) => (chatSeq = fn(chatSeq)),
    setChatPinned: (v) => (chatPinned = v),
    setScrollFreeze: (v) => (scrollFreeze = v),
    setScrollSpacerPx: (v) => (scrollSpacerPx = v),
    setSelfTruncated: (k, at) => {
      selfTruncatedKey = k;
      selfTruncatedAt = at;
    },
    persistComposer: (k) => persistComposer(k),
    restoreComposer: (k) => restoreComposer(k),
    composerMap: () => composerMap(),
    composerWrite: (m) => composerWrite(m),
    syncCur: () => syncCur(),
    loadSettings: () => loadSettings(),
    refreshDock: () => refreshDock(),
    resetScopedPanels: (clearPreviewCache) => resetScopedPanels(clearPreviewCache),
    normPath: (p) => normPath(p),
    isLegacySession: (s) => isLegacySession(s),
    confirmAsk: (m, okOnly) => confirmAsk(m, okOnly),
    swapMsgsKeepScroll: (k, next) => swapMsgsKeepScroll(k, next),
    withRunningCompacts: (k, msgs) => withRunningCompacts(k, msgs),
    readLiveStash: (id) => readLiveStash(id),
    clearLiveStash: () => clearLiveStash(),
    attachLiveSession: (id) => attachLiveSession(id),
    reconcileServerQueued: (id) => reconcileServerQueued(id),
    restoreQueuedOutbox: (id, items) => restoreQueuedOutbox(id, items),
    drainOutbox: (id) => drainOutbox(id),
    fileUserIndex: (k, m) => fileUserIndex(k, m),
    reloadSessionView: (k) => reloadSessionView(k),
    beginScrollFreeze: (k) => beginScrollFreeze(k),
    ensureIdle: (k) => ensureIdle(k),
    truncateRequest: (k, ui, kind, cp, sum) => truncateRequest(k, ui, kind, cp, sum),
    tick,
    truncateViewBefore: (k, id) => truncateViewBefore(k, id),
    restoreToComposer: (m) => restoreToComposer(m),
    pushMsg: (k, msg) => pushMsg(k, msg),
    nextId: () => nextId(),
    contentText,
    splitConvBlocks,
    splitRefLine,
    partsFromStoredMessage,
    attachToolPreview,
    mergeAssistantRun,
  });
  const {
    resetSessionScopedUi,
    setCurSession,
    usageFromServer,
    restoreUsage,
    rebuildFromSession,
    rekey,
    loadSessions,
    refreshSessionsAndDropStale,
    loadSession,
    startNewSession,
    deleteSession,
    settleCurrentSessionAfterListChange,
    forkSession,
    rollbackMsg,
    forkMsg,
    applyWorkspace,
    openScheduleSession,
  } = sessionCtrl;

  // 侧栏「运行中」轮询：服务端在跑的会话 id（含别的窗口 / 页面重载后本页没流的那些）。
  // 3 秒一次、只读注册表 keys，开销可忽略；页面隐藏时不拉。
  async function refreshRunning() {
    try {
      const r = await apiGet('/api/running');
      const next = {};
      for (const id of r.running || []) if (id) next[id] = true;
      serverRunning = next;
      // 刷新/重开后本页没有流，但服务端还在跑：当前会话也要算「运行中」——
      // 停止按钮和「发送=排队」才和真实状态一致（刷新豁免后任务继续跑，
      // 界面却显示空闲，2026-11-07 实锤）。没有 controller 也照样能停：
      // stop() 走 /cancel 会话级停止。
      const k = curKey();
      const live = !!streams[k] || !!next[k];
      if (live !== streaming) {
        streaming = live;
        controller = streams[k] ? streams[k].controller : null;
      }
    } catch {
      /* 服务没起/断网：保持上次状态，下一跳再试 */
    }
  }

  // openScheduleSession / usageFromServer / restoreUsage 已剥离至 lib/session/sessionController.ts

  // attachLiveSession 已剥离至 lib/chatview/streamController.ts

  // loadSession / startNewSession / deleteSession 已剥离至 lib/session/sessionController.ts

  // —— DSH 式侧边栏（项目=工作区；置顶/归档/分叉/搜索/批量管理/视图切换）——
  let workspaceAliases = {}; // 工作区路径 → 项目显示名（重命名项目）
  let sidebarView = localStorage.getItem('sidebarView') === 'list' ? 'list' : 'workspace'; // 按工作区 | 单列表
  let expandedFlags = { __ungrouped__: true, ...(JSON.parse(localStorage.getItem('projExpanded') || '{}') || {}) }; // path → 展开？
  let projectOrder = (() => {
    try {
      const arr = JSON.parse(localStorage.getItem('projectOrder') || '[]');
      return Array.isArray(arr) ? arr.filter((x) => typeof x === 'string') : [];
    } catch {
      return [];
    }
  })();
  let showAllFlags = {}; // path → 展开全部会话（默认每项目先显 5 条）
  let searchQuery = '';
  let manageMode = false;
  let checkedIds = [];
  let sidebarCollapsed = false;
  let resizing = false;

  // 终端面板高度（上缘拖拽可调，120–560，持久化）
  let termH = Number(localStorage.getItem('termH')) || 260;
  let termResizing = false;
  function startTermResize(e) {
    if (e.button !== 0) return;
    e.preventDefault();
    termResizing = true;
    const handle = e.currentTarget;
    try {
      handle.setPointerCapture(e.pointerId);
    } catch (err) {
      /* 捕获失败退回冒泡，不阻断 */
    }
    document.body.style.cursor = 'row-resize';
    document.body.style.userSelect = 'none';
    const move = (ev) => {
      termH = Math.min(560, Math.max(120, Math.round(window.innerHeight - ev.clientY)));
    };
    const up = () => {
      termResizing = false;
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      localStorage.setItem('termH', String(termH));
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }
  let sessMenuId = null; // 打开了操作菜单的会话 id
  let projMenuPath = null; // 打开了操作菜单的项目 path
  let sideMenuOpen = false; // 工具条合并菜单（两个视图 + 会话管理）
  let renameModal = null; // { kind: 'session'|'project', target, value }
  // 通用确认弹窗：桌面壳（Tauri WebView2）不实现 window.confirm/alert（静默无操作），
  // 全部确认/提示走应用内弹窗。{ text, okOnly, resolve }。
  let confirmModal = null;
  function confirmAsk(text, okOnly = false) {
    return new Promise((resolve) => {
      confirmModal = { text, okOnly, resolve };
    });
  }
  // 当前工作区变化时确保该工作区展开，但不自动收起其他工作区
  let lastExpandedWs = workspace;
  $: if (workspace && workspace !== lastExpandedWs) {
    lastExpandedWs = workspace;
    expandedFlags = { ...expandedFlags, [workspace]: true };
    localStorage.setItem('projExpanded', JSON.stringify(expandedFlags));
  }

  // 项目列表顺序独立于当前会话/工作区，按用户自定义 projectOrder 排列（新增项目追加末尾）
  $: projectList = (() => {
    const byKey = new Map();
    const activeKey = workspace ? normPath(workspace).toLowerCase() : '';
    const addWs = (p) => {
      if (!p) return;
      const k = normPath(p).toLowerCase();
      if (!byKey.has(k)) byKey.set(k, { path: p, active: k === activeKey });
    };
    addWs(workspace);
    for (const w of recentWorkspaces) addWs(w);

    const ordered = [];
    const used = new Set();
    for (const saved of projectOrder) {
      const k = normPath(saved).toLowerCase();
      const hit = byKey.get(k);
      if (hit && !used.has(k)) {
        ordered.push(hit);
        used.add(k);
      }
    }
    for (const [k, item] of byKey) {
      if (!used.has(k)) {
        ordered.push(item);
        used.add(k);
      }
    }
    const fullOrder = [...projectOrder];
    const seen = new Set(fullOrder.map((p) => normPath(p).toLowerCase()));
    for (const item of ordered) {
      const k = normPath(item.path).toLowerCase();
      if (!seen.has(k)) {
        seen.add(k);
        fullOrder.push(item.path);
      }
    }
    const sameOrder =
      fullOrder.length === projectOrder.length &&
      fullOrder.every((p, idx) => normPath(p).toLowerCase() === normPath(projectOrder[idx]).toLowerCase());
    if (!sameOrder && fullOrder.length > 0) {
      queueMicrotask(() => {
        projectOrder = fullOrder;
        localStorage.setItem('projectOrder', JSON.stringify(fullOrder));
      });
    }
    return ordered.map((p) => ({
      ...p,
      name: workspaceAliases[p.path] || p.path.split(/[\\/]/).filter(Boolean).pop() || p.path,
    }));
  })();

  function reorderProjects({ from, to, pos }) {
    const paths = projectList.map((p) => p.path);
    const fi = paths.indexOf(from);
    const ti = paths.indexOf(to);
    if (fi < 0 || ti < 0 || fi === ti) return;
    const next = [...paths];
    const [moved] = next.splice(fi, 1);
    let insertAt = next.indexOf(to);
    if (insertAt < 0) return;
    if (pos === 'after') insertAt += 1;
    next.splice(insertAt, 0, moved);
    projectOrder = next;
    localStorage.setItem('projectOrder', JSON.stringify(projectOrder));
  }

  $: searchQ = searchQuery.trim().toLowerCase();
  $: visibleSessions = sessions;

  const workspaceProjectsCtrl = createWorkspaceProjectsController({
    getState: () => ({
      workspace,
      workspaceBorn,
      searchQ,
      expandedFlags,
      checkedIds,
      currentSessionId,
      sidebarView,
      flatSessions,
      displayRows,
      legacySessions,
      foldersBusy,
      renameModal,
    }),
    setState: (patch) => {
      if ('expandedFlags' in patch) expandedFlags = patch.expandedFlags;
      if ('sideMenuOpen' in patch) sideMenuOpen = patch.sideMenuOpen;
      if ('manageMode' in patch) manageMode = patch.manageMode;
      if ('checkedIds' in patch) checkedIds = patch.checkedIds;
      if ('sidebarView' in patch) sidebarView = patch.sidebarView;
      if ('foldersBusy' in patch) foldersBusy = patch.foldersBusy;
      if ('foldersMsg' in patch) foldersMsg = patch.foldersMsg;
      if ('projMenuPath' in patch) projMenuPath = patch.projMenuPath;
      if ('sessMenuId' in patch) sessMenuId = patch.sessMenuId;
      if ('renameModal' in patch) renameModal = patch.renameModal;
      if ('currentTitle' in patch) currentTitle = patch.currentTitle;
    },
    normPath,
    applyWorkspace: (p, opts) => applyWorkspace(p, opts),
    startNewSession: (ws) => startNewSession(ws),
    confirmAsk: (msg, okOnly) => confirmAsk(msg, okOnly),
    loadSessions: () => loadSessions(),
    loadSettings: () => loadSettings(),
    settleCurrentSessionAfterListChange: () => settleCurrentSessionAfterListChange(),
  });
  const {
    isLegacySession,
    toggleProjectRow,
    switchProject,
    newSessionInProject,
    enterManage,
    exitManage,
    toggleChecked,
    manageVisibleIds,
    batchDelete,
    pickView,
    addProject,
    addWorkspaceFolder,
    removeWorkspaceFolder,
    removeProject,
    togglePin,
    deleteSessionRow,
    clearLegacySessions,
    submitRename,
  } = workspaceProjectsCtrl;

  // 分组：会话按创建时工作区归项目；无工作区记录的旧会话进「未分组」
  $: sessionsByProject = (() => {
    const map = {};
    for (const s of visibleSessions) {
      if (searchQ && !(s.title || '').toLowerCase().includes(searchQ)) continue;
      if (isLegacySession(s)) continue; // 同名文件夹的历史会话单独一组
      const hit = projectList.find((p) => normPath(p.path).toLowerCase() === normPath(s.workspace).toLowerCase());
      const k = hit ? hit.path : '__ungrouped__';
      (map[k] = map[k] || []).push(s);
    }
    return map;
  })();

  $: ungroupedSessions = sessionsByProject['__ungrouped__'] || [];
  $: legacySessions = visibleSessions.filter(
    (s) => isLegacySession(s) && (!searchQ || (s.title || '').toLowerCase().includes(searchQ)),
  );

  // 单列表视图：全部会话平铺（后端已按置顶→更新时间排序）
  $: flatSessions = visibleSessions.filter((s) => !searchQ || (s.title || '').toLowerCase().includes(searchQ));

  // 渲染行序列：单列表=纯会话流；工作区视图=项目行+缩进会话行+「展开其余」行
  $: displayRows = (() => {
    const rows = [];
    if (sidebarView === 'list') {
      for (const s of flatSessions) rows.push({ type: 'conv', s });
      if (!rows.length) rows.push({ type: 'empty' });
      return rows;
    }
    const pushGroup = (path, name, active, items) => {
      // 项目行也带一个转圈：正在跑的会话可能属于别的项目（侧栏只展开当前项目），
      // 不标在项目上就完全看不见它还在跑（2026-11-05 实测「切走就以为结束了」）
      rows.push({ type: 'proj', path, name, active, count: items.length, running: items.some((s) => runningIds.has(s.id)) });
      const expanded = !!searchQ || !!expandedFlags[path];
      if (!expanded) return;
      for (const s of items) rows.push({ type: 'conv', s });
    };
    for (const p of projectList) pushGroup(p.path, p.name, p.active, sessionsByProject[p.path] || []);
    if (ungroupedSessions.length) pushGroup('__ungrouped__', '未分组', false, ungroupedSessions);
    // 同名文件夹的历史会话：单独一组、默认收起——空文件夹不该一打开就冒出一排旧对话
    if (legacySessions.length) pushGroup('__legacy__', '历史会话（同名文件夹）', false, legacySessions);
    if (!rows.length) rows.push({ type: 'empty' });
    return rows;
  })();

  $: manageTotal =
    sidebarView === 'list' ? flatSessions.length : displayRows.filter((r) => r.type === 'conv').length;

  // undoCheckpoint / undoFileCheckpoint / decideApproval / ask* 已剥离至 lib/chatview/messageActionsController.ts

  // 待审批的执行询问：浮在输入框上方，不占对话流；
  // 决定后记录由 attachApprovalToToolPart 挂回时间线的工具卡
  $: pendingApprovals = (messages || [])
    .filter((m) => m.approval && m.approval.decided === null)
    .map((m) => m.approval);

  // —— 阻塞式提问（ask 工具，ZCode AskUserQuestion 同款）——
  // 与审批共用输入框上方的 dock 槽位、同一套「挂消息上 + 派生过滤」的数据流；
  // 区别：审批是权限闸（允许/拒绝），提问是方案决策（选项/Other/跳过），后端 /api/ask。
  $: pendingQuestions = (messages || [])
    .filter((m) => m.question && m.question.answered === null)
    .map((m) => m.question);

  // askQs / askUiOf / setAskIdx / setAskItem / pickAskOption / answerAsk / submitAskOther / submitAskAll / nextAsk 已剥离至 lib/chatview/messageActionsController.ts

  // —— 主题系统与壁纸副作用（控制器主体已迁至 lib/appearance/themeController.ts）——
  sysDark.addEventListener('change', () => {
    if (themeMode === 'system') applyThemeMode('system');
  });
  applyThemeMode(themeMode);

  let selStyle = 'hl';
  function applySelStyle() {
    selStyle = 'hl';
    localStorage.setItem('selStyle', selStyle);
    document.documentElement.dataset.sel = selStyle;
  }
  applySelStyle();

  $: document.body.classList.toggle('has-wallpaper', !!wallpaper && wallpaperEnabled);
  $: {
    document.body.classList.toggle('micro-edit-mode', editMode);
    if (!editMode) {
      microPanel = null;
      for (const doc of microFramesBound) {
        try {
          const hs = doc.getElementById('pawch-micro-hover');
          if (hs) hs.remove();
        } catch (e) {}
      }
    } else bindMicroFrames();
  }
  let lastWallpaperOpacity = wallpaperOpacity;
  $: {
    localStorage.setItem('wallpaperOpacity', String(wallpaperOpacity));
    if (uiPrefsLoaded && wallpaperOpacity !== lastWallpaperOpacity) {
      lastWallpaperOpacity = wallpaperOpacity;
      saveUiPrefs();
    } else if (!uiPrefsLoaded) {
      lastWallpaperOpacity = wallpaperOpacity;
    }
  }
  let lastFloatOpacity = floatOpacity;
  $: {
    const clampedFloat = Math.max(0, Math.min(100, Number.isFinite(Number(floatOpacity)) ? Math.round(Number(floatOpacity)) : 80));
    document.documentElement.style.setProperty('--float-opacity', `${clampedFloat}%`);
    localStorage.setItem('floatOpacity', String(clampedFloat));
    if (uiPrefsLoaded && clampedFloat !== lastFloatOpacity) {
      lastFloatOpacity = clampedFloat;
      saveUiPrefs();
    } else if (!uiPrefsLoaded) {
      lastFloatOpacity = clampedFloat;
    }
  }

  // —— 设置分区（左侧导航）——
  // 'params' 页签已并入「模型配置」；旧 localStorage 值回退到 model
  // 2026-12-05：新增顶层「通用」（断线取消/调整自身界面和设置/电脑操作），摆第一位。
  let settingsTab = ['general', 'appearance', 'model', 'roles', 'tools', 'memory', 'skills', 'mcp', 'ext', 'schedule', 'data', 'about'].includes(localStorage.getItem('settingsTab'))
    ? localStorage.getItem('settingsTab')
    : 'model';
  let settingsNavEl;
  let navGliderY = 0;
  let navGliderShow = false;
  let navGliderReady = false;
  let navGliderDragging = false;
  function syncSettingsGlider() {
    if (navGliderDragging) return;
    if (!settingsOpen || !settingsNavEl) {
      navGliderShow = false;
      navGliderReady = false;
      return;
    }
    const act = settingsNavEl.querySelector('button.active');
    if (!act) {
      navGliderShow = false;
      return;
    }
    navGliderY = act.offsetTop + (act.offsetHeight - 16) / 2;
    navGliderShow = true;
    if (!navGliderReady) requestAnimationFrame(() => (navGliderReady = true));
  }
  function onNavGliderDown(e) {
    if (e.button !== 0 || !settingsNavEl) return;
    const btns = Array.from(settingsNavEl.querySelectorAll('button')).filter((el) => el.offsetParent !== null);
    if (btns.length < 2) return;
    e.preventDefault();
    e.stopPropagation();
    navGliderDragging = true;
    const target = e.currentTarget;
    try { target.setPointerCapture(e.pointerId); } catch {}
    const startY = navGliderY;
    const startClientY = e.clientY;
    const ys = btns.map((el) => el.offsetTop + (el.offsetHeight - 16) / 2);
    const minY = Math.min(...ys);
    const maxY = Math.max(...ys);

    const onMove = (ev) => {
      navGliderY = Math.min(maxY, Math.max(minY, startY + (ev.clientY - startClientY)));
    };
    const onUp = (ev) => {
      target.removeEventListener('pointermove', onMove);
      target.removeEventListener('pointerup', onUp);
      target.removeEventListener('pointercancel', onUp);
      try { target.releasePointerCapture(ev.pointerId); } catch {}
      navGliderDragging = false;
      const barCenter = navGliderY + 8;
      let nearest = null;
      let bestDist = Infinity;
      for (const el of btns) {
        const dist = Math.abs(el.offsetTop + el.offsetHeight / 2 - barCenter);
        if (dist < bestDist) {
          bestDist = dist;
          nearest = el;
        }
      }
      if (nearest && !nearest.classList.contains('active')) {
        navGliderY = nearest.offsetTop + (nearest.offsetHeight - 16) / 2;
        nearest.click();
      } else {
        syncSettingsGlider();
      }
    };
    target.addEventListener('pointermove', onMove);
    target.addEventListener('pointerup', onUp);
    target.addEventListener('pointercancel', onUp);
  }
  $: if (settingsOpen && settingsTab) tick().then(syncSettingsGlider);
  $: if (!settingsOpen) { navGliderShow = false; navGliderReady = false; }

  function pickSettingsTab(t) {
    settingsTab = t;
    localStorage.setItem('settingsTab', t);
    if (t === 'tools') loadTools();
    if (t === 'mcp' || t === 'plugins') loadMcp();
    if (t === 'skills') loadSkills();
    if (t === 'ext') { loadGitRuntime(); loadExt(); loadSandboxInfo(); loadAndroidRuntime(); }
  }
  // 通用页三项：直接写 features（断线取消/调整自身界面和设置/电脑操作）
  function setGeneralFeature(key, value) {
    features = { ...features, [key]: value };
    autoSave({ features }, 0);
  }

  // 内置功能开关（插件页功能行）：写 settings.features，联动收起受影响的入口
  function toggleFeature(k) {
    features = { ...features, [k]: !features[k] };
    autoSave({ features }, 0);
    if (k === 'css_tool' && !features.css_tool && editMode) editMode = false;
    if (k === 'galaxy' && !features.galaxy && galaxyOpen) galaxyOpen = false;
  }

  // 同上：技能/MCP/插件分区的数据原先只在 pickSettingsTab 的点击里拉，页签从 localStorage
  // 恢复时（上次停在「技能」再开机）打开设置看到的是空列表，点一下页签才有——照记忆分区补齐。
  $: if (settingsOpen && settingsTab === 'tools') loadTools();
  $: if (settingsOpen && settingsTab === 'skills') loadSkills();
  $: if (settingsOpen && settingsTab === 'mcp') loadMcp();
  $: if (settingsOpen && settingsTab === 'ext') {
    loadGitRuntime();
    loadSandboxInfo();
    loadAndroidRuntime();
  }

  // 操作/删除类提示只在本页停留期间有效：下次进入该页（切页签或重开设置）就清掉，
  // 不许旧通知挂在页首过夜（技能/MCP/定时/数据页同理）
  $: if (settingsOpen && settingsTab === 'ext') extMsg = '';
  $: if (settingsOpen || settingsTab) settingsMsg = '';


  // —— 技能 / MCP / 运行时 / 插件清单控制器：已剥离至 lib/plugins/capabilitiesController.ts ——
  let skillsData = [];
  let skillsRoots = [];
  let skillsLoading = false;
  let toolsBuiltin = [];
  let toolsExternal = [];
  let toolsLoading = false;
  async function loadTools() {
    toolsLoading = true;
    try {
      const r = await apiGet('/api/tools');
      if (r && r.ok) {
        toolsBuiltin = r.builtin || [];
        toolsExternal = r.external || [];
      }
    } catch {}
    toolsLoading = false;
  }
  async function toggleTool(name, enabled) {
    try {
      const r = await apiPost('/api/tools/toggle', { name, enabled });
      if (r && r.ok) {
        toolsBuiltin = r.builtin || [];
        toolsExternal = r.external || [];
        if (name === 'computer') features = { ...features, computer: enabled };
      }
    } catch {}
  }
  let mcpServers = [];
  let mcpSettingsPath = '';
  let wasmPlugins = [];
  let mcpLoading = false;
  let gitRuntime = null;
  let sandboxProbe = null;
  let sandboxProbeBusy = false;
  let appVersion = null;
  let androidRuntime = null;
  let androidProbing = false;
  let sandboxInfo = null;
  let extList = [];
  let extInfo = { builtin_dir: '', user_dir: '', app_dir: '', workspace_dir: '' };
  let extOpen = false;
  let extReloadSeq = 0;
  let extCurrent = null;
  let extMsg = '';

  const capabilitiesCtrl = createCapabilitiesController({
    getState: () => ({
      androidProbing,
      enabledExts,
    }),
    setState: (patch) => {
      if ('skillsData' in patch) skillsData = patch.skillsData;
      if ('skillsRoots' in patch) skillsRoots = patch.skillsRoots;
      if ('skillsLoading' in patch) skillsLoading = patch.skillsLoading;
      if ('mcpServers' in patch) mcpServers = patch.mcpServers;
      if ('mcpSettingsPath' in patch) mcpSettingsPath = patch.mcpSettingsPath;
      if ('wasmPlugins' in patch) wasmPlugins = patch.wasmPlugins;
      if ('mcpLoading' in patch) mcpLoading = patch.mcpLoading;
      if ('gitRuntime' in patch) gitRuntime = patch.gitRuntime;
      if ('sandboxProbe' in patch) sandboxProbe = patch.sandboxProbe;
      if ('sandboxProbeBusy' in patch) sandboxProbeBusy = patch.sandboxProbeBusy;
      if ('appVersion' in patch) appVersion = patch.appVersion;
      if ('androidRuntime' in patch) androidRuntime = patch.androidRuntime;
      if ('androidProbing' in patch) androidProbing = patch.androidProbing;
      if ('sandboxInfo' in patch) sandboxInfo = patch.sandboxInfo;
      if ('extList' in patch) extList = patch.extList;
      if ('extInfo' in patch) extInfo = patch.extInfo;
      if ('extMsg' in patch) extMsg = patch.extMsg;
      if ('settingsMsg' in patch) settingsMsg = patch.settingsMsg;
    },
    confirmAsk: (m, okOnly) => confirmAsk(m, okOnly),
    syncHostExtInstalls: () => syncHostExtInstalls(),
    openExt: (e) => openExt(e),
  });
  const {
    loadSkills,
    loadVersion,
    runSandboxProbe,
    loadGitRuntime,
    loadAndroidRuntime,
    loadSandboxInfo,
    loadMcp,
    mcpAction,
    extIcon,
    menuExtIcon,
    rpTabIcon,
    loadExt,
    rpOpenExtByName,
  } = capabilitiesCtrl;
  // rpOpenPanelByName / rpClosePanelByName 已剥离至 lib/panel/rightPanelController.ts

  // —— UI_OPS 注册表（2026-10-03 重构轮）：界面动作的自描述清单，服务两条入口 ——
  // 原先是 SSE 里逐 kind 的 if/else 长链 + 插件桥逐 method 的 switch，两套手写分支，
  // 各自独立长（阶段1 收了 SSE 侧，阶段4 把桥侧也并进来）。现在一张表按通道取形：
  // · SSE 事件（后端 fire_event 推来）：{ kind, title, risk, internal?, args, run(m) }
  //   —— m 是整条事件对象；
  // · 插件桥（扩展 iframe postMessage 调用）：{ bridge: true, perm?, title, run(ctx) }
  //   —— ctx = { params, from, ext, perms, reply, get }，run 负责恰好 reply 一次；
  //   perm = manifest 权限名，省略 = 只读信息类不占权限白名单（与旧 switch 口径一致）。
  // ① 新增界面/桥能力 = 本表加一行（run 闭包里调既有函数），不再改后端白名单/长分支；
  // ② 表可序列化（剥掉 run、滤掉 internal 与 bridge）成 ops 清单随 /api/ui/state 上报给
  //    后端，模型可读「界面能干什么、参数什么形状」——桥方法是插件私货，不上报；
  // ③ 破坏类（delete_session/undo_checkpoint）risk 标 destructive：后端 denylist 永不
  //    收进通用 fire_event，必须走具名方法保分级——前端清单说了不算（见 tools/ui.rs）。
  // risk 口径：safe=无持久破坏面（纯界面态）；normal=有持久副作用但可逆/常规；
  // destructive=不可逆，任何档位必问。settings_changed 是后端→前端内部同步，标 internal。
  // —— UI_OPS 与子代理流补丁：已剥离至 lib/plugins/uiOps.ts + lib/plugins/subagentOps.ts ——
  const UI_OPS = createUiOps({
    RP_BUILTIN,
    getState: () => ({
      browserOn,
      terminalOpen,
      customCss,
      flatSessions,
      sessions,
      currentSessionId,
      currentTitle,
      displayTitle,
      dockCp,
      serverUsage,
      streams,
      usageBySession,
      ctxWindow,
      ctxUsage,
      apiTotals,
      sessionMsgs,
      messages,
      workspace,
      input,
      composerInputEl,
      features,
      roles,
      configs,
      gitRuntime,
      sandboxInfo,
      sandboxProbe,
      computerLogBySession,
    }),
    setRightPanelOpen: (v) => (rightPanelOpen = v),
    setSidebarCollapsed: (v) => (sidebarCollapsed = v),
    setTerminalOpen,
    openRightPanel,
    setSettingsOpen: (v) => (settingsOpen = v),
    setSettingsTab: (v) => (settingsTab = v),
    applyThemeMode,
    setWallpaper: (v) => (wallpaper = v),
    setWallpaperKind: (v) => (wallpaperKind = v),
    saveUiPrefs,
    migrateLegacyImageWallpaper,
    rpOpenPanelByName,
    rpClosePanelByName,
    addRpTab,
    closeRpTab,
    openPreviewTab,
    setGalaxyOpen: (v) => (galaxyOpen = v),
    setCustomCss: (v) => (customCss = v),
    applyCustomCss,
    startNewSession,
    loadSession,
    setCurrentTitle: (v) => (currentTitle = v),
    loadSessions,
    forkSession,
    undoCheckpoint,
    loadExt,
    loadSettings,
    loadTools,
    loadSkills,
    loadMcp,
    loadBgTasks,
    wakeFromBgTask,
    usageFromServer,
    setServerUsage: (v) => (serverUsage = v),
    setUsageBySession: (v) => (usageBySession = v),
    setCtxUsage: (v) => (ctxUsage = v),
    setApiTotals: (v) => (apiTotals = v),
    curKey,
    pushMsg,
    startCompactMarker,
    settleCompactMarker,
    refreshSessionsAndDropStale,
    extInitPayload: (ext) => extInitPayload(ext),
    filesTouchedInMessages,
    setInput: (v) => (input = v),
    normPath,
    applyWorkspace,
    tick,
    resetComposerHeight: () => resetComposerHeight(),
    nextId,
    confirmAsk: (msg) => confirmAsk(msg),
    putClipboard,
    configLabel,
    toggleFeature,
    autoSave,
    loadGitRuntime,
    loadSandboxInfo,
    runSandboxProbe,
    setComputerLogBySession: (v) => (computerLogBySession = v),
    saveComputerLogs: () => saveComputerLogs(),
    subagentUpsert: (m, st) => subagentUpsert(m, st),
    subagentStreamInit: (c, t) => subagentStreamInit(c, t),
    subagentStreamPatch: (c, fn) => subagentStreamPatch(c, fn),
    subagentStreamSettle: (c) => subagentStreamSettle(c),
    appendThinking,
    appendContent,
    settleThinking,
    addToolPart,
    settleToolArgs,
    settleToolPart,
    trimParts,
  });

  // —— 子代理与电脑操作 UI 控制器：已剥离至 lib/plugins/subagentComputerController.ts ——
  let subagentLive = {};
  let subagentPanelOpen = false;
  let subagentHistory = [];
  let subagentChipHidden = [];
  let subagentDismissed = [];
  let subagentStreamMsgs = {};
  let computerLogBySession = {};
  let computerPanelOpen = false;
  let computerOpenShots = {};

  const subagentComputerCtrl = createSubagentComputerController({
    getState: () => ({
      currentSessionId,
      subagentLive,
      subagentChipHidden,
      subagentDismissed,
      subagentStreamMsgs,
      rpTabs,
      computerLogBySession,
      computerOpenShots,
    }),
    setState: (patch) => {
      if ('subagentLive' in patch) subagentLive = patch.subagentLive;
      if ('subagentPanelOpen' in patch) subagentPanelOpen = patch.subagentPanelOpen;
      if ('subagentHistory' in patch) subagentHistory = patch.subagentHistory;
      if ('subagentChipHidden' in patch) subagentChipHidden = patch.subagentChipHidden;
      if ('subagentDismissed' in patch) subagentDismissed = patch.subagentDismissed;
      if ('subagentStreamMsgs' in patch) subagentStreamMsgs = patch.subagentStreamMsgs;
      if ('rpTabs' in patch) rpTabs = patch.rpTabs;
      if ('rightPanelOpen' in patch) rightPanelOpen = patch.rightPanelOpen;
      if ('computerLogBySession' in patch) computerLogBySession = patch.computerLogBySession;
      if ('computerPanelOpen' in patch) computerPanelOpen = patch.computerPanelOpen;
      if ('computerOpenShots' in patch) computerOpenShots = patch.computerOpenShots;
    },
    closeRpTab: (k) => closeRpTab(k),
    setTerminalOpen: (v) => setTerminalOpen(v),
    activateRpTab: (k) => activateRpTab(k),
  });
  const {
    loadSubagentChipHidden,
    saveSubagentChipHidden,
    dismissSubagentChip,
    loadSubagentDismissed,
    dismissSubagentDispatch,
    revealSubagentChip,
    subagentStreamInit,
    subagentStreamPatch,
    subagentStreamSettle,
    fmtSubagentTime,
    subagentUpsert,
    openSubagentTab,
    loadSubagentHistory,
    openSubagentPanel,
    cancelSubagent,
    subagentStatusText,
    loadComputerLogs,
    saveComputerLogs,
    shotPathOf,
    toggleComputerShot,
    dismissComputerHint,
    openComputerPanel,
    closeComputerPanel,
  } = subagentComputerCtrl;
  subagentChipHidden = loadSubagentChipHidden();
  subagentDismissed = loadSubagentDismissed();
  computerLogBySession = loadComputerLogs();

  $: subagentSessionLive = Object.values(subagentLive).filter((d) => d.parent && d.parent === currentSessionId);
  $: subagentPanelRows = (() => {
    const liveIds = new Set(subagentSessionLive.map((d) => d.dispatch));
    const hist = (subagentHistory || []).filter((d) => d.parent === currentSessionId && !liveIds.has(d.dispatch));
    return [...subagentSessionLive, ...hist].filter((d) => !subagentDismissed.includes(d.dispatch));
  })();
  $: subagentActive = subagentSessionLive.filter((d) => d.status === 'queued' || d.status === 'running');
  $: subagentStripVisible = subagentActive.length > 0 && !subagentChipHidden.includes(currentSessionId || '@new');
  $: subagentChipVisible =
    !subagentActive.length &&
    subagentPanelRows.length > 0 &&
    !subagentChipHidden.includes(currentSessionId || '@new');

  $: computerHint = (computerLogBySession[currentSessionId || '@new'] || [])[0] || '';
  $: computerLog = computerLogBySession[currentSessionId || '@new'] || [];

  // 可序列化的 ops 清单（剥掉 run 函数）——随 /api/ui/state 上报给后端读。
  // 这就是「界面自报家门」：模型问「你能干什么」有清单可查，不用开发者替界面写死。
  // 桥条目（bridge: true）是插件私货不在此列——agent 的 ui 通道与插件通道各走各的。
  function uiOpsManifest() {    return Object.values(UI_OPS)
      .filter((o) => !o.internal && !o.bridge)
      .map((o) => ({ kind: o.kind, title: o.title, risk: o.risk, args: o.args }));
  }

  // 界面状态上报（agent 的 ui state 读它；open/close 识别 no-op）：边栏/终端/主题/设置弹窗
  // 一变就报——reactive 覆盖所有变更源（顶栏手点、恢复钮、agent 事件），多窗口后上报者覆盖前上报者
  let uiStateSeq = 0;
  async function reportUiState() {
    const seq = ++uiStateSeq;
    try {
      await fetch('/api/ui/state', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          sidebars: { left: !sidebarCollapsed, right: rightPanelOpen },
          terminal_open: terminalOpen,
          settings_open: settingsOpen,
          theme: themeMode,
          // 解析后的实际主题（dark/light）：壳 child webview 的画布底色跟它走
          // （system 模式服务端解不了 OS 深浅色，必须前端给真值）
          theme_actual: theme,
          tabs_open: rpTabs.length,
          active_tab: rpTab || '',
          // 用户手写 CSS（agent inject_css 前先读，才能做保留式追加）
          custom_css: customCss,
          // 自描述动作清单：后端据此喂给模型「界面能干什么」+ 通用通道准入参考
          ops: uiOpsManifest(),
          // 2026-12-04 用户：agent 要能直接读当前上下文占用，不用开使用统计面板
          context: ctxUsage.window
            ? {
                projected: ctxUsage.projected || 0,
                window: ctxUsage.window,
                percent: Math.min(100, Math.round(((ctxUsage.projected || 0) / ctxUsage.window) * 100)),
                pressure: ctxUsage.pressure ?? null,
                note: "当前上下文占用；回答上下文/用量问题直接用它，不用打开使用统计面板",
              }
            : null,
          seq,
        }),
      });
    } catch {}
  }
  $: reportUiState(sidebarCollapsed, rightPanelOpen, rpTabs, terminalOpen, settingsOpen, themeMode, ctxUsage);

  // 全局事件流（/api/ui/events）：连接生命周期在 lib/events.js，这里只给回调。
  connectUiEvents({
    onOpen: () => { loadExt(); loadSettings(); loadSubagentHistory(); loadBgTasks(); },
    onEvent: async (m) => {
      // 查表执行（UI_OPS 通用入口）：新界面事件只在前端注册表加一行，后端 fire_event
      // 白名单/本处都不再为它写分支。未登记的 kind 静默忽略（老服务推的/别的来源）；
      // 桥条目（bridge: true）只归 postMessage 分发，SSE 侧够不着。
      const op = UI_OPS[m.kind];
      if (op && !op.bridge) await op.run(m);
    },
  });

  // 已启用的扩展（停用的不加载、不给按钮）
  $: enabledExts = extList.filter((e) => e.enabled !== false && e.ok);
  // 电脑操作总闸在 设置→通用（features.computer）：关 = 聊天区「电脑操作」入口收起
  $: computerOnUi = features.computer !== false;
  // 分组（Git/沙箱/内置面板插件统一归「内置」一组，别分两层）；
  // 第三方（工作区来源 / user 来源 / 草稿）单独一组
  $: builtInExts = extList.filter((e) => e.source !== 'workspace' && e.origin !== 'user' && !e.draft);
  $: thirdPartyExts = extList.filter((e) => !builtInExts.includes(e));
  // —— 右侧边栏标签：可见（开着的）+ 可添加（+ 号菜单 / 空态选择页）——
  // 现在只有宿主内置页签；插件 UI 走 设置→插件→打开 的 host 模块，不再注册侧栏 iframe 标签。
  // 「网页」是宿主内置面板，但能力归「浏览器」插件管（插件开关=能力总闸，
  // 关掉浏览器 = agent 调不动 + 面板入口也没了）。同一套 extList 空载豁免也适用于它。
  $: browserOn = true; // 2026-12-05：浏览器能力常驻（不再由插件开关控制）
  // 安卓模拟器页签是宿主 Svelte，但能力仍归「安卓模拟器」插件管：停用 = 页签消失 + 工具下架
  $: androidOn = extList.length === 0 || enabledExts.some((e) => e.name === 'android');
  $: rpVisibleTabs = rpTabs.filter((t) => {
    if (t.kind === 'web') return browserOn;
    if (t.kind === 'android') return androidOn;
    return true;
  });
  $: rpAddable = RP_BUILTIN
    .filter((b) => (b.kind !== 'web' || browserOn) && (b.kind !== 'android' || androidOn))
    .filter((p) => !rpTabs.some((t) => t.key === p.key));
  // 激活标签掉出可见集合（插件被停用/标签被关）→ 退回第一个可见标签
  $: if (rpVisibleTabs.length && !rpVisibleTabs.some((t) => t.key === rpTab)) rpTab = rpVisibleTabs[0].key;
  $: if (!rpVisibleTabs.length && rpTab) rpTab = '';
  // —— 标签条溢出滑杆（分隔线中间加根很细的，别占布局顶起标签）——
  // 原生滚动条藏掉（占布局），自绘一根压在下边框线上；没溢出不出杆
  let rpStripEl = null;
  let rpStripBar = null; // { track, w, x } px；null = 没溢出
  function rpStripSync() {
    const el = rpStripEl;
    if (!el || el.scrollWidth <= el.clientWidth + 1) {
      if (rpStripBar) rpStripBar = null;
      return;
    }
    const track = el.clientWidth;
    const w = Math.max(24, Math.round((track * track) / el.scrollWidth));
    const x = Math.round(((track - w) * el.scrollLeft) / (el.scrollWidth - track));
    rpStripBar = { track, w, x };
  }
  afterUpdate(rpStripSync); // 标签增删/面板拖宽都会触发组件更新，顺带重算；拖动中由 on:scroll 补
  let rpStripDrag = null; // { x0, s0 } 按下时指针 x 与 scrollLeft
  function rpStripDown(e) {
    const el = rpStripEl;
    if (!el || !rpStripBar) return;
    const r = el.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientX - r.left - rpStripBar.w / 2) / (rpStripBar.track - rpStripBar.w)));
    el.scrollLeft = ratio * (el.scrollWidth - rpStripBar.track);
    rpStripDrag = { x0: e.clientX, s0: el.scrollLeft };
    e.currentTarget.setPointerCapture(e.pointerId);
  }
  function rpStripMove(e) {
    const el = rpStripEl;
    if (!el || !rpStripDrag || !rpStripBar) return;
    const span = Math.max(1, rpStripBar.track - rpStripBar.w);
    el.scrollLeft = rpStripDrag.s0 + ((e.clientX - rpStripDrag.x0) * (el.scrollWidth - el.clientWidth)) / span;
  }
  function rpStripUp() {
    rpStripDrag = null;
  }
  // 面板打开时待投递的插槽事件（iframe 还没 load 完就先排队）

  // 「新建插件」= 宿主 Svelte 模态（2026-12-05 起不再走 plugin-maker 插件弹窗）。
  function openMaker() {
    pluginMakerOpen = true;
  }

  let pluginMakerOpen = false;
  // —— host 插件生命周期与安装脚本桥：已剥离至 web/src/lib/plugins/hostBridge.js ——
  const hostBridge = createHostBridge({
    getState: () => ({
      workspace,
      composerInputEl,
      extReloadSeq,
      extCurrent,
      extList,
      currentSessionId,
      appVersion,
      theme,
      themeMode,
      selStyle,
      displayTitle,
    }),
    setState: (patch) => {
      if ('input' in patch) input = patch.input;
      if ('pluginMakerOpen' in patch) pluginMakerOpen = patch.pluginMakerOpen;
      if ('settingsOpen' in patch) settingsOpen = patch.settingsOpen;
      if ('extCurrent' in patch) extCurrent = patch.extCurrent;
      if ('extMsg' in patch) extMsg = patch.extMsg;
      if ('extOpen' in patch) extOpen = patch.extOpen;
      if ('rightPanelOpen' in patch) rightPanelOpen = patch.rightPanelOpen;
      if ('extReloadSeq' in patch) extReloadSeq = patch.extReloadSeq;
      if ('extList' in patch) extList = patch.extList;
    },
    applyWorkspace,
    startNewSession,
    resetComposerHeight: () => resetComposerHeight(),
    setTerminalOpen,
    confirmAsk,
    closeRpTab,
    loadExt,
    hostExtCall,
  });
  const {
    hostExtInstalls,
    createPluginSession,
    openExt,
    toggleExt,
    promoteExt,
    discardExt,
    removeExt,
    syncHostExtInstalls,
    extInitPayload,
  } = hostBridge;

  /// 刷新/重载后通知服务端复活可能挂起的会话（读取 sessionStorage 的 LIVE_SID_KEY）。
  /// 内存消息与待发排队（outbox）快照逻辑已迁至 web/src/lib/chatview/liveStash.ts。
  function reviveAfterReload() {
    try {
      const sid = sessionStorage.getItem(LIVE_SID_KEY);
      if (!sid) return;
      sessionStorage.removeItem(LIVE_SID_KEY);
      fetch('/api/chat/revive', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ session: sid }),
      }).catch(() => {});
    } catch {}
  }
  // —— 运行态快照与排队恢复控制器：已剥离至 lib/chatview/liveStash.ts ——
  const liveStashCtrl = createLiveStashController({
    LIVE_SID_KEY,
    getState: () => ({
      currentSessionId,
      streams,
      chatSeq,
      sessionMsgs,
      outbox,
    }),
    curKey: () => curKey(),
    persistComposer: (k) => persistComposer(k),
    persistFileDrafts: () => persistFileDrafts(),
    writeLiveStashRecord,
    readLiveStashRecord,
    clearLiveStashRecord,
    outboxNotYetSent,
    setOutbox: (v) => (outbox = v),
    updMsgs: (k, fn) => updMsgs(k, fn),
  });
  const {
    stashLiveState,
    readLiveStash,
    clearLiveStash,
    restoreQueuedOutbox,
  } = liveStashCtrl;

  // —— 输入区草稿：按会话隔离，切会话/刷新/重开程序都不丢 ——
  // 存 localStorage（不是 sessionStorage）：关掉窗口再开，草稿也该还在。
  // 附件是 dataURL，可能很大：先试全量，超配额就退化成只存文字/引用并记下丢掉的附件数。
  let composerNotices = {}; // key → 待补的通知（等这条会话的消息载入后再 push，避免顶掉历史）
  const composerCtrl = createComposerHelpers({
    getInput: () => input,
    setInput: (v) => (input = v),
    getComposerInputEl: () => composerInputEl,
    getComposerHlEl: () => composerHlEl,
    getComposerComposing: () => composerComposing,
    getRefTokens: () => refTokens,
    setRefTokens: (v) => (refTokens = v),
    getPendingAttachments: () => pendingAttachments,
    setPendingAttachments: (v) => (pendingAttachments = v),
    getPendingConvs: () => pendingConvs,
    setPendingConvs: (v) => (pendingConvs = v),
    getPendingFiles: () => pendingFiles,
    setPendingFiles: (v) => (pendingFiles = v),
    getPendingAbilities: () => pendingAbilities,
    setPendingAbilities: (v) => (pendingAbilities = v),
    getRpTabs: () => rpTabs,
    setRpTabs: (v) => (rpTabs = v),
    setRpAttachment: (v) => (rpAttachment = v),
    setAttPreviewErr: (v) => (attPreviewErr = v),
    setRightPanelOpen: (v) => (rightPanelOpen = v),
    setTerminalOpen: (v) => setTerminalOpen(v),
    activateRpTab: (k) => activateRpTab(k),
    setDropHover: (v) => (dropHover = v),
    setPlusMenuOpen: (v) => (plusMenuOpen = v),
    setCtxPickerOpen: (v) => (ctxPickerOpen = v),
    setCtxQuery: (v) => (ctxQuery = v),
    setCtxLoading: (v) => (ctxLoading = v),
    setCtxTab: (v) => (ctxTab = v),
    setCtxFiles: (v) => (ctxFiles = v),
    setCtxSessions: (v) => (ctxSessions = v),
    setCtxSessionsLoading: (v) => (ctxSessionsLoading = v),
    setCtxMsg: (v) => (ctxMsg = v),
    getCurrentSessionId: () => currentSessionId,
    curKey: () => curKey(),
    getComposerNotices: () => composerNotices,
    confirmAsk: (msg, alertOnly) => confirmAsk(msg, alertOnly),
    send: () => send(),
  });
  const {
    onFileSelect,
    addAttachmentFile,
    removeAttachment,
    openAttachmentTab,
    openAttachmentExternal,
    handlePaste,
    hasFiles,
    onDragEnter,
    onDragOver,
    onDragLeave,
    onDropZone,
    handleDrop,
    syncComposerHl,
    observeComposerHl,
    autoRows,
    resetComposerHeight,
    composerTokenAt,
    removeComposerSpan,
    handleKey,
    insertAtCursor,
    loadCtxSessions,
    openCtxPicker,
    pickCtxFile,
    hydrateFileSizes,
    pickCtxSession,
    composerMap,
    composerWrite,
    persistComposer,
    restoreComposer,
  } = composerCtrl;
  // setCurSession 已剥离至 lib/session/sessionController.ts

  /// 写剪贴板：插件 iframe 是 sandbox 不透明源（非安全上下文），navigator.clipboard 与
  /// execCommand 都不归它使——复制一律到宿主页执行（localhost 是真源）。用户右键触发，
  /// 权限 clipboard 在 manifest 声明；navigator.clipboard 失败回落 execCommand。
  async function putClipboard(text) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      /* 走回落 */
    }
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    if (!ok) throw new Error('浏览器拒绝了剪贴板写入');
  }

  /// 扩展 → 宿主：查 UI_OPS 桥条目（bridge: true）分发。只读信息类不占权限白名单，
  /// 写操作按条目 perm 声明的 manifest 权限放行，没声明一律拒；写工作区文件等敏感动作
  /// 在条目里额外弹确认（宿主替扩展问）。新桥方法 = 表加一行，这里不再写分支。
  // 能力授权（2026-12-04）：插件落盘即加载、没有安装步骤，确认点放在**第一次用受控能力**时。
  // 用户插件展示能力清单并确认；内置插件随包审查，预授权；版本/权限一变指纹变，重新确认。
  /// host 插件直接调用宿主 API（2026-12-05 去 iframe/postMessage）：桥条目表
  /// UI_OPS 仍是唯一实现源，host 插件通过挂载上下文里的 ctx.call 直调，不发消息。
  function hostExtCall(ext, method, params = {}) {
    const op = UI_OPS[method];
    if (!op || !op.bridge) return Promise.reject(new Error(`未知插件 API: ${method}`));
    return new Promise((resolve, reject) => {
      let done = false;
      const reply = (ok, result) => {
        if (done) return;
        done = true;
        if (ok) resolve(result);
        else reject(new Error(typeof result === 'string' ? result : (result && result.error) || '插件调用失败'));
      };
      const get = (url) => apiJson(url, { cache: 'no-store' }, '服务端没有这个接口，跑的还是旧版程序——请重启服务');
      Promise.resolve()
        .then(() => op.run({ params: params || {}, ext, from: ext.name, reply, get }))
        .catch((e) => reply(false, (e && e.message) || String(e)));
    });
  }

  // —— 记忆库星云：每个光点 = 一次会话；搜索走向量检索 ——
  let galaxyOpen = false;
  // 记忆库常驻（2026-12-05）：不再受 features.galaxy 控制
  function revealSessionInSidebar(sid) {
    if (!sid) return;
    let groupKey = null;
    let idx = -1;
    for (const p of projectList) {
      const list = sessionsByProject[p.path] || [];
      const hit = list.findIndex((s) => s.id === sid);
      if (hit >= 0) {
        groupKey = p.path;
        idx = hit;
        break;
      }
    }
    if (groupKey === null) {
      const uIdx = ungroupedSessions.findIndex((s) => s.id === sid);
      if (uIdx >= 0) {
        groupKey = '__ungrouped__';
        idx = uIdx;
      } else {
        const lIdx = legacySessions.findIndex((s) => s.id === sid);
        if (lIdx >= 0) {
          groupKey = '__legacy__';
          idx = lIdx;
        }
      }
    }
    if (groupKey !== null) {
      if (!expandedFlags[groupKey]) {
        expandedFlags = { ...expandedFlags, [groupKey]: true };
        localStorage.setItem('projExpanded', JSON.stringify(expandedFlags));
      }
    }
    tick().then(() => {
      const el = document.querySelector(`.conv[data-sid="${CSS.escape(sid)}"]`);
      if (el && typeof el.scrollIntoView === 'function') {
        el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
      }
    });
  }

  function openSessionFromGalaxy(e) {
    const sid = e.detail;
    galaxyOpen = false;
    revealSessionInSidebar(sid);
    loadSession(sid);
  }

  // trace 时间线已插件化：plugins/trace 面板 + 宿主只读桥 trace.recent，
  // 原内置弹窗（状态/函数/标记/样式）整体撤下——顶栏的插件按钮即入口。

  function nextId() {
    return ++seq;
  }
</script>

<svelte:window on:contextmenu|capture={onMicroContext} on:click={onGlobalClick} />

{#if wallpaper && wallpaperEnabled}
  {#if wallpaperKind === 'video'}
    <!-- 视频背景：静音自动循环，定位与遮罩口径同图片壁纸。
         不透明度滑杆两主题同权（2026-11-12 用户：浅色拉满还泛白——
         旧「浅色淡出到 1/4」的保读法上限撤掉，浅色下壁纸也能全强度显示） -->
    <video
      class="wallpaper wallpaper-video"
      src={wallpaper}
      autoplay
      muted
      loop
      playsinline
      style="opacity:{wallpaperOpacity / 100}"
      on:loadedmetadata={onWallpaperVideoMeta}
      on:error={onWallpaperVideoError}
    ></video>
  {:else}
    <div class="wallpaper" style="background-image:url('{wallpaper}'); opacity:{wallpaperOpacity / 100}"></div>
  {/if}
{/if}

<div
  class="app"
  class:micro-on={editMode}
  on:dragenter={onDragEnter}
  on:dragover={onDragOver}
  on:dragleave={onDragLeave}
  on:drop={onDropZone}
>
  {#if dropHover}
    <!-- 拖文件进窗口时的投放提示：pointer-events:none，绝不挡住 drop 自身 -->
    <div class="drop-veil" aria-hidden="true">松开即可添加附件</div>
  {/if}
  <Sidebar
    collapsed={sidebarCollapsed}
    bind:resizing
    bind:searchQuery
    sidebarView={sidebarView}
    expandedFlags={expandedFlags}
    bind:showAllFlags
    bind:sideMenuOpen
    bind:sessMenuId
    bind:projMenuPath
    bind:manageMode
    bind:checkedIds
    {displayRows}
    {searchQ}
    {manageTotal}
    {runningIds}
    {currentSessionId}
    galaxy={true}
    {settingsOpen}
    on:newchat={() => startNewSession()}
    on:collapse={() => (sidebarCollapsed = true)}
    on:toggle-project={(e) => toggleProjectRow(e.detail)}
    on:reorder-projects={(e) => reorderProjects(e.detail)}
    on:pick-view={(e) => pickView(e.detail)}
    on:enter-manage={enterManage}
    on:exit-manage={exitManage}
    on:toggle-check={(e) => toggleChecked(e.detail)}
    on:select-all={() => (checkedIds = manageVisibleIds())}
    on:batch-delete={batchDelete}
    on:switch-project={(e) => switchProject(e.detail)}
    on:new-session-in-project={(e) => newSessionInProject(e.detail.path, e.detail.active)}
    on:add-project={addProject}
    on:rename-project={(e) => (renameModal = { kind: 'project', target: e.detail.path, value: e.detail.name })}
    on:open-folders={() => { foldersMsg = ''; foldersModal = true; }}
    on:remove-project={(e) => removeProject(e.detail.path, e.detail.name)}
    on:clear-legacy={clearLegacySessions}
    on:open-session={(e) => loadSession(e.detail)}
    on:toggle-pin={(e) => togglePin(e.detail)}
    on:rename-session={(e) => (renameModal = { kind: 'session', target: e.detail.id, value: e.detail.title, orig: e.detail.title })}
    on:delete-session={(e) => deleteSessionRow(e.detail)}
    on:open-galaxy={() => (galaxyOpen = true)}
    on:open-settings={() => (settingsOpen = true)}
  />

  <main class="chat" class:side-collapsed={sidebarCollapsed}>
    {#if sidebarCollapsed}
      <button class="sidebar-restore" title="展开侧栏" on:click={() => (sidebarCollapsed = false)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4.5" width="18" height="15" rx="3.2"/><line x1="9.8" y1="4.5" x2="9.8" y2="19.5"/></svg>
      </button>
    {/if}
    <!-- 微调模式摘掉拖拽属性（2026-11-12）：壳的拖拽区会吞鼠标事件，右击选不中顶栏；
         退出微调恢复，窗口照常拖 -->
    <header class="chat-head" data-tauri-drag-region={editMode ? undefined : ''}>
      <div class="head-main">
        <div class="chat-title">{displayTitle}</div>
      </div>
      <div class="head-side">
        <!-- 顶栏只留「终端 + 右侧边栏」：插件面板（时间线/项目速览/
             用量）不再放顶栏按钮，全在右侧边栏以标签页打开（标签栏 + 号添加）。 -->
        <button
          class="head-btn"
          class:active={terminalOpen}
          title="终端（沙箱内执行命令）"
          on:click={() => {
            const next = !terminalOpen;
            setTerminalOpen(next);
            if (next) rightPanelOpen = false;
          }}
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4.5" width="18" height="15" rx="3.2"/><path d="m7.5 9.5 3.2 2.8-3.2 2.8"/><path d="M12.8 15.4h4"/></svg>
        </button>
        <button
          class="head-btn"
          class:active={rightPanelOpen}
          title="侧边面板（产物/浏览器/时间线/项目速览/用量…）"
          on:click={() => {
            rightPanelOpen = !rightPanelOpen;
            if (rightPanelOpen) {
              setTerminalOpen(false);
              openRightPanel();
            }
          }}
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><rect x="3" y="4.5" width="18" height="15" rx="3.2"/><path d="M14.5 4.5v15"/><path d="M17.5 9.5h1M17.5 12.5h1" stroke-linecap="round"/></svg>
        </button>

        <!-- 窗口控制（无边框壳：原生黑条撤掉，按钮做进内容行）。
             只有桌面壳里才有 agentWinApi（壳每 2s 注入）；浏览器打开的第二个客户端不显示。
             侧栏展开时按钮在侧栏右端（见 brand 行），这里只兜收起态 -->
        {#if winApi && !rightPanelOpen}
          <div class="win-ctrls">
            <button class="head-btn win-btn" title="最小化" aria-label="最小化" on:click={() => winApi.minimize()}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 12h12"/></svg>
            </button>
            <button class="head-btn win-btn" title={winMax ? '还原窗口' : '最大化'} aria-label={winMax ? '还原窗口' : '最大化'} on:click={() => winApi.toggleMax().then(refreshWinMax, refreshWinMax)}>
              {#if winMax}
                <!-- 全屏态：两个叠放矩形 = 还原 -->
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4.5" y="7.5" width="12" height="12" rx="2"/><path d="M8 7.5V6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-1.5"/></svg>
              {:else}
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="5.5" y="5.5" width="13" height="13" rx="2"/></svg>
              {/if}
            </button>
            <button class="head-btn win-btn win-close" title="关闭到托盘（服务保持运行）" aria-label="关闭到托盘" on:click={() => winApi.hide()}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/></svg>
            </button>
          </div>
        {/if}

      </div>
    </header>

    <!-- 无边框窗边缘拉伸热区（Windows 无原生 resize 边框）：6px 四边+四角，按下起拖 -->
    {#if winApi}
      <div class="win-rz win-rz-n" on:mousedown={() => winApi.startResize('North')} title=""></div>
      <div class="win-rz win-rz-s" on:mousedown={() => winApi.startResize('South')} title=""></div>
      <div class="win-rz win-rz-w" on:mousedown={() => winApi.startResize('West')} title=""></div>
      <div class="win-rz win-rz-e" on:mousedown={() => winApi.startResize('East')} title=""></div>
      <div class="win-rz win-rz-nw" on:mousedown={() => winApi.startResize('NorthWest')} title=""></div>
      <div class="win-rz win-rz-ne" on:mousedown={() => winApi.startResize('NorthEast')} title=""></div>
      <div class="win-rz win-rz-sw" on:mousedown={() => winApi.startResize('SouthWest')} title=""></div>
      <div class="win-rz win-rz-se" on:mousedown={() => winApi.startResize('SouthEast')} title=""></div>
    {/if}

    <div class="chat-main">
      <div class="chat-body" bind:this={chatBody} on:scroll={onChatScroll}
           on:wheel|capture={onUserWheel} on:touchstart|capture={onUserSlide} on:mousedown|capture={onUserMouseDown}>
      <!-- 2026-11-15 阶段 C：聊天区消息渲染抽成 lib/chatview/ChatMessages.svelte（启动失败行/
           空态引导/气泡/过程块/思考回放/工具卡/压缩标记/附件视频降级/多选/编辑态）。滚动壳
           （chat-body）与「回到底部」留根——钉底/估位/滚动锚定是根上的滚动状态机；折叠开合/
           跟随态/滚动容器 els/视频降级是组件私有随之走。动作事件上行。
           聊天样式已下沉至 web/src/lib/chatview/chat.css（由 App.svelte 引入）。 -->
      <ChatMessages
        sessionKey={currentSessionId || '@new'}
        messageChunks={messageChunks}
        messages={messages}
        startupError={startupError}
        msgSelectMode={msgSelectMode}
        msgSelected={msgSelected}
        nowTick={nowTick}
        tailCompactMarker={tailCompactMarker}
        scrollSpacerPx={scrollSpacerPx}
        on:selectrow={(e) => selectRow(e.detail)}
        on:rollback={(e) => rollbackMsg(e.detail)}
        on:beginedit={(e) => beginEdit(e.detail)}
        on:fork={(e) => forkMsg(e.detail)}
        on:enterselect={enterSelect}
        on:quote={(e) => quoteAnswer(e.detail)}
        on:sendnow={(e) => sendNow(e.detail.id, e.detail.mode)}
        on:cancelqueued={(e) => cancelQueued(e.detail)}
        on:retrycompact={(e) => retryCompact(e.detail)}
        on:contentclick={(e) => onContentClick(e.detail)}
        on:imgpreview={(e) => (previewImageModal = e.detail)}
        on:attexternal={(e) => openAttachmentExternal(e.detail)}
        on:openpreview={(e) => openPreviewTab(e.detail)}
        on:opengitdiff={(e) => openToolDiff(e.detail)}
        on:opengitpanel={openGitPanel}
        on:expand={() => onManualExpand(!!streams[curKey()])}
        on:stats={(e) => (statsModal = e.detail)}
      />
    </div>

    {#if !chatPinned && jumpBottomVisible}
      <button class="jump-bottom" on:click={scrollToBottom} title="回到底部" aria-label="回到底部">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v13"/><path d="m6 12 6 6 6-6"/></svg>
      </button>
    {/if}

    <footer class="chat-input" class:ability-open={abilityMenuOpen} bind:this={chatInputEl}>
      <!-- 多选操作条：必须放 footer 内部（输入框是绝对定位浮层，放普通流里整条被
           盖住、按钮看得见点不着——子代理 chip 同款坑，2026-10-26 实测抓到） -->
      {#if msgSelectMode}
        <div class="select-bar">
          <span>已选 {msgSelected.length} 条</span>
          <button class="btn select-del" disabled={!msgSelected.length} on:click={deleteSelected}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
            删除
          </button>
          <span class="select-flex"></span>
          <button class="btn ghost" on:click={exitSelect}>退出</button>
        </div>
      {/if}
      <!-- 子代理实时条（主区、输入框上方；不落侧边栏）。必须放在 footer 里：
           输入框是 position:absolute 浮层，放它外面（普通流）会被整个盖住（实测 y 重叠
           82px，命中测试全落到 composer 上）。footer 子元素自带 pointer-events:auto。
           只占一颗圆胶囊「子代理进行中 ×N」：点胶囊开卡片弹窗；× 只收起本对话提示，
           不取消子代理（取消/查看明细都在弹窗里）。电脑操作提示同一行并排，不叠上下。 -->
      {#if subagentStripVisible || subagentChipVisible || (computerOnUi && computerHint) || bgTasksStripVisible || bgTasksChipVisible}
        <div class="strip-chiprow">
          {#if bgTasksStripVisible}
            <span class="chip-pill">
              <button class="bg-task-chip" on:click={() => (bgTasksModalOpen = true)} title="查看后台任务详情">后台任务进行中</button>
              <button class="chip-x" title="收起本对话的后台任务提示" aria-label="收起" on:click={dismissBgTasksChip}>×</button>
            </span>
          {:else if bgTasksChipVisible}
            <span class="chip-pill">
              <button class="bg-task-chip" on:click={() => (bgTasksModalOpen = true)} title="查看后台任务详情">后台任务</button>
              <button class="chip-x" title="收起本对话的后台任务提示" aria-label="收起" on:click={dismissBgTasksChip}>×</button>
            </span>
          {/if}
          {#if subagentStripVisible}
            <span class="chip-pill">
              <button class="subagent-chip" on:click={openSubagentPanel} title="查看子代理详情">子代理进行中</button>
              <button class="chip-x" title="收起本对话的子代理提示" aria-label="收起" on:click={dismissSubagentChip}>×</button>
            </span>
          {:else if subagentChipVisible}
            <!-- 本会话派发过子代理（都跑完了）：留一颗不占地的小 chip，想回看就点；
                 右边 × 收起本对话的提示（和电脑操作提示条同一口径：不跨对话、刷新仍收起，
                 这个对话再有新派发会自动冒头） -->
            <span class="chip-pill">
              <button class="subagent-chip" on:click={openSubagentPanel}>子代理</button>
              <button class="chip-x" title="收起本对话的子代理提示" aria-label="收起" on:click={dismissSubagentChip}>×</button>
            </span>
          {/if}
          {#if computerOnUi && computerHint}
            <!-- 操作电脑实时条（第 4 轮；同子代理纪律：主区、输入框上方、不落侧边栏）。
                 和子代理 chip 同一形态：只留一颗圆胶囊「电脑操作」；点胶囊看屏幕，
                 完整动作描述进悬停提示；× 收起本对话提示。 -->
            <span class="chip-pill">
              <button class="computer-chip" on:click={openComputerPanel} title={computerHint ? `查看屏幕：${computerHint}` : '查看屏幕'}>电脑操作</button>
              <button class="chip-x" title="收起（不再出现）" aria-label="收起" on:click={dismissComputerHint}>×</button>
            </span>
          {/if}
        </div>
      {/if}
      <div class="composer">
        {#if editTarget}
          <!-- 编辑并重发改到输入框（2026-11-30）：可以继续加图片、插 /能力、@上下文；
               发送键 = 保存并重发，取消还原编辑前的输入区 -->
          <div class="composer-edit-bar">
            <svg class="composer-edit-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>
            <span class="composer-edit-text">正在编辑消息 · 发送 = 保存并重发（会先停止正在跑的输出）</span>
            <button class="composer-edit-cancel" on:click={cancelComposerEdit}>取消</button>
          </div>
        {/if}
        <!-- 2026-11-15 阶段 B：输入栏抽成 lib/composer/ 五组件（todo dock / 审批+提问 dock /
             附件+引用对话+已引导 chips / 高亮输入区 / 左右工具条）。状态簇全留根——菜单互斥
             （closeBarMenus + 全局点外收起）、发送流、审批流、模型/思考切换、上下文派生都在根上；
             动作事件上行，input/composing/inputEl/hlEl 走 bind 双向 -->
        <TodoDock
          todoDockVisible={todoDockVisible}
          todoDockOpen={todoDockOpen}
          currentTodo={currentTodo}
          todoCur={todoCur}
          todoDoneN={todoDoneN}
          on:toggle={toggleTodoDock}
          on:dismiss={dismissTodoDock}
        />
        {#if activeWorktree}
          <div class="wt-banner">
            <span class="wt-info">
              <span class="wt-ico">⎇</span>
              <span class="wt-branch">隔离分支 <code>{activeWorktree.branch}</code></span>
              <span class="wt-base">基线 {activeWorktree.base_branch}</span>
            </span>
            <span class="wt-actions">
              <button class="wt-btn wt-merge" disabled={worktreeBusy || streaming} on:click={mergeSessionWorktree} title="提交并合并回主分支，随后清理 Worktree">
                合并回主分支
              </button>
              <button class="wt-btn" disabled={worktreeBusy || streaming} on:click={() => discardSessionWorktree(true)} title="提交改动并清理 Worktree 目录，保留分支">
                保留分支
              </button>
              <button class="wt-btn wt-drop" disabled={worktreeBusy || streaming} on:click={() => discardSessionWorktree(false)} title="删除 Worktree 目录及临时分支">
                丢弃
              </button>
            </span>
          </div>
        {/if}
        <ApprovalDock
          pendingApprovals={pendingApprovals}
          pendingQuestions={pendingQuestions}
          askUi={askUi}
          on:decide={(e) => decideApproval(e.detail.id, e.detail.allow, e.detail.always)}
          on:pickopt={(e) => pickAskOption(e.detail.q, e.detail.label, e.detail.item ?? 0)}
          on:setui={(e) => setAskItem(e.detail.q, e.detail.item ?? 0, e.detail.patch)}
          on:submitother={(e) => submitAskOther(e.detail.q, e.detail.item ?? 0)}
          on:setidx={(e) => setAskIdx(e.detail.q, e.detail.idx)}
          on:next={(e) => nextAsk(e.detail.q, e.detail.idx)}
          on:submitall={(e) => submitAskAll(e.detail.q)}
          on:answer={(e) => answerAsk(e.detail.q, e.detail.payload)}
        />
        <ComposerChips
          pendingAttachments={pendingAttachments}
          pendingConvs={pendingConvs}
          pendingFiles={pendingFiles}
          pendingAbilities={pendingAbilities}
          guidedList={guided[curKey()] || []}
          on:preview={(e) => openAttachmentTab(e.detail)}
          on:previewfile={(e) => openPreviewTab(e.detail)}
          on:rmatt={(e) => removeAttachment(e.detail)}
          on:rmconv={(e) => removePendingConv(e.detail)}
          on:rmfile={(e) => { pendingFiles = pendingFiles.filter((f) => f.path !== e.detail); persistComposer(curKey()); }}
          on:rmability={(e) => { pendingAbilities = pendingAbilities.filter((a) => a.ref !== e.detail); persistComposer(curKey()); }}
          on:rmguided={(e) => dismissGuided(curKey(), e.detail)}
        />
        <ComposerField
          bind:input={input}
          hl={composerHl}
          streaming={streaming}
          bind:composing={composerComposing}
          bind:inputEl={composerInputEl}
          bind:hlEl={composerHlEl}
          on:key={(e) => handleKey(e.detail)}
          on:inputev={(e) => {
            autoRows(e.detail);
            // 输入变了：已经不在文本里的菜单引用 token 不再算引用
            refTokens = pruneRefTokens(refTokens, e.detail?.target?.value ?? input);
          }}
          on:scrollev={syncComposerHl}
          on:paste={(e) => handlePaste(e.detail)}
        />
        <ComposerBar
          streaming={streaming}
          input={input}
          pendingAttachments={pendingAttachments}
          pendingConvs={pendingConvs}
          pendingFiles={pendingFiles}
          pendingAbilities={pendingAbilities}
          plusMenuOpen={plusMenuOpen}
          abilityMenuOpen={abilityMenuOpen}
          ownSkills={ownSkills}
          skillsLoading={skillsLoading}
          mcpServers={mcpServers}
          mcpLoading={mcpLoading}
          wasmPlugins={wasmPlugins}
          enabledExts={enabledExts}
          pluginSkills={pluginSkills}
          menuExtIcon={menuExtIcon}
          approvalEffective={approvalEffective}
          approvalMenuOpen={approvalMenuOpen}
          worktreeEnabled={worktreeEnabled}
          worktreeLocked={!!activeWorktree}
          ctxUsage={ctxUsage}
          ctxColor={ctxColor}
          ctxCirc={ctxCirc}
          ctxArcPct={ctxArcPct}
          ctxPctText={ctxPctText}
          ctxPct={ctxPct}
          ctxRows={ctxRows}
          apiTotals={apiTotals}
          modelMenuOpen={modelMenuOpen}
          menuExpandedCfg={menuExpandedCfg}
          configs={configs}
          activeConfigId={composerConfigId || activeConfigId}
          model={composerModel || model}
          thinkMenuOpen={thinkMenuOpen}
          thinkingOn={thinkingOn}
          thinking={composerThinkVal}
          thinkHint={thinkHint}
          pillThinkLabel={pillThinkLabel}
          thinkLevels={thinkLevels}
          thinkLevelIdx={thinkLevelIdx}
          thinkMax={thinkMax}
          thinkProgress={thinkProgress}
          on:toggleplus={togglePlusMenu}
          on:toggleworktree={toggleWorktreeOpt}
          on:toggleapproval={toggleApprovalMenu}
          on:togglemodel={toggleModelMenu}
          on:togglethink={toggleThinkMenu}
          on:ctxpicker={openCtxPicker}
          on:openability={openAbilityMenu}
          on:closeability={() => (abilityMenuOpen = false)}
          on:insertref={(e) => { abilityMenuOpen = false; addAbilityRef(e.detail); }}
          on:files={(e) => onFileSelect(e.detail)}
          on:pickapproval={(e) => pickApproval(e.detail)}
          on:expandcfg={(e) => (menuExpandedCfg = menuExpandedCfg === e.detail ? '' : e.detail)}
          on:pickmodel={(e) => pickCrossModel(e.detail.cfg, e.detail.m)}
          on:manage={() => { modelMenuOpen = false; settingsOpen = true; pickSettingsTab('model'); }}
          on:pickthink={(e) => (e.detail === 'on' ? pickThinkOn() : pickThinking(e.detail, true))}
          on:thinkrange={(e) => thinkRangeInput(e.detail)}
          on:send={send}
          on:stop={stop}
        />
      </div>
    </footer>
    </div>
    <TerminalPanel
      open={terminalOpen}
      lines={termLines}
      running={termRunning}
      height={termH}
      resizing={termResizing}
      bind:value={termInput}
      on:resizestart={(e) => startTermResize(e.detail)}
      on:run={(e) => runTerm(e.detail)}
      on:clear={() => patchTermState(termKey, (s) => ({ ...s, lines: [] }))}
      on:close={() => setTerminalOpen(false)}
    />
  </main>

  {#if rvMenu}
    <!-- git 面板行的右键菜单（审查改动 / 新标签页预览 / 复制路径 / 插入到输入框；行点击就地展开 diff） -->
    <!-- svelte-ignore a11y-click-events-have-key-events a11y-no-static-element-interactions -->
    <div class="rv-menu-back" on:click={() => (rvMenu = null)} role="presentation"></div>
    <!-- svelte-ignore a11y-no-static-element-interactions -->
    <div class="rv-menu" style="left:{rvMenu.x}px; top:{rvMenu.y}px" on:click|stopPropagation role="menu">
      <button title="在新标签页查看此文件的完整改动 diff" on:click={() => { openGitFileDiffTab(rvMenu.file || rvMenu.path); rvMenu = null; }}>审查改动</button>
      <button title="在右侧栏新标签页预览" on:click={() => { openPreviewTab(rvMenu.path); rvMenu = null; }}>在新标签页预览</button>
      <div class="rv-menu-sep"></div>
      <button
        title="复制工作区相对路径"
        on:click={() => {
          putClipboard(rvMenu.path);
          rvMenu = null;
        }}>复制相对路径</button>
      <button
        title="复制绝对路径"
        on:click={() => {
          putClipboard(wsAbs(rvMenu.path));
          rvMenu = null;
        }}>复制绝对路径</button>
      <div class="rv-menu-sep"></div>
      <button
        title="以 @路径 插入输入框（模型自行读取）"
        on:click={() => {
          artInsert(rvMenu.path);
          rvMenu = null;
        }}>插入到输入框</button>
    </div>
  {/if}

  {#if artMenu}
    <!-- 产物行右键菜单：与项目文件树同款动作（预览/复制/插入），外加产物特有的「审查改动」 -->
    <!-- svelte-ignore a11y-click-events-have-key-events a11y-no-static-element-interactions -->
    <div class="rv-menu-back" on:click={() => (artMenu = null)} role="presentation"></div>
    <!-- svelte-ignore a11y-no-static-element-interactions -->
    <div class="rv-menu" style="left:{artMenu.x}px; top:{artMenu.y}px" on:click|stopPropagation role="menu">
      <button title="在右侧栏新标签页预览" on:click={() => { openPreviewTab(artMenu.path); artMenu = null; }}>在新标签页预览</button>
      <div class="rv-menu-sep"></div>
      <button title="复制工作区相对路径" on:click={() => { putClipboard(artMenu.path); artMenu = null; }}>复制相对路径</button>
      <button title="复制绝对路径" on:click={() => { putClipboard(wsAbs(artMenu.path)); artMenu = null; }}>复制绝对路径</button>
      <div class="rv-menu-sep"></div>
      <button title="以 @路径 插入输入框（模型自行读取）" on:click={() => { artInsert(artMenu.path); artMenu = null; }}>插入到输入框</button>
    </div>
  {/if}

  {#if rightPanelOpen}
    <aside class="right-panel" class:resizing={rpResizing} style="width:{rpWidth}px">
      <div class="rp-resize" title="拖拽调整宽度" on:pointerdown={startRpResize}></div>
      <div class="rp-tabs">
        <!-- 标签条可横向滚动（标签多了不挤爆），+ 号固定在条外不被滚走 -->
        <div class="rp-tabstrip" bind:this={rpStripEl} on:scroll={rpStripSync}>
          {#each rpVisibleTabs as t (t.key)}
            <button
              class="rp-tab"
              class:active={rpTab === t.key}
              title={t.kind === 'file' ? t.path : t.title}
              on:click={() => activateRpTab(t.key)}
            >
              {#if (t.kind === 'file' || t.kind === 'att') && fileTypeIconSvg(t.path || t.title)}
                <span class="rp-tab-ico rp-tab-ft" aria-hidden="true">{@html fileTypeIconSvg(t.path || t.title)}</span>
              {:else}
                <svg class="rp-tab-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html rpTabIcon(t)}</svg>
              {/if}
              <span class="rp-tab-title">{t.title}</span>
              <!-- 所有右侧面板标签页右侧均显示 ×（与浏览器标签页一致；绝对定位贴右缘，不挤居中标题） -->
              <span class="rp-tab-x" title="关闭标签" role="button" tabindex="-1" on:click|stopPropagation={() => closeRpTab(t.key)}>×</span>
            </button>
          {/each}
        </div>
        {#if rpStripBar}
          <!-- 溢出滑杆：压在 .rp-tabs 下边框线上，不占布局（「就在那条线中间加很细的」） -->
          <i
            class="rp-strip-track"
            style="width:{rpStripBar.track}px"
            on:pointerdown={rpStripDown}
            on:pointermove={rpStripMove}
            on:pointerup={rpStripUp}
            on:pointercancel={rpStripUp}
          >
            <i class="rp-strip-thumb" style="width:{rpStripBar.w}px; transform:translateX({rpStripBar.x}px)"></i>
          </i>
        {/if}
        <span class="rp-add-wrap">
          <button class="rp-add" title="添加标签页" on:click|stopPropagation={(e) => toggleRpAddMenu(e.currentTarget)}>+</button>
          {#if rpAddOpen}
            <div class="rp-add-menu">
              {#each rpAddable as p (p.key)}
                <button on:click|stopPropagation={() => addRpTab(p)}>
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{@html p.kind === 'ext' ? menuExtIcon(p.name) : (RP_TAB_ICONS[p.kind] || RP_TAB_ICONS.file)}</svg>
                  <span>{p.title}</span>
                </button>
              {/each}
              {#if !rpAddable.length}<div class="rp-add-empty">面板都开着了</div>{/if}
            </div>
          {/if}
        </span>
        <span class="flex-sp"></span>
        <!-- 产物刷新已移到面板内「旧会话：按检查点回溯」那一行的最右（2026-12-09） -->
        <!-- 窗口控制（无边框壳）：右面板开着时贴右侧栏右缘（「侧边栏右边」指这栏）；
             右面板没开时回顶栏 head-side -->
        {#if winApi}
          <span class="rp-win-gap"></span>
          <div class="win-ctrls">
            <button class="head-btn win-btn" title="最小化" aria-label="最小化" on:click={() => winApi.minimize()}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 12h12"/></svg>
            </button>
            <button class="head-btn win-btn" title={winMax ? '还原窗口' : '最大化'} aria-label={winMax ? '还原窗口' : '最大化'} on:click={() => winApi.toggleMax().then(refreshWinMax, refreshWinMax)}>
              {#if winMax}
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4.5" y="7.5" width="12" height="12" rx="2"/><path d="M8 7.5V6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-1.5"/></svg>
              {:else}
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="5.5" y="5.5" width="13" height="13" rx="2"/></svg>
              {/if}
            </button>
            <button class="head-btn win-btn win-close" title="关闭到托盘（服务保持运行）" aria-label="关闭到托盘" on:click={() => winApi.hide()}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/></svg>
            </button>
          </div>
        {/if}
      </div>
      <div class="rp-body">
        {#if !rpVisibleTabs.length}
          <!-- 标签全关掉后的选择页：点卡片即开该面板 -->
          <div class="rp-open">
            <div class="rp-open-title">打开标签页</div>
            <div class="rp-open-sub">选择要在侧边面板中打开的标签。</div>
            <!-- 2026-11-22：卡片网格改列表状（单列行式，七个排得下也不显臃肿） -->
            <div class="rp-open-list">
              {#each rpAddable as p (p.key)}
                <button class="rp-open-row" on:click={() => addRpTab(p)}>
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{@html p.kind === 'ext' ? menuExtIcon(p.name) : (RP_TAB_ICONS[p.kind] || RP_TAB_ICONS.file)}</svg>
                  <span>{p.title}</span>
                </button>
              {/each}
            </div>
          </div>
        {:else}
          {#each rpVisibleTabs as t (t.key)}
            <div class="rp-pane" class:hidden={t.key !== rpTab}>
              {#if t.kind === 'artifacts'}
                <!-- 2026-11-14 阶段 A 第一片：产物标签抽成组件（数据留根、事件上行） -->
                <ArtifactsPane
                  loading={rpLoading}
                  files={rpFiles}
                  note={rpArtifactsNote}
                  backfilled={rpBackfilled}
                  selPath={rpSelPath}
                  previewCache={rpPreviewCache}
                  on:select={(e) => (rpSelPath = e.detail)}
                  on:refresh={loadArtifacts}
                  on:expandpreview={(e) => loadPreview(e.detail)}
                  on:preview={(e) => openPreviewTab(e.detail)}
                  on:artmenu={(e) => openArtMenu(e.detail.e, e.detail.path)}
                />
              {:else if t.kind === 'trace'}
                <!-- 2026-12-05：时间线从 iframe 插件页迁成宿主 Svelte（数据自取 /api/trace） -->
                <TracePane sessionId={currentSessionId} {traceReload} />
              {:else if t.kind === 'board'}
                <!-- 2026-12-05：项目文件从 iframe 插件页迁成宿主 Svelte -->
                <BoardPane
                  workspace={workspace}
                  onPreview={async (p) => openPreviewTab(p)}
                  onCopy={putClipboard}
                  onInsert={async (p, size) => pickCtxFile(p, size)}
                />
              {:else if t.kind === 'usage'}
                <!-- 2026-12-05：使用统计从 iframe 插件页迁成宿主 Svelte（含价格表编辑） -->
                <UsagePane sessionId={currentSessionId} />
              {:else if t.kind === 'android'}
                <!-- 2026-12-05：安卓模拟器面板迁成宿主 Svelte；引擎/帧源不变 -->
                <AndroidPane active={rpTab === 'android'} />
              {:else if t.kind === 'git'}
                <!-- 2026-11-15 阶段 A-3：git 标签抽成组件（rv* 簇/gitInfo/dockCp 留根——SSE
                     钩子与提交流程都在根上，动作事件上行，rvSource/commitMsg 走 bind 双向） -->
                <GitPane
                  bind:source={rvSource}
                  files={rvFiles}
                  open={rvOpen}
                  diff={rvDiff}
                  baseline={rvBaseline}
                  overview={rvOverview}
                  cumBase={rvCumBase}
                  loading={rvLoading}
                  error={rvError}
                  warn={rvWarn}
                  dockCp={dockCp}
                  gitInfo={gitInfo}
                  gitMissing={gitMissing}
                  bind:commitMsg={commitMsg}
                  commitBusy={commitBusy}
                  commitSel={commitSel}
                  commitSelN={commitSelN}
                  commitErr={commitErr}
                  focusPath={rvFocusPath}
                  focusSeq={rvFocusSeq}
                  focusTool={rvFocusTool}
                  on:rangechanged={(e) => {
                    if (e.detail) rvSource = e.detail;
                    rvOpen = {};
                    rvDiff = {};
                    // 切卡片只换清单档，保留旧列表直到新结果返回，避免「加载中…」闪屏
                    loadReview();
                  }}
                  on:refresh={() => refreshGitPane(true)}
                  on:undo={() => undoCheckpoint(dockCp)}
                  on:undofile={(e) => undoFileCheckpoint(e.detail)}
                  on:commit={doCommit}
                  on:togglefile={(e) => toggleCommitFile(e.detail)}
                  on:togglerow={(e) => toggleRv(e.detail)}
                  on:menu={(e) => openRvMenu(e.detail)}
                />
              {:else if t.kind === 'file'}
                <!-- 2026-11-14 阶段 A-2：文件预览抽成组件（rpPreviewCache 留根，动作事件上行） -->
                <PreviewPane
                  path={t.path}
                  entry={rpPreviewCache[t.path] || {}}
                  isGitRepo={!!(gitInfo && gitInfo.is_repo && !gitMissing)}
                  on:save={(e) => savePreview(e.detail)}
                  on:canceledit={(e) => cancelEditPreview(e.detail)}
                  on:startedit={(e) => startEditPreview(e.detail)}
                  on:refresh={(e) => loadPreview(e.detail, true)}
                  on:draft={(e) => rpSet(t.path, { draft: e.detail })}
                  on:cleardiff={(e) => rpSet(e.detail, { diffTool: null })}
                  on:opengit={(e) => openReviewDiff(e.detail, dockCp ? dockCp.id : '')}
                  on:mediaerror={() =>
                    rpSet(t.path, { error: '浏览器解不了这个音视频（编码不支持或文件已损坏；视频可转为 H.264，音频可转为 mp3 / m4a 再预览）' })}
                />
              {:else if t.kind === 'bgtask'}
                {@const bgRec = bgTasks.find((r) => r.id === t.taskId) || t.snapshot}
                <BgTaskPane task={bgRec} onKill={killBgTask} />
              {:else if t.kind === 'subagent'}
                {@const subRec = subagentPanelRows.find((r) => r.dispatch === t.dispatch) || t.snapshot}
                <SubagentPane
                  record={subRec}
                  liveMsgs={subRec?.child ? subagentStreamMsgs[subRec.child] || null : null}
                  {nowTick}
                  buildMessages={rebuildFromSession}
                  on:contentclick={(e) => onContentClick(e.detail)}
                  on:openpreview={(e) => openPreviewTab(e.detail)}
                />
              {:else if t.kind === 'attachment'}
                <!-- 输入栏附件统一在右栏预览（2026-12-06 去掉附件预览弹窗） -->
                <AttachmentPane att={rpAttachment} err={attPreviewErr} on:open-external={(e) => openAttachmentExternal(e.detail)} />
              {:else if t.kind === 'web'}
                <!-- 2026-11-15 阶段 A-4：网页标签抽成组件（壳桥状态簇/视口同步/弹窗让位全留根，
                     markup+样式+页签滑杆随组件走；动作事件上行，address/bodyEl/bodyW/bodyH 双向） -->
                <WebPane
                  tabs={webTabs}
                  activeId={webActiveId}
                  active={webActive}
                  bind:address={webAddress}
                  busy={webBusy}
                  error={webError}
                  dialog={webDialog}
                  native={webNative}
                  modalLive={shellModalLive || rpWebDragSnap}
                  modalSrc={webModalSrc}
                  dragResizing={rpWebDragSnap}
                  showShot={webShowShot}
                  shotT={webShotT}
                  menuOpen={webMenuOpen}
                  deviceMenuOpen={webDeviceMenuOpen}
                  deviceMode={webDeviceMode}
                  viewportZoom={webViewportZoom}
                  rpWidth={rpWidth}
                  bind:bodyEl={webBodyEl}
                  bind:bodyW={webBodyW}
                  bind:bodyH={webBodyH}
                  on:select={(e) => selectWebTab(e.detail)}
                  on:closetab={(e) => webCloseTab(e.detail)}
                  on:newtab={webNewTab}
                  on:go={webGo}
                  on:action={(e) => webAction(e.detail)}
                  on:devicemode={(e) => setWebDeviceMode(e.detail)}
                  on:devicetoggle={(e) => webToggleDeviceMenu(e.detail)}
                  on:devicemenuclose={webCloseMenu}
                  on:menutoggle={(e) => webToggleMenu(e.detail)}
                  on:menuclose={webCloseMenu}
                  on:menuaction={(e) => webMenuAction(e.detail)}
                  on:dialog={(e) => webDialogAction(e.detail)}
                  on:shotclick={(e) => webShotClick(e.detail)}
                  on:shotwheel={(e) => webShotWheel(e.detail)}
                />
              {/if}
            </div>
          {/each}
        {/if}
      </div>
    </aside>
  {/if}

  {#if extOpen && extCurrent}
    <aside class="ext-panel">
      <div class="rp-tabs">
        <b class="ext-title">{extCurrent.title}</b>
        <span class="mcp-status">{extCurrent.source === 'workspace' ? '工作区' : '内置'}</span>
        <span class="flex-sp"></span>
        <button class="btn ghost" on:click={() => (extOpen = false)}>关闭</button>
      </div>
      {#key extCurrent.name + ':' + extReloadSeq}
        <PluginHostPane
          ext={extCurrent}
          session={currentSessionId}
          workspace={workspace}
          call={(m, p) => hostExtCall(extCurrent, m, p)}
          close={() => (extOpen = false)}
        />
      {/key}
    </aside>
  {/if}



<MicroTweakOverlay
  bind:microPanel
  {microHexInput}
  {microHexBlur}
  {microPreview}
  {useBgHost}
  {setMicroState}
  {applyMicro}
  {resetMicro}
  {cancelMicro}
/>

{#if toastMsg}
  <!-- 微调应用/重置的回执（1.6s 自动消失，不点不挡） -->
  <div class="toast">{toastMsg}</div>
{/if}

{#if settingsOpen}
  <div class="modal-backdrop" use:backdropClose={() => (settingsOpen = false)}>
    <div class="modal settings-modal" on:click|stopPropagation>
      <div class="modal-top-bar">
        <span class="hint">{settingsMsg}</span>
        <button class="btn ghost modal-x" title="关闭" aria-label="关闭" on:click={() => (settingsOpen = false)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="settings-body">
        <div class="settings-nav" bind:this={settingsNavEl}>
          <span
            class="settings-nav-glider"
            class:ready={navGliderReady}
            class:dragging={navGliderDragging}
            style="transform: translateY({navGliderY}px); opacity: {navGliderShow ? 1 : 0}"
            on:pointerdown={onNavGliderDown}
            aria-hidden="true"
          ></span>
          <button class:active={settingsTab === 'general'} on:click={() => pickSettingsTab('general')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/></svg> 通用</button>
          <button class:active={settingsTab === 'appearance'} on:click={() => pickSettingsTab('appearance')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r="0.8" fill="currentColor" stroke="none"/><circle cx="17.5" cy="10.5" r="0.8" fill="currentColor" stroke="none"/><circle cx="8.5" cy="7.5" r="0.8" fill="currentColor" stroke="none"/><circle cx="6.5" cy="12.5" r="0.8" fill="currentColor" stroke="none"/><path d="M12 3a9 9 0 0 0 0 18c.9 0 1.5-.7 1.5-1.5 0-.4-.2-.7-.4-1-.2-.2-.4-.6-.4-1a1.5 1.5 0 0 1 1.5-1.5H16a5 5 0 0 0 5-5c0-4.4-4-8-9-8Z"/></svg> 主题外观</button>
          <button class:active={settingsTab === 'model'} on:click={() => pickSettingsTab('model')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9.5" y="9.5" width="5" height="5" rx="0.8"/><path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3"/></svg> 模型配置</button>
          <button class:active={settingsTab === 'roles'} on:click={() => pickSettingsTab('roles')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="12" cy="18" r="2.5"/><path d="M8.5 6h7M7.3 8.2l3.4 7.6M16.7 8.2l-3.4 7.6"/></svg> 功能桥接</button>
          <button class:active={settingsTab === 'tools'} on:click={() => pickSettingsTab('tools')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/></svg> 工具</button>
          <button class:active={settingsTab === 'memory'} on:click={() => pickSettingsTab('memory')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="m12.8 3.2 7.2 3.6a1 1 0 0 1 0 1.8l-7.2 3.6a1.8 1.8 0 0 1-1.6 0L4 8.6a1 1 0 0 1 0-1.8l7.2-3.6a1.8 1.8 0 0 1 1.6 0Z"/><path d="m3.8 12.6 7.4 3.7a1.8 1.8 0 0 0 1.6 0l7.4-3.7"/><path d="m3.8 16.8 7.4 3.7a1.8 1.8 0 0 0 1.6 0l7.4-3.7"/></svg> 记忆约定</button>
          <button class:active={settingsTab === 'skills'} on:click={() => pickSettingsTab('skills')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/><path d="M10 2v7l2.5-1.8L15 9V2"/></svg> skill</button>
          <button class:active={settingsTab === 'mcp'} on:click={() => pickSettingsTab('mcp')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 21.5v-4.5"/><path d="M9 8V3M15 8V3"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/></svg> mcp</button>
          <button class:active={settingsTab === 'ext'} on:click={() => pickSettingsTab('ext')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/></svg> 插件</button>
          <button class:active={settingsTab === 'schedule'} on:click={() => pickSettingsTab('schedule')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/></svg> 定时任务</button>
          <button class:active={settingsTab === 'data'} on:click={() => pickSettingsTab('data')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="6" rx="7" ry="3"/><path d="M5 6v6c0 1.7 3.1 3 7 3s7-1.3 7-3V6"/><path d="M5 12v6c0 1.7 3.1 3 7 3s7-1.3 7-3v-6"/></svg> 数据管理</button>
          <button class:active={settingsTab === 'about'} on:click={() => pickSettingsTab('about')}><svg class="nav-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 11v6"/><circle cx="12" cy="7.8" r="1" fill="currentColor" stroke="none"/></svg> 关于</button>
          <!-- host 插件的设置导航入口（install.js 通过 ctx.addSettingsNav 往这里插） -->
          <div class="plugin-settings-nav" id="pawch-plugin-settings-nav"></div>
        </div>
        <div class="settings-content">
      <GeneralTab
        tab={settingsTab}
        {features}
        language={uiLanguage}
        compactEnabled={compactEnabled}
        compactPercent={compactPercent}
        askWaitForever={askWaitForever}
        askTimeoutSecs={askTimeoutSecs}
        browserReclaim={browserReclaim}
        browserReclaimMinutes={browserReclaimMinutes}
        maxRetries={maxRetries}
        subagentMaxConcurrent={subagentMaxConcurrent}
        subagentTimeoutSecs={subagentTimeoutSecs}
        onChange={setGeneralFeature}
        onLanguage={setUiLanguage}
        onCompactEnabled={compactEnabledToggle}
        onCompactPercent={compactPercentSaved}
        onAskWaitForever={askWaitForeverSaved}
        onAskTimeout={askTimeoutSaved}
        onBrowserReclaim={browserReclaimSaved}
        onBrowserReclaimMinutes={browserReclaimMinutesSaved}
        onMaxRetries={maxRetriesSaved}
        onSubagentMaxConcurrent={subagentMaxConcurrentSaved}
        onSubagentTimeout={subagentTimeoutSaved}
      />
      <AppearanceTab
        tab={settingsTab}
        {themeMode}
        {applyThemeMode}
        {selStyle}
        {applySelStyle}
        {wallpaper}
        bind:wallpaperOpacity
        bind:floatOpacity
        {wallpaperMsg}
        {wallpaperEnabled}
        onToggleWallpaper={setWallpaperEnabled}
        {onWallpaperPick}
        {clearWallpaper}
        cssTool={true}
        cssRulesPath={uiPrefsPath}
        microRulesPath={uiPrefsPath}
        bind:customCss
        {applyCustomCss}
        {microTweaks}
        {clearAllMicro}
        bind:editMode
        {exportCssRules}
        {onImportCssRules}
      />
      <ModelTab
        tab={settingsTab}
        {providers}
        {configs}
        {activeConfigId}
        {configLabel}
        {manageConfig}
        {newConfig}
        {deleteConfig}
        bind:providerId
        bind:protocol
        bind:autoSuffix
        {onProviderChange}
        bind:baseUrl
        bind:apiKey
        {typingHint}
        {clearKey}
        bind:configName
        bind:model
        {savedModels}
        bind:modelParams
        {fetchModels}
        bind:capabilities
        {autoSave}
        confirm={confirmAsk}
      />
      <RolesTab tab={settingsTab} rolesShown={true} {configs} {configLabel} bind:roles {autoSave} />
      <ToolsTab tab={settingsTab} builtin={toolsBuiltin} external={toolsExternal} onToggle={toggleTool} />
      <MemoryTab tab={settingsTab} />
      <SkillsTab tab={settingsTab} skills={skillsData} roots={skillsRoots} loading={skillsLoading} confirm={confirmAsk} on:reload={loadSkills} />
      <McpTab tab={settingsTab} servers={mcpServers} settingsPath={mcpSettingsPath} saveMcp={(srv, original) => mcpAction('save', original || null, srv)} on:action={(e) => mcpAction(e.detail.action, e.detail.name, e.detail.server)} on:reload={loadMcp} />
      <ExtTab
        tab={settingsTab}
        {extMsg}
        {builtInExts}
        {thirdPartyExts}
        {extInfo}
        {loadExt}
        {openExt}
        {extTip}
        {extIcon}
        {toggleExt}
        {promoteExt}
        {discardExt}
        {removeExt}
        {gitRuntime}
        {gitSourceLabel}
        {loadGitRuntime}
        {androidRuntime}
        {androidProbing}
        {loadAndroidRuntime}
        {sandboxInfo}
        {sandboxProbe}
        {sandboxProbeBusy}
        {runSandboxProbe}
        {sandboxProbeTip}
        {openMaker}
      />

      <ScheduleTab tab={settingsTab} workspace={workspace} recentWorkspaces={recentWorkspaces} sessions={sessions} currentSessionId={currentSessionId || ''} language={uiLanguage} on:open-session={(e) => openScheduleSession(e.detail.id)} />
      <DataTab tab={settingsTab} />
      <AboutTab tab={settingsTab} version={appVersion?.version || ''} />

        </div>
      </div>
    </div>
  </div>
{/if}

<CtxPickerModal
  bind:open={ctxPickerOpen}
  bind:ctxTab
  bind:ctxQuery
  {ctxSessionsLoading}
  {ctxSessions}
  {ctxLoading}
  {ctxFiles}
  {ctxMsg}
  {loadCtxSessions}
  {pickCtxSession}
  {pickCtxFile}
/>

<RenameModal modal={renameModal} on:close={() => (renameModal = null)} on:submit={submitRename} />
<BgTasksModal
  bind:open={bgTasksModalOpen}
  tasks={bgTaskPanelRows}
  onKill={killBgTask}
  onDismiss={dismissBgTask}
  onOpenTab={openBgTaskTab}
/>
<SubagentModal
  bind:open={subagentPanelOpen}
  rows={subagentPanelRows}
  {subagentStatusText}
  {fmtSubagentTime}
  {openSubagentTab}
  {cancelSubagent}
  {dismissSubagentDispatch}
/>
<FoldersModal bind:foldersModal {foldersMsg} {workspace} {workspaceFolders} {foldersBusy} {addWorkspaceFolder} {removeWorkspaceFolder} />
<ComputerModal
  open={computerPanelOpen}
  {computerLog}
  {computerOpenShots}
  {shotPathOf}
  {toggleComputerShot}
  {closeComputerPanel}
/>
<ConfirmModal
  modal={confirmModal}
  on:answer={(e) => {
    const resolve = confirmModal && confirmModal.resolve;
    confirmModal = null;
    if (resolve) resolve(e.detail);
  }}
/>
{#if pluginMakerOpen}
  <PluginMakerModal onCreate={createPluginSession} uiOps={uiOpsManifest()} on:close={() => (pluginMakerOpen = false)} />
{/if}

<ModelPicker
    open={modelModalOpen}
    models={fetchedModels}
    saved={savedModels}
    on:close={() => (modelModalOpen = false)}
    on:toggle={(e) => toggleModel(e.detail)}
    on:selectall={selectAllModels}
    on:selectnone={selectNoModels}
  />

<ImagePreview src={previewImageModal} on:close={() => (previewImageModal = null)} />

<StatsModal bind:statsModal bind:statsTab {fmtTokUnit} {fmtMs} />

{#if galaxyOpen}
  <!-- 记忆库星云：光点 = 会话；搜索 = 向量检索过滤 -->
  <Galaxy currentSessionId={currentSessionId || ''} on:close={() => (galaxyOpen = false)} on:open={openSessionFromGalaxy} />
{/if}

</div>

<style>

  .app {
    display: flex;
    height: 100vh;
    position: relative;
    z-index: 1;
  }
  /* —— 背景壁纸层：fixed 铺满，压在内容之下；开启后主要表面改半透明透出壁纸 —— */
  .wallpaper {
    position: fixed;
    inset: 0;
    z-index: 0;
    background-size: cover;
    background-position: center;
    background-repeat: no-repeat;
    pointer-events: none;
  }
  .wallpaper-video {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  :global(body.has-wallpaper) .chat-head {
    /* 顶栏不铺底（2026-12-07 与左侧边栏同一口径）：背景声明只留 .chat-head 一处，
       否则微调改背景会被这条更高优先级的规则盖掉、看起来“改了没区别” */
    border-bottom-color: color-mix(in srgb, var(--g4) 30%, transparent);
  }
  /* 上下文明细卡是浮层，跟模型/思考下拉同一块浮层底（--glass-float 80%）：
     之前被并进上面这组 66% 的正文面板，壁纸下比旁边的下拉透一大截（2026-11-25 用户实锤） */
  /* 右侧产物/预览面板：整块 g0 实色，之前漏了壁纸半透明，表现为"改了内部元素透明度还是黑" */
  :global(body.has-wallpaper) .right-panel {
    background: color-mix(in srgb, var(--g0) 80%, transparent);
    border-left-color: color-mix(in srgb, var(--g4) 30%, transparent);
  }
  /* 预览内容不铺底（2026-12-08）：壁纸模式下也不再给 .rp-preview 补 80% 底，
     文字/代码直接落在面板玻璃上，与对话里的代码块同一口径 */
  /* 侧栏收起时展开按钮浮在左上角，标题要让位，否则两者叠在一起 */
  .chat.side-collapsed .chat-head {
    padding-left: 60px;
  }
  .sidebar-restore {
    position: absolute;
    left: 12px;
    top: 12px;
    z-index: 25;
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 7px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
  }
  .sidebar-restore:hover {
    color: var(--g7);
    background: transparent;
  }
  .sidebar-restore:active {
    color: var(--sel-fg);
    background: transparent;
  }
  .sidebar-restore svg {
    width: 18px;
    height: 18px;
  }
  .chat {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    position: relative;
  }
  /* 拖拽文件进聊天列的提示层（2026-11-01）：只做视觉，pointer-events 必须为 none，
     否则它会自己成为 drop 目标、把投放事件吃掉 */
  .drop-veil {
    position: absolute;
    inset: 8px;
    z-index: 45;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 2px dashed color-mix(in srgb, var(--g5) 70%, transparent);
    border-radius: 14px;
    background: var(--glass-float);
    color: var(--g7);
    font-size: 15px;
    pointer-events: none;
  }
  /* 2026-12-08 用户：改成输入框右上方的小圆箭头——无底色、圆形描边 */
  .jump-bottom {
    position: absolute;
    bottom: calc(var(--chat-footer-h, 118px) + 10px);
    right: 40px;
    z-index: 6;
    width: 30px;
    height: 30px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    border: 1px solid var(--settings-nav-line);
    background: transparent;
    color: var(--g6);
    cursor: pointer;
  }
  .jump-bottom:hover {
    border-color: var(--g5);
    color: var(--g7);
  }
  .jump-bottom svg {
    width: 16px;
    height: 16px;
  }
  .ctx-card-foot {
    margin-top: 10px;
    padding-top: 8px;
    border-top: 1px solid var(--g2);
    color: var(--g5);
    font-size: 11px;
  }
  .chat-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 12px 20px;
    border-bottom: 1px solid var(--g3);
    /* 2026-12-07 用户：顶栏改全透明，壁纸/页面底色直接透出 */
    background: transparent;
    /* 无边框壳：头部空白处可拖拽移动窗口（data-tauri-drag-region 已加） */
    -webkit-app-region: drag;
  }
  /* 微调模式让出拖拽区（2026-11-12 用户：顶栏右击没反应）：
     -webkit-app-region:drag 的区域 Chromium 不分发鼠标事件——连右键都被窗口拖拽吞掉，
     打开微调时临时改成 no-drag，右击才能选中顶栏本身；退出微调即恢复拖动 */
  .app.micro-on .chat-head {
    -webkit-app-region: no-drag;
  }
  .chat-head button, .chat-head input, .chat-head .plug-chip {
    -webkit-app-region: no-drag;
  }
  /* 窗口控制按钮组（─/▢/✕）：纯文字 tooltip，hover 才显底色 */
  .win-ctrls {
    display: flex;
    align-items: center;
    gap: 2px;
    margin-left: 4px;
  }
  .win-btn {
    width: 30px;
    height: 30px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--g5);
  }
  .rp-win-gap { width: 8px; flex: none; }
  /* 右栏 tabs 行里的窗口按钮：.rp-tabs button 的特异性(0,1,1)会压过 .win-btn(0,1,0)，
     把 padding 撑坏、图标缩成小不点——这里用更高特异性钉死尺寸 */
  .rp-tabs .win-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .rp-tabs .win-btn svg {
    width: 17px;
    height: 17px;
  }
  .win-btn:hover {
    background: transparent;
    border-color: transparent;
    color: var(--g7);
  }
  .win-close:hover {
    background: #c42b1c;
    color: #fff;
  }
  /* 无边框边缘拉伸热区：四边 6px + 四角 10px 见方，fixed 贴着视口边缘 */
  .win-rz { position: fixed; z-index: 900; }
  .win-rz-n { top: 0; left: 10px; right: 10px; height: 6px; cursor: ns-resize; }
  .win-rz-s { bottom: 0; left: 10px; right: 10px; height: 6px; cursor: ns-resize; }
  .win-rz-w { left: 0; top: 10px; bottom: 10px; width: 6px; cursor: ew-resize; }
  .win-rz-e { right: 0; top: 10px; bottom: 10px; width: 4px; cursor: ew-resize; }
  .win-rz-nw { top: 0; left: 0; width: 10px; height: 10px; cursor: nwse-resize; }
  .win-rz-ne { top: 0; right: 0; width: 10px; height: 10px; cursor: nesw-resize; }
  .win-rz-sw { bottom: 0; left: 0; width: 10px; height: 10px; cursor: nesw-resize; }
  .win-rz-se { bottom: 0; right: 0; width: 10px; height: 10px; cursor: nwse-resize; }
  .head-main {
    min-width: 0;
  }
  .chat-title {
    font-size: 15px;
    font-weight: 650;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .head-side {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .chat-main {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
  }
  .head-btn {
    width: 32px;
    height: 30px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 8px;
    color: var(--g5);
    cursor: pointer;
    flex: none;
  }
  .head-btn svg {
    width: 19px;
    height: 19px;
  }
  .head-btn:hover {
    color: var(--g7);
    background: transparent;
    border-color: transparent;
  }
  .head-btn.active {
    /* 顶栏开关（终端/右侧栏）：选中=橙色高亮，无描边无底色（2026-11-12 用户拍板）；
       底色口径下铺 --sel-bg（默认透明） */
    color: var(--sel-fg);
    border-color: transparent;
    background: var(--sel-bg);
  }
  /* —— 右侧栏：产物 / 预览 —— */
  .right-panel {
    flex: none;
    position: relative;
    display: flex;
    flex-direction: column;
    background: var(--glass-panel);
    border-left: 1px solid var(--g3);
    min-height: 0;
  }
  /* 左缘拖拽调宽手柄：从面板左缘起算，不向左探出遮挡主对话区滚动条 */
  .rp-resize {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 6px;
    cursor: col-resize;
    z-index: 6;
    touch-action: none;
  }
  .right-panel.resizing {
    border-left-color: var(--g5);
  }
  .rp-tabs {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--g3);
    position: relative; /* 溢出滑杆的锚点 */
  }
  /* 常驻后台的扩展 iframe（扩展间通信要用；不显示但保持运行） */
  .ext-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    border: 0;
    opacity: 0;
    pointer-events: none;
    left: -9999px;
  }
  /* 021 组件总线：UI 扩展面板（iframe 插槽；与产物面板同构，但不共用滚动容器） */
  .ext-panel {
    width: 460px;
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--glass-panel);
    border-left: 1px solid var(--g3);
    min-height: 0;
  }
  .ext-title {
    color: var(--g7);
    font-size: 13px;
    margin-right: 2px;
  }
  .ext-frame {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: none;
    /* 透明：插件把 body 背景改成全透明时，让外层面板的底色/壁纸透上来，
       而不是被 iframe 元素自己那层实色挡住 */
    background: transparent;
  }
  .ext-panel .rp-tabs {
    flex-wrap: nowrap;
  }
  .rp-tabs button {
    padding: 5px 14px;
    border-radius: 7px;
    border: none;
    background: transparent;
    color: var(--g5);
    font-size: 13px;
    cursor: pointer;
    transition: background 0.15s ease, color 0.15s ease;
  }
  .rp-tabs button:hover {
    color: var(--g7);
    background: transparent;
  }
  .rp-tabs button.active {
    /* 页签激活（2026-11-12 选中口径统一）：背景高亮口径铺 --sel-bg；文字高亮口径
       走下面的 :not([data-sel=bg]) 段（描边橙字无底色） */
    background: var(--sel-bg);
    color: var(--sel-fg);
    font-weight: 600;
  }
  /* —— 右侧边栏：统一标签页（2026-10-01）—— */
  .rp-tabstrip {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    flex: 0 1 auto; /* 条随内容收缩，+ 号贴着最后一个标签；标签多了内部横向滚动 */
    overflow-x: auto;
    scrollbar-width: none; /* 原生滚动条藏掉：它占布局会把标签顶起来；溢出指示用自绘滑杆压在边框线上 */
  }
  .rp-tabstrip::-webkit-scrollbar {
    display: none;
  }
  /* 自绘滑杆（就在分隔线中间加根很细的，别把标签顶上去）：2px 蓝细发光条（对齐 Token/费用 .glide-bar），7px 命中区 */
  .rp-strip-track {
    position: absolute;
    left: 10px; /* 对齐 .rp-tabs 左 padding；宽度由测量写入 */
    bottom: -3px;
    height: 7px;
    z-index: 2;
    cursor: grab;
    touch-action: none;
  }
  .rp-strip-track:active {
    cursor: grabbing;
  }
  .rp-strip-thumb {
    display: block;
    height: 2px;
    margin-top: 2.5px;
    border-radius: 99px;
    background: linear-gradient(90deg, #8ab0f5 0%, #5680d4 52%, #4269ba 100%);
    box-shadow: 0 1px 6px rgba(74, 114, 196, 0.32);
    transition: filter 0.16s ease, box-shadow 0.16s ease;
  }
  :global([data-theme='dark']) .rp-strip-thumb {
    background: #96beff;
    box-shadow: 0 0 8px rgba(122, 166, 255, 0.85);
  }
  .rp-strip-track:hover .rp-strip-thumb {
    filter: brightness(1.1);
  }
  .rp-tab {
    display: inline-flex !important;
    align-items: center;
    justify-content: center; /* 图标+文字整组居中（2026-11-22 用户：文字一直居中，别因 × 有无忽左忽右） */
    gap: 4px;
    padding: 4px 18px 4px 10px !important;
    width: 120px;
    height: 26px; /* 统一高度：中文/英文行高不同曾致 26.7/24.7 一大一小（真机实测） */
    flex: none; /* 固定宽：不随标签个数/面板宽/字数变（「就一直不变」） */
    position: relative; /* × 绝对定位贴右缘，不挤内容 */
  }
  .rp-tab .rp-tab-ico {
    width: 14px;
    height: 14px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .rp-tab .rp-tab-ft :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .rp-tab .rp-tab-title {
    flex: 0 1 auto; /* 不吃满余量：整组才居得中；超长仍省略 */
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
    line-height: 16px; /* 两类文字行高统一，高度才齐 */
  }
  .rp-tab .rp-tab-x {
    position: absolute;
    right: 2px;
    top: 50%;
    transform: translateY(-50%);
    color: var(--g4);
    font-size: 13px;
    line-height: 1;
    padding: 1px 3px;
    border-radius: 4px;
  }
  .rp-tab .rp-tab-x:hover {
    color: var(--g7);
    background: transparent;
  }
  /* 网页标签页式描边（2026-11-22）——**只作用于文字高亮口径**（:not([data-sel=bg])）：
     背景高亮口径维持原样（激活铺 --sel-bg、悬浮铺 veil、无描边），两种口径各自成立。
     特异压过 .rp-tabs button(:hover) 的底色——+/↻/窗口键不在 .rp-tabstrip 里不受影响 */
  :root:not([data-sel=bg]) .rp-tabstrip .rp-tab {
    border: 1px solid var(--g3);
    background: transparent;
  }
  :root:not([data-sel=bg]) .rp-tabstrip .rp-tab:hover {
    border-color: var(--g4);
    background: transparent;
  }
  :root:not([data-sel=bg]) .rp-tabstrip .rp-tab.active {
    border-color: var(--sel-line);
    background: transparent;
  }
  .rp-add-wrap {
    position: relative;
    flex: none;
    display: inline-flex;
  }
  .rp-add {
    padding: 3px 10px !important;
    font-size: 16px;
    line-height: 1.2;
  }
  .rp-add-menu {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    z-index: 30;
    min-width: 168px;
    display: flex;
    flex-direction: column;
    padding: 4px;
    background: var(--glass-float);
    border: 1px solid var(--g3);
    border-radius: 8px;
    box-shadow: 0 10px 26px rgb(0 0 0 / 45%);
  }
  .rp-add-menu button {
    display: flex !important;
    align-items: center;
    gap: 8px;
    padding: 7px 10px !important;
    border-radius: 6px;
    color: var(--g6);
    font-size: 12.5px;
    text-align: left;
    white-space: nowrap;
  }
  .rp-add-menu button:hover {
    background: transparent;
    color: var(--g7);
  }
  .rp-add-menu svg {
    width: 15px;
    height: 15px;
    flex: none;
  }
  .rp-add-empty {
    padding: 7px 10px;
    color: var(--g5);
    font-size: 12px;
  }
  /* 面板容器：一标签一 pane，隐藏的 display:none（iframe 常驻不重载，状态不丢） */
  .rp-pane {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow-y: auto;
    overflow-anchor: none;
    /* 横向滚动只留给预览里的内容容器（xlsx/pptx 等），外层不再出第二条横滑杆 */
    overflow-x: hidden;
  }
  .rp-pane.hidden {
    display: none;
  }
  /* 标签全关掉后的「打开标签页」选择页（太紧凑 → 撑满面板宽度） */
  .rp-open {
    margin: auto;
    text-align: center;
    /* 关键：margin:auto 下容器是收缩宽度，卡片只有内容那么宽（真机实测"还是很紧凑"）；
       撑满（限宽 480）让两列卡片真正变大 */
    width: 100%;
    max-width: 480px;
    padding: 0 14px;
    /* width:100% 再加左右 padding 会撑出面板，右侧那列卡片被裁掉 */
    box-sizing: border-box;
  }
  .rp-open-title {
    font-size: 17px;
    font-weight: 600;
    color: var(--g7);
    margin-bottom: 8px;
  }
  .rp-open-sub {
    font-size: 13px;
    color: var(--g5);
    margin-bottom: 22px;
  }
  /* 2026-12-09：合并成一张统一大框 + 行间 1px 分隔线（对齐 .g-box / .git-box） */
  .rp-open-list {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    overflow: hidden;
  }
  .rp-open-row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 11px 14px;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--g6);
    font-size: 13.5px;
    text-align: left;
    cursor: pointer;
    transition: color 0.16s ease;
  }
  .rp-open-row + .rp-open-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 14px;
    right: 14px;
    height: 1px;
    background: var(--settings-nav-line);
    opacity: 0.55;
    pointer-events: none;
  }
  .rp-open-row:hover {
    background: transparent;
    color: var(--g7);
  }
  .rp-open-row svg {
    width: 20px;
    height: 20px;
    flex: none;
  }
  .rp-refresh {
    background: transparent;
    border: none;
    color: var(--g5);
    font-size: 15px;
    cursor: pointer;
    padding: 2px 8px;
    border-radius: 5px;
  }
  .rp-refresh:hover {
    color: var(--g7);
    background: transparent;
  }
  .rp-body {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow-y: auto;
    overflow-anchor: none;
    overflow-x: hidden;
    padding: 8px;
    display: flex;
    flex-direction: column;
  }
  .rp-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.7;
    padding: 0 16px;
  }
  /* 微调回执 toast：底部居中、不挡点击、1.6s 自动消失 */
  .toast {
    position: fixed;
    left: 50%;
    bottom: 30px;
    transform: translateX(-50%);
    /* 记忆星图是 z-300 的全屏层：微调回执要能浮在它上面 */
    z-index: 390;
    padding: 7px 14px;
    border-radius: 8px;
    background: var(--glass-float);
    border: 1px solid var(--g3);
    border-left: 2px solid var(--g6);
    color: var(--g7);
    font-size: 12.5px;
    box-shadow: 0 8px 24px var(--overlay);
    pointer-events: none;
  }
  .chat-body {
    flex: 1;
    overflow-y: auto;
    overflow-anchor: none;
    /* 右侧让出 4px，避开无边框窗口右缘拉伸热区 (.win-rz-e) 与右面板左缘，保证 6px 滚动条可直接拖动 */
    margin-right: 4px;
    /* 2026-12-04 用户：输入框与正文左边界对齐——滚动条槽常驻，消息列宽永远扣 15px，
       输入框按同一列宽定位，不会因为有没有滚动条左右跳 */
    scrollbar-gutter: stable;
    padding: 20px 0 170px; /* 底部留出悬浮输入框 + 改动条的高度，最后一条消息不被遮挡 */
    /* 长会话性能（2026-10-07 真机实测：7000+ 条消息的会话，拖侧栏调宽每帧 120ms+，
       卡成一帧一顿）：这里**不能**用 flex 列——flex 子项不认 contain-intrinsic-size，
       被 content-visibility 跳过的消息会按 0 高度占位，滚动条直接废掉。改 block 布局，
       gap 用相邻 margin 补；空态（没有消息）才临时切回 flex 居中。 */
    display: block;
    /* 输入框保持透明时，滚到底的消息要「自己」消失，而不是靠一层页面底色盖住
       （2026-12-07：后者在浅色壁纸下是一整条白带，且伪元素没法被微调选中）。
       用 mask 让文字在输入框上方淡出：
       - 起点 = 底部内容留白（休息态最后一条完全不受影响）
       - 终点 = 输入框顶边（footer 高 − 12px 顶内边距）
       - 最右 24px 竖条保持不透明，否则滚动条会跟着一起淡掉（两层 mask 取并集）
       高度变量由 fitChatBottom 挂在 .chat-main 上（本元素继承；未跑脚本时用 128px 兜底）。 */
    -webkit-mask-image: linear-gradient(
        to bottom,
        #000 0,
        #000 calc(100% - max(170px, var(--chat-footer-h, 128px) + 24px)),
        transparent calc(100% - var(--chat-footer-h, 128px) + 12px),
        transparent 100%
      ),
      linear-gradient(to right, transparent calc(100% - 24px), #000 calc(100% - 24px));
    mask-image: linear-gradient(
        to bottom,
        #000 0,
        #000 calc(100% - max(170px, var(--chat-footer-h, 128px) + 24px)),
        transparent calc(100% - var(--chat-footer-h, 128px) + 12px),
        transparent 100%
      ),
      linear-gradient(to right, transparent calc(100% - 24px), #000 calc(100% - 24px));
    mask-composite: add;
  }
  .chat-body > :global(*) + :global(*) {
    margin-top: 14px; /* 原 flex gap: 14px 的等价物 */
  }
  .chat-body:has(> :global(.empty-hint)) {
    display: flex; /* 空态：没有消息，flex 居中不影响 content-visibility 的收益 */
  }
  /* —— 成熟化图标体系：单色线性，尺寸统一 —— */
  .nav-ico {
    width: 16px;
    height: 16px;
    flex: none;
  }
  .settings-nav button {
    display: flex;
    align-items: center;
    gap: 9px;
  }
  /* {@html} 注入的 span 不带作用域类，必须 :global（同入下输入框浮层那个坑） */
  :global(.user-text .ref) {
    /* 引用高亮走独立的 --ref-fg（{@html} 的 span 不带作用域类）
       2026-12-06 橙转蓝：原暖橙改为蓝 */
    color: var(--ref-fg);
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--ref-fg) 45%, transparent);
    text-underline-offset: 2px;
  }
  /* ⚠️ markdown 是 {@html} 运行时生成的，元素上没有 Svelte 作用域类：
     所有 md-* 选择器必须用 :global()，否则会被编译器当「未使用选择器」整段裁掉
     （2026-10-30 实测：md 样式在构建产物里一条都没有，代码块/表格一直吃浏览器默认样式）。 */
  :global(.content > :first-child) {
    margin-top: 0;
  }
  .select-bar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 24px;
    border-top: 1px solid var(--g2);
    background: transparent;
    font-size: 12.5px;
    color: var(--g6);
  }
  .select-flex {
    flex: 1;
  }
  .select-del {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--tint-red-fg);
  }
  .select-del svg {
    width: 14px;
    height: 14px;
    flex: none;
  }
  /* 失败行的「重试」按钮：清服务端暂停标记，下轮收尾再试（2026-11-10） */
  /* —— 工具行：一行一个动作，点开才是参数/结果 —— */
  /* 可点主语（ZCode 式）：悬停亮起+下划线，提示「点一下侧栏预览」 */
  /* 文件编辑行的增删统计（write_file/edit_file 结果前缀 [pawch-diff +A -D]） */
  /* 文件名固定一行，放不下就省略：文件名长度不再把文件条撑成两行 */
  /* 解码兜底的文件条是按钮（点击系统播放器打开）：重置按钮外观，hover 提亮 */

  /* 基线陈旧警告（顶层目录被挪走造成的幽灵删除）：与 git-missing-note 同一只警示色，不带底边——它挂在清单上方，不是把横幅顶掉 */
  .rv-warn {
    margin: 8px 10px 0;
    padding: 8px 10px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--tint-orange-fg);
    background: color-mix(in srgb, var(--tint-orange-fg) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--tint-orange-fg) 35%, transparent);
    border-radius: 6px;
  }
  .rv-menu-back {
    position: fixed;
    inset: 0;
    z-index: 90;
  }
  .rv-menu {
    position: fixed;
    z-index: 91;
    min-width: 132px;
    background: var(--glass-float);
    border: 1px solid var(--g3);
    border-radius: 8px;
    box-shadow: 0 10px 30px var(--overlay);
    padding: 4px;
    display: flex;
    flex-direction: column;
  }
  .rv-menu button {
    background: transparent;
    border: none;
    color: var(--g7);
    font-size: 12.5px;
    font-family: inherit;
    text-align: left;
    padding: 6px 9px;
    border-radius: 5px;
    cursor: pointer;
  }
  .rv-menu button:hover {
    background: transparent;
  }
  .rv-menu-sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--g3);
  }
  /* —— 子代理（2026-10-20 第 2 轮；主区圆胶囊 + 居中小弹窗，不落侧边栏）—— */
  .strip-chiprow {
    display: flex;
    justify-content: center;
    align-items: center;
    gap: 8px;
    padding: 0 16px 6px;
  }
  /* 可收起的 chip：整颗是一枚胶囊，左边按钮开面板、右边 × 收起 */
  .chip-pill {
    display: inline-flex;
    align-items: center;
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 999px;
  }
  .chip-pill .subagent-chip,
  .chip-pill .computer-chip,
  .chip-pill .bg-task-chip {
    background: transparent;
    border: 0;
    padding-right: 4px;
  }
  .chip-x {
    background: none;
    border: 0;
    color: var(--g5);
    font-size: 13px;
    line-height: 1;
    padding: 2px 9px 2px 0;
    cursor: pointer;
    /* × 字形视觉中心偏上 1px，往下降一点和胶囊里的文字对齐 */
    position: relative;
    top: 1px;
  }
  .chip-x:hover {
    color: var(--tint-red-fg);
  }
  .subagent-chip,
  .computer-chip,
  .bg-task-chip {
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 999px;
    color: var(--g6);
    font-size: 11px;
    padding: 2px 10px;
    cursor: pointer;
  }
  .subagent-chip:hover,
  .computer-chip:hover,
  .bg-task-chip:hover {
    color: var(--tint-blue-fg);
    border-color: var(--tint-blue-fg);
  }
  .subagent-badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 11px;
  }
  /* 状态只用文字颜色区分，不铺底色（完成/进行中尤其不要背景块） */
  .subagent-badge.queued {
    color: var(--tint-amber-fg, #e6c84a);
  }
  .subagent-badge:global(.running) {
    color: var(--tint-blue-fg);
  }
  .subagent-badge.done {
    color: var(--tint-green-fg);
  }
  .subagent-badge.cancelled {
    color: var(--g5);
  }
  .subagent-badge.timeout,
  .subagent-badge.error {
    color: var(--tint-red-fg);
  }
  /* —— 输入区：悬浮在对话区底部（无分隔线，消息从其下方穿过）—— */
  .chat-input {
    position: absolute;
    bottom: 0;
    /* 左右各让 14px（输入框离侧边栏/边缘左右间隔对称）；
       右侧 14px 同时给聊天区滚动条留位——输入框是悬浮层，滑条从背后穿过 */
    left: 14px;
    /* 右侧 14 + 15（对话区滚动条槽）= 输入框与消息正文同一条中线 */
    right: 29px;
    z-index: 5;
    padding: 12px 0 16px;
    background: transparent;
    pointer-events: none; /* 空白区域点击穿透到底下的消息 */
  }
  /* 能力弹窗开着时抬升输入区层级，避免回到底部按钮(6)等小浮层压到弹窗遮罩上 */
  .chat-input.ability-open {
    z-index: 30;
  }
  /* 2026-12-07：输入框保持透明，但上滑的消息不能直接透到框里和文字叠在一起。
     遮挡层（::before 页面底色渐变）已撤——浅色壁纸下它是一条白带，且伪元素不能被
     微调选中；改为给 .chat-body 加 mask，让消息文字自己在输入框上方淡出（见 .chat-body）。 */
  .chat-input > * {
    pointer-events: auto;
    position: relative;
    z-index: 1;
    width: 100%;
    max-width: 820px;
    margin-left: auto;
    margin-right: auto;
    padding-left: 0;
    padding-right: 0;
    box-sizing: border-box;
  }
  .composer {
    /* 2026-12-04 用户：输入框背景全透明、描边 3px
       左右 15px = 消息正文的 24px 内边距 − 3px 边框 − 6px 输入区文字内边距 */
    background: transparent;
    border: 3px solid var(--g4);
    border-radius: 16px;
    padding: 6px 15px 10px;
    transition: border-color 0.15s, box-shadow 0.15s;
    box-shadow: none;
  }
  .composer:focus-within {
    /* 2026-12-04 用户：选中态不再加/换描边 */
    box-shadow: none;
  }
  /* 编辑并重发：输入框顶部的「正在编辑」条 */
  .composer-edit-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 2px 6px;
    font-size: 12px;
    color: var(--brand-text);
    position: relative;
  }
  /* 编辑提示下面一条分隔线：左右各缩进，长度不及两侧（同设置页分隔线口径） */
  .composer-edit-bar::after {
    content: "";
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: 0;
    height: 1px;
    background: var(--settings-nav-line);
  }
  .composer-edit-ico {
    width: 14px;
    height: 14px;
    color: var(--ref-fg);
    flex: none;
  }
  .composer-edit-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .composer-edit-cancel {
    flex: none;
    border: 1px solid color-mix(in srgb, var(--brand-text) 45%, transparent);
    background: transparent;
    color: var(--brand-text);
    border-radius: 999px;
    padding: 2px 10px;
    font-size: 11.5px;
    cursor: pointer;
  }
  .composer-edit-cancel:hover {
    background: color-mix(in srgb, var(--brand-text) 12%, transparent);
  }
  /* 设置分区（左导航 + 内容区） */
  .settings-modal {
    width: 880px;
    max-width: 94vw;
    /* 固定中等高度：切换设置页不跳动，同时避免高分屏底下空一大块 */
    height: min(672px, 86vh);
    /* 2026-12-06 用户：全部面层统一 80% */
    background: var(--glass-float);
  }
  /* 设置弹窗统一「描边无底色」v2（2026-11-11 用户复审定稿）：
     全部按钮/输入框透明底+灰描边——主按钮也不加橙（只保留字重），品牌橙不进设置弹窗；
     选中态=描边加深、不填色；描边整体 1.5px。红色只留给危险动作的文字与描边。 */
  .settings-modal :global(.btn),
  .settings-modal :global(.btn.ghost),
  .settings-modal :global(.btn.primary),
  .settings-modal :global(.btn.danger) {
    background: transparent;
    border: 1.5px solid var(--g3);
    color: var(--g7);
    filter: none;
  }
  .settings-modal :global(.btn.primary) {
    font-weight: 620;
  }
  .settings-modal :global(.btn:hover) {
    background: transparent;
    border-color: var(--g5);
  }
  .settings-modal :global(.btn.danger),
  .settings-modal :global(.btn.ghost.danger) {
    color: var(--tint-red-fg);
    border-color: color-mix(in srgb, var(--tint-red-fg) 45%, var(--g3));
  }
  .settings-modal :global(.btn.danger:hover) {
    border-color: var(--tint-red-fg);
  }
  /* 选中态（主题三选/分段开关）：描边加深，不填色 */
  .settings-modal :global(.theme-opt) {
    border: 1.5px solid var(--g3);
  }
  .settings-modal :global(.btn.active),
  .settings-modal :global(.theme-opt),
  .settings-modal :global(.theme-opt:hover) {
    background: transparent;
  }
  .settings-modal :global(.btn.active) {
    /* 选中口径（2026-12-02 两态）：文字高亮=橙字+浅橙描边；底色模式描边置空铺 --sel-bg。
       这条特异性高于组件内同规则，口径变量本身全局一致 */
    border-color: var(--sel-line);
    background: var(--sel-bg);
    color: var(--sel-fg);
    font-weight: 650;
  }
  .settings-modal :global(.theme-opt.active) {
    /* 主题/选中样式这类选项钮：选中要描边（2026-11-12 用户拍板），浅橙同调 */
    border-color: var(--sel-line);
    background: var(--sel-bg);
    color: var(--sel-fg);
    font-weight: 650;
  }
  /* 输入类：透明底 + 1.5px 描边；焦点只加深描边，不发光 */
  .settings-modal :global(.field input),
  .settings-modal :global(.field select),
  .settings-modal :global(.field textarea) {
    background: transparent;
    border: 1.5px solid var(--g3);
  }
  .settings-modal :global(.field input:focus),
  .settings-modal :global(.field select:focus),
  .settings-modal :global(.field textarea:focus) {
    border-color: var(--g6);
    box-shadow: none;
  }
  /* 胶囊 chip（模型区/记忆约定页签）：透明底 + 1.5px；选中=描边加深 */
  .settings-modal :global(.chip) {
    background: transparent;
    border: 1.5px solid var(--g3);
  }
  .settings-modal :global(.chip.active) {
    /* 记忆约定等 chip：选中要描边（2026-11-12 用户拍板），浅橙同调 */
    border-color: var(--sel-line);
    background: var(--sel-bg);
    color: var(--sel-fg);
    font-weight: 650;
  }
  /* 微调/CSS 编辑器文本域同规则 */
  .settings-modal :global(textarea.agents-editor) {
    background: transparent;
    border: 1.5px solid var(--g3);
    border-radius: 9px;
  }
  .settings-modal :global(textarea.agents-editor:focus) {
    border-color: var(--g6);
    box-shadow: none;
    outline: none;
  }
  /* 数据页图标按钮与路径框：hover/focus 不再变橙 */
  .settings-modal :global(.icon-btn) {
    background: transparent;
  }
  .settings-modal :global(.icon-btn:hover) {
    background: transparent;
    color: var(--g7);
    border-color: transparent;
  }
  .settings-modal :global(.path-input input:focus) {
    border-color: var(--g6);
  }
  /* 模型列表卡片去底色；当前模型卡片=描边加深，不再用品牌色 */
  .settings-modal :global(.model-card) {
    background: transparent;
  }
  .settings-modal :global(.model-card.cur) {
    border-color: var(--g5);
  }
  .settings-modal :global(.model-card.cur .model-name) {
    /* 当前模型名字用模型高亮色（原金色，2026-12-06 改蓝） */
    color: var(--model-cur);
    font-weight: 600;
  }
  .settings-modal :global(.act.on) {
    background: transparent;
    color: var(--g7);
  }
  .settings-body {
    display: flex;
    gap: 14px;
    flex: 1;
    min-height: 0;
  }
  .settings-nav {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 150px;
    flex-shrink: 0;
    align-self: flex-start;
    margin-top: 0;
    margin-left: 6px;
  }
  .settings-nav::before {
    content: "";
    position: absolute;
    left: 3px;
    top: 10px;
    bottom: 10px;
    width: 1px;
    background: rgba(0, 0, 0, 0.14);
    pointer-events: none;
  }
  :global([data-theme='dark']) .settings-nav::before {
    background: rgba(255, 255, 255, 0.10);
  }
  .settings-nav-glider {
    position: absolute;
    left: 2px;
    top: 0;
    z-index: 2;
    width: 3px;
    height: 16px;
    border-radius: 99px;
    pointer-events: auto;
    cursor: grab;
    touch-action: none;
    background: linear-gradient(180deg, #8ab0f5 0%, #5680d4 52%, #4269ba 100%);
    box-shadow:
      0 1px 6px rgba(74, 114, 196, 0.34),
      inset 0 1px 0 rgba(255, 255, 255, 0.45);
  }
  .settings-nav-glider::after {
    content: "";
    position: absolute;
    inset: -6px -8px;
  }
  .settings-nav-glider.dragging {
    cursor: grabbing;
    transition: none !important;
  }
  .settings-nav-glider.ready {
    transition: transform 0.28s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.16s ease;
  }
  :global([data-theme='dark']) .settings-nav-glider {
    width: 2.5px;
    height: 14px;
    margin-top: 1px;
    background: #96beff;
    box-shadow: 0 0 8px rgba(122, 166, 255, 0.85);
  }
  .settings-nav button {
    position: relative;
    text-align: left;
    padding: 9px 12px 9px 14px;
    border-radius: 8px;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
    font-size: 13px;
    transition: color 0.16s ease;
  }
  .settings-nav button:hover {
    /* 2026-12-04 用户：hover 不再铺白底，只提亮文字 */
    background: transparent;
    color: var(--g7);
  }
  .settings-nav button.active {
    background: var(--sel-bg);
    color: #163fa8;
    font-weight: 600;
  }
  :global([data-theme='dark']) .settings-nav button.active {
    color: #f4f7ff;
  }
  :global([data-sel='bg']) .settings-nav button.active {
    color: var(--sel-fg);
  }
  .settings-content {
    flex: 1;
    overflow-y: auto;
    overflow-anchor: none;
    padding: 0 6px 6px 4px;
    min-width: 0;
    /* 各分区之间留白，避免标题/说明/控件挤成一团 */
    display: flex;
    flex-direction: column;
    gap: 20px;
  }
  .mem-stats {
    font-size: 12px;
    color: var(--g6);
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .agents-editor {
    width: 100%;
    box-sizing: border-box;
    font-family: Consolas, 'Courier New', monospace;
    font-size: 12.5px;
    line-height: 1.7;
    background: var(--g1);
    color: var(--g7);
    border: 1px solid var(--g3);
    border-radius: 8px;
    padding: 12px 14px;
    resize: vertical;
  }
  .agents-editor:focus {
    outline: none;
    border-color: var(--g4);
  }
  /* MCP 插件分区 */
  .mcp-card {
    border: 1px solid var(--g3);
    border-radius: 10px;
    padding: 10px 12px;
  }
  .mcp-head {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    color: var(--g7);
  }
  .mcp-status {
    font-size: 11px;
    color: var(--g5);
  }
  .mcp-risk {
    font-size: 11px;
    color: var(--tint-yellow-fg);
    background: var(--tint-yellow-bg);
    border-radius: 4px;
    padding: 1px 6px;
  }
  .mcp-tools-list {
    font-size: 12px;
    color: var(--g6);
    display: flex;
    flex-direction: column;
    gap: 3px;
    margin: 6px 0;
  }
  .mcp-confirm {
    margin-top: 6px;
  }
  .mcp-risk-label {
    font-size: 12px;
    color: var(--g6);
  }
  .modal-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
  }
  /* 标题 + 刷新等操作靠左成组（刷新按钮原来被 space-between 挤到中间） */
  .mh-left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  /* —— 插件页（紧凑行——单行 + 开关，Git/沙箱并入「内置能力」，撤独立「运行状态」卡） ——
     plug-row / switch 一族样式已下沉 ui.css 全局：技能页、MCP 页（
     与插件页同形式）也在用，跨组件共用 */
  .wt-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 4px 2px 7px;
    margin: 0 0 6px;
    border: none;
    border-bottom: 1px solid var(--settings-nav-line);
    background: transparent;
    font-size: 12px;
    color: var(--g7);
  }
  .wt-info {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .wt-ico {
    color: var(--tint-blue-fg);
    font-size: 13px;
  }
  .wt-branch code {
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--g9);
  }
  .wt-base {
    color: var(--g5);
    font-size: 11px;
  }
  .wt-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }
  .wt-btn {
    height: 24px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1.25px solid color-mix(in srgb, var(--g7) 55%, transparent);
    background: transparent;
    color: var(--g7);
    font-size: 11.5px;
    cursor: pointer;
  }
  .wt-btn:hover:not(:disabled) {
    background: transparent;
    border-color: var(--g7);
    color: var(--g9);
  }
  .wt-btn:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .wt-btn.wt-merge {
    border-color: color-mix(in srgb, var(--tint-blue-fg) 55%, transparent);
    color: var(--tint-blue-fg);
  }
  .wt-btn.wt-merge:hover:not(:disabled) {
    border-color: var(--tint-blue-fg);
    color: var(--tint-blue-fg);
  }
  .wt-btn.wt-drop {
    border-color: color-mix(in srgb, var(--tint-red-fg) 55%, transparent);
    color: var(--tint-red-fg);
  }
  .wt-btn.wt-drop:hover:not(:disabled) {
    border-color: var(--tint-red-fg);
    color: var(--tint-red-fg);
  }
</style>


