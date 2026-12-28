// UI_OPS 统一动作注册表（从 App.svelte 拆出）：
// - 后端 SSE UI 指令（/api/ui/events）
// - 扩展宿主 API 桥（host 插件直接调用，perm 仅用于文档/清单展示）
// - 组合 subagentOps（子代理流补丁 / 安卓 / 电脑操作）

import { ApiError, apiDelete, apiGet, apiPost, apiPut } from '../api';
import { createSubagentOps, type SubagentOpsDeps, type UiOpEntry } from './subagentOps';

export type { UiOpEntry };

export interface UiOpsSessionItem {
  id: string;
  title?: string;
  [k: string]: unknown;
}

export interface UiOpsUsageSnapshot {
  ctx: { window?: number; [k: string]: unknown };
  api: Record<string, unknown>;
}

export interface UiOpsRightTab {
  key: string;
  kind: string;
  name?: string;
  title?: string;
}

export interface UiOpsState {
  browserOn: boolean;
  terminalOpen: boolean;
  customCss: string;
  flatSessions: UiOpsSessionItem[];
  sessions: UiOpsSessionItem[];
  currentSessionId: string;
  currentTitle: string;
  displayTitle: string;
  dockCp: { id?: string; [k: string]: unknown } | null;
  serverUsage: Record<string, UiOpsUsageSnapshot>;
  streams: Record<string, unknown>;
  usageBySession: Record<string, UiOpsUsageSnapshot>;
  ctxWindow: number;
  ctxUsage: Record<string, unknown>;
  apiTotals: Record<string, unknown>;
  sessionMsgs: Record<string, { id?: string; [k: string]: unknown }[]>;
  messages: unknown[];
  workspace: string;
  input: string;
  composerInputEl: HTMLTextAreaElement | null;
  features: Record<string, unknown>;
  roles: Record<string, unknown>;
  configs: { id: string; model?: string; [k: string]: unknown }[];
  gitRuntime: unknown;
  sandboxInfo: unknown;
  sandboxProbe: unknown;
  computerLogBySession: Record<string, unknown[]>;
}

export interface UiOpsDeps extends Omit<SubagentOpsDeps, 'getState'> {
  RP_BUILTIN: UiOpsRightTab[];
  getState: () => UiOpsState;
  setRightPanelOpen: (v: boolean) => void;
  setSidebarCollapsed: (v: boolean) => void;
  setTerminalOpen: (v: boolean) => void;
  openRightPanel: () => void;
  setSettingsOpen: (v: boolean) => void;
  setSettingsTab: (v: string) => void;
  applyThemeMode: (mode: 'system' | 'dark' | 'light') => void;
  setWallpaper: (v: string) => void;
  setWallpaperKind: (v: string) => void;
  saveUiPrefs: (immediate?: boolean) => void;
  migrateLegacyImageWallpaper: () => Promise<void>;
  rpOpenPanelByName: (name: string) => void;
  rpClosePanelByName: (name: string) => void;
  addRpTab: (tab: UiOpsRightTab) => void;
  closeRpTab: (key: string) => void;
  openPreviewTab: (path: string) => void;
  setGalaxyOpen: (v: boolean) => void;
  setCustomCss: (v: string) => void;
  applyCustomCss: () => void;
  startNewSession: () => Promise<void>;
  loadSession: (id: string) => Promise<void>;
  setCurrentTitle: (v: string) => void;
  loadSessions: () => void;
  forkSession: (id: string) => Promise<void>;
  undoCheckpoint: (cp: unknown) => Promise<void>;
  loadExt: () => Promise<void> | void;
  loadSettings: () => Promise<void> | void;
  loadSkills: () => Promise<void> | void;
  loadMcp: () => Promise<void> | void;
  loadBgTasks?: () => Promise<void> | void;
  wakeFromBgTask?: (sessionId: string, message: string) => Promise<void> | void;
  usageFromServer: (u: Record<string, unknown>) => UiOpsUsageSnapshot;
  setServerUsage: (v: Record<string, UiOpsUsageSnapshot>) => void;
  setUsageBySession: (v: Record<string, UiOpsUsageSnapshot>) => void;
  setCtxUsage: (v: Record<string, unknown>) => void;
  setApiTotals: (v: Record<string, unknown>) => void;
  curKey: () => string;
  pushMsg: (key: string, msg: Record<string, unknown>) => void;
  startCompactMarker?: (id: string, jobId: string, text: string) => void;
  settleCompactMarker: (id: string, jobId: string, text: string, state: string) => void;
  refreshSessionsAndDropStale: () => Promise<void>;
  extInitPayload: (ext: unknown) => unknown;
  filesTouchedInMessages: (msgs: unknown[], ws: string) => { path: string; [k: string]: unknown }[];
  setInput: (v: string) => void;
  normPath: (p: string) => string;
  applyWorkspace: (ws: string) => Promise<void>;
  tick: () => Promise<void>;
  resetComposerHeight: () => void;
  nextId: () => string;
  confirmAsk: (msg: string) => Promise<boolean>;
  putClipboard: (text: string) => Promise<void>;
  configLabel: (cfg: Record<string, unknown>) => string;
  toggleFeature: (key: string) => void;
  autoSave: (patch: Record<string, unknown>, delay?: number) => void;
  loadGitRuntime: (force?: boolean) => Promise<void>;
  loadSandboxInfo: (force?: boolean) => Promise<void>;
  runSandboxProbe: () => Promise<void>;
}

export function createUiOps(deps: UiOpsDeps): Record<string, UiOpEntry> {
  const ops: Record<string, UiOpEntry> = {
    open_panel: {
      kind: 'open_panel',
      title: '打开右侧边栏面板',
      risk: 'safe',
      internal: false,
      args: 'name: 面板 id（trace=时间线/board=项目文件/usage=使用统计/android=安卓模拟器）',
      run(m) {
        if (m.name) deps.rpOpenPanelByName(m.name);
      },
    },
    close_panel: {
      kind: 'close_panel',
      title: '关闭右侧边栏面板',
      risk: 'safe',
      internal: false,
      args: 'name: 面板 id',
      run(m) {
        if (m.name) deps.rpClosePanelByName(m.name);
      },
    },
    sidebar: {
      kind: 'sidebar',
      title: '开合左右侧边栏',
      risk: 'safe',
      internal: false,
      args: 'side: left=左侧会话列表 / right=右侧面板栏；open: true=显示 false=收起',
      run(m) {
        if (m.side === 'right') {
          if (m.open) {
            deps.setTerminalOpen(false);
            deps.setRightPanelOpen(true);
            deps.openRightPanel();
          } else {
            deps.setRightPanelOpen(false);
          }
        } else if (m.side === 'left') {
          deps.setSidebarCollapsed(!m.open);
        }
      },
    },
    terminal: {
      kind: 'terminal',
      title: '开合终端面板',
      risk: 'safe',
      internal: false,
      args: 'open: true=弹终端并收起右侧面板 false=收起终端',
      run(m) {
        if (m.open) {
          deps.setTerminalOpen(true);
          deps.setRightPanelOpen(false);
        } else {
          deps.setTerminalOpen(false);
        }
      },
    },
    settings: {
      kind: 'settings',
      title: '开关设置弹窗',
      risk: 'safe',
      internal: false,
      args: 'open: true/false；tab 可选（general/appearance/model/roles/memory/skills/mcp/ext/schedule）',
      run(m) {
        if (m.open) {
          deps.setSettingsOpen(true);
          if (m.tab) deps.setSettingsTab(String(m.tab));
        } else {
          deps.setSettingsOpen(false);
        }
      },
    },
    theme: {
      kind: 'theme',
      title: '切换主题',
      risk: 'safe',
      internal: false,
      args: 'mode: dark（深色）/light（浅色）/system（跟随系统）',
      run(m) {
        if (m.mode === 'dark' || m.mode === 'light' || m.mode === 'system') deps.applyThemeMode(m.mode);
      },
    },
    wallpaper: {
      kind: 'wallpaper',
      title: '设置/清除应用壁纸',
      risk: 'normal',
      internal: false,
      args: 'value: 工作区内图片相对路径（自动走 /api/workspace/raw 载入）或 data: 开头的图片 dataURL；空串=清除壁纸',
      run(m) {
        const v = String(m.value ?? '');
        const nextWp = v === '' || v.startsWith('data:') ? v : `/api/workspace/raw?path=${encodeURIComponent(v)}`;
        deps.setWallpaper(nextWp);
        deps.setWallpaperKind('image');
        if (v === '') {
          apiDelete('/api/wallpaper').catch(() => {});
          localStorage.removeItem('wallpaper');
          localStorage.removeItem('wallpaperKind');
        } else {
          localStorage.setItem('wallpaper', nextWp);
          localStorage.setItem('wallpaperKind', 'image');
        }
        deps.saveUiPrefs(true);
        if (v.startsWith('data:')) void deps.migrateLegacyImageWallpaper();
      },
    },
    open_tab: {
      kind: 'open_tab',
      title: '打开内置标签页',
      risk: 'safe',
      internal: false,
      args: 'key: artifacts=产物/git=git（审查+提交）/web=网页（白名单 RP_BUILTIN，别开乱七八糟的标签）',
      run(m) {
        const s = deps.getState();
        if (m.key === 'web' && !s.browserOn) return;
        const b = deps.RP_BUILTIN.find((x) => x.key === m.key);
        if (b) {
          deps.addRpTab(b);
          deps.setRightPanelOpen(true);
          if (s.terminalOpen) deps.setTerminalOpen(false);
        }
      },
    },
    android_touched: {
      kind: 'android_touched',
      title: '（内部）agent 碰了安卓',
      risk: 'safe',
      internal: true,
      args: 'ms: 触碰时刻（仅通知用）',
      run() {
        deps.rpOpenPanelByName('android');
      },
    },
    close_tab: {
      kind: 'close_tab',
      title: '关闭标签页',
      risk: 'safe',
      internal: false,
      args: 'key: artifacts/git/web/ext:usage/file:<路径>',
      run(m) {
        if (m.key) deps.closeRpTab(String(m.key));
      },
    },
    open_file: {
      kind: 'open_file',
      title: '打开文件预览标签',
      risk: 'safe',
      internal: false,
      args: 'path: 工作区相对或绝对路径',
      run(m) {
        if (m.path) deps.openPreviewTab(String(m.path));
      },
    },
    open_memory: {
      kind: 'open_memory',
      title: '打开记忆库（星云视图）',
      risk: 'safe',
      internal: false,
      args: '无（入口关着时前端不收）',
      run() {
        deps.setGalaxyOpen(true);
      },
    },
    css_inject: {
      kind: 'css_inject',
      title: '注入自定义 CSS',
      risk: 'normal',
      internal: false,
      args: 'css: CSS 内容（空内容报错，清空走 clear）；append: true=追加在原有手写规则后；clear: true=清空手写规则',
      run(m) {
        if (typeof m.css === 'string') {
          const curCss = deps.getState().customCss;
          deps.setCustomCss(m.append ? `${curCss}\n${m.css}` : m.css);
          deps.applyCustomCss();
        }
      },
    },
    new_session: {
      kind: 'new_session',
      title: '新建会话并切过去',
      risk: 'normal',
      internal: false,
      args: '无',
      async run() {
        await deps.startNewSession();
      },
    },
    open_session: {
      kind: 'open_session',
      title: '切换到某条会话',
      risk: 'normal',
      internal: false,
      args: 'id: 会话 id（侧栏没有这条时会没反应）',
      async run(m) {
        if (!m.id) return;
        const s = deps.getState().flatSessions.find((x) => x.id === m.id);
        if (s) await deps.loadSession(m.id);
      },
    },
    rename_session: {
      kind: 'rename_session',
      title: '改会话标题',
      risk: 'normal',
      internal: false,
      args: 'id: 会话 id；title: 新标题（空串不理会）',
      async run(m) {
        const v = String(m.title || '').trim();
        if (v && m.id) {
          await apiPost('/api/sessions/meta', { id: m.id, title: v }).catch(() => {});
          if (m.id === deps.getState().currentSessionId) deps.setCurrentTitle(v.slice(0, 60));
          deps.loadSessions();
        }
      },
    },
    fork_session: {
      kind: 'fork_session',
      title: '分叉会话',
      risk: 'normal',
      internal: false,
      args: 'id: 要分叉的会话 id',
      async run(m) {
        if (m.id) await deps.forkSession(m.id);
      },
    },
    pin_session: {
      kind: 'pin_session',
      title: '置顶/取消置顶会话',
      risk: 'normal',
      internal: false,
      args: 'id: 会话 id；on: true=执行 false=取消（默认 true）',
      async run(m) {
        if (!m.id) return;
        await apiPost('/api/sessions/meta', { id: m.id, pinned: m.on !== false }).catch(() => {});
        deps.loadSessions();
      },
    },
    delete_session: {
      kind: 'delete_session',
      title: '删除会话（不可逆）',
      risk: 'destructive',
      internal: false,
      args: 'id: 会话 id',
      async run(m) {
        if (!m.id) return;
        await apiDelete(`/api/session?id=${encodeURIComponent(m.id)}`).catch(() => {});
        if (m.id === deps.getState().currentSessionId) await deps.startNewSession();
        else deps.loadSessions();
      },
    },
    undo_checkpoint: {
      kind: 'undo_checkpoint',
      title: '撤销检查点（回滚工作区文件，不可逆）',
      risk: 'destructive',
      internal: false,
      args: 'id: 检查点 id',
      async run(m) {
        const { dockCp } = deps.getState();
        const cp = dockCp && dockCp.id === m.id ? dockCp : null;
        if (!cp) {
          const r = await apiGet<{ checkpoints?: { id: string }[] }>('/api/checkpoints').catch(() => null);
          const found = ((r && r.checkpoints) || []).find((c) => c.id === m.id);
          if (found) await deps.undoCheckpoint(found);
        } else {
          await deps.undoCheckpoint(cp);
        }
      },
    },
    settings_changed: {
      kind: 'settings_changed',
      title: '（内部）设置变更同步',
      risk: 'safe',
      internal: true,
      args: 'keys: 变更键清单（仅通知用）',
      run() {
        void deps.loadExt();
        void deps.loadSettings();
        void deps.loadSkills();
        void deps.loadMcp();
      },
    },
    bg_tasks_changed: {
      kind: 'bg_tasks_changed',
      title: '（内部）后台任务列表变更',
      risk: 'safe',
      internal: true,
      args: 'session_id: 所属会话',
      run() {
        void deps.loadBgTasks?.();
      },
    },
    bg_task_wake: {
      kind: 'bg_task_wake',
      title: '（内部）后台任务完成自动唤醒',
      risk: 'safe',
      internal: true,
      args: 'session_id: 会话 id, message: 唤醒正文',
      run(m) {
        void deps.loadBgTasks?.();
        if (m.session_id && m.message) {
          void deps.wakeFromBgTask?.(String(m.session_id), String(m.message));
        }
      },
    },
    usage_changed: {
      kind: 'usage_changed',
      title: '（内部）会话用量快照更新',
      risk: 'safe',
      internal: true,
      args: 'session: 会话 id, usage: 用量快照（与服务端会话文件同形）',
      run(m) {
        const id = m.session;
        if (!id || !m.usage) return;
        const s = deps.getState();
        const u = deps.usageFromServer(m.usage);
        deps.setServerUsage({ ...s.serverUsage, [id]: u });
        if (s.streams[id]) return;
        deps.setUsageBySession({ ...s.usageBySession, [id]: u });
        if (id === deps.curKey()) {
          const win = s.ctxWindow || u.ctx.window || 0;
          deps.setCtxUsage({ ...u.ctx, window: win });
          deps.setApiTotals(u.api);
        }
      },
    },
    compact_started: {
      kind: 'compact_started',
      title: '（内部）压缩开始标记',
      risk: 'safe',
      internal: true,
      args: 'session: 会话 id, id: 任务 id, text: 标记文案',
      run(m) {
        const id = m.session;
        const { sessionMsgs } = deps.getState();
        if (!id || !sessionMsgs[id]) return;
        const text = m.text || '————正在压缩上下文————';
        const jobId = m.id || '';
        if (deps.startCompactMarker) {
          deps.startCompactMarker(id, jobId, text);
          return;
        }
        const mid = 'cm-' + jobId;
        if ((sessionMsgs[id] || []).some((x) => x.id === mid)) return;
        deps.pushMsg(id, {
          id: mid,
          role: 'system',
          kind: 'compact_marker',
          content: text,
          state: 'running',
          ts: Date.now(),
        });
      },
    },
    compact_done: {
      kind: 'compact_done',
      title: '（内部）压缩完成标记',
      risk: 'safe',
      internal: true,
      args: 'session: 会话 id, id: 任务 id, text: 标记文案',
      run(m) {
        const id = m.session;
        if (!id || !deps.getState().sessionMsgs[id]) return;
        deps.settleCompactMarker(id, m.id || '', m.text || '', 'done');
      },
    },
    compact_failed: {
      kind: 'compact_failed',
      title: '（内部）压缩失败标记',
      risk: 'safe',
      internal: true,
      args: 'session: 会话 id, id: 任务 id, text: 标记文案',
      run(m) {
        const id = m.session;
        if (!id || !deps.getState().sessionMsgs[id]) return;
        deps.settleCompactMarker(id, m.id || '', m.text || '————压缩失败，下轮结束后重试————', 'failed');
      },
    },
    sessions_changed: {
      kind: 'sessions_changed',
      title: '（内部）会话清单刷新',
      risk: 'safe',
      internal: true,
      async run() {
        await deps.refreshSessionsAndDropStale();
        const s = deps.getState();
        const cur = s.sessions.find((x) => x.id === s.currentSessionId);
        if (cur && cur.title && cur.title !== s.currentTitle) deps.setCurrentTitle(cur.title);
      },
    },
    context_usage: {
      kind: 'context_usage',
      title: '（内部）圆环用量刷新',
      risk: 'safe',
      internal: true,
      args: 'session: 会话 id；context_usage: { projected, window, breakdown }',
      run(m) {
        const skey = m.session;
        const cu = m.context_usage as { projected?: number; window?: number; breakdown?: unknown } | undefined;
        if (!skey || !cu) return;
        const s = deps.getState();
        const ctx = {
          projected: cu.projected || 0,
          pressure: null,
          window: s.ctxWindow || cu.window || 0,
          breakdown: cu.breakdown || null,
        };
        deps.setUsageBySession({
          ...s.usageBySession,
          [skey]: { ctx, api: (s.usageBySession[skey] || {}).api || { prompt: 0, cached: 0 } },
        });
        if (skey === deps.curKey()) deps.setCtxUsage(ctx);
      },
    },

    // —— host 插件 API 表 ——
    'app.info': {
      bridge: true,
      title: '插件握手（拿初始载荷）',
      run({ reply = () => {}, ext }) {
        reply(true, deps.extInitPayload(ext));
      },
    },
    'capabilities.list': {
      bridge: true,
      title: '读宿主能力清单',
      run({ reply = () => {} }) {
        const bridge = Object.entries(ops)
          .filter(([, op]) => op.bridge)
          .map(([method, op]) => ({ method, title: op.title || '', perm: op.perm || '' }));
        reply(true, {
          bridge,
          host: [
            { name: 'host.storage_get', note: '读插件命名空间 KV' },
            { name: 'host.storage_set', note: '写插件命名空间 KV' },
            { name: 'host.fs_read', note: '读工作区文本 ≤256KB' },
            { name: 'host.fs_write', note: '写工作区文件 ≤512KB；导入即高危，调用走审批' },
            { name: 'host.exec', note: '沙箱执行命令；导入即高危，调用走审批' },
            { name: 'host.http_get', note: '公网 GET ≤64KB，SSRF 闸' },
            { name: 'host.http_request', note: '任意 method + headers/body，≤64KB，SSRF 闸' },
          ],
        });
      },
    },
    'workspace.info': {
      bridge: true,
      title: '读工作区信息',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/workspace'));
      },
    },
    'workspace.files': {
      bridge: true,
      title: '列工作区文件',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/workspace/files'));
      },
    },
    'workspace.file': {
      bridge: true,
      title: '读工作区文本文件',
      async run({ reply = () => {}, get = async () => ({}), params = {} }) {
        const path = String(params.path || '').trim();
        if (!path) return reply(false, '缺少 path');
        reply(true, await get(`/api/workspace/file?path=${encodeURIComponent(path)}`));
      },
    },
    'workspace.dir': {
      bridge: true,
      title: '列工作区目录子项',
      async run({ reply = () => {}, get = async () => ({}), params = {} }) {
        const path = String(params.path || '').trim();
        reply(true, await get(`/api/workspace/dir?path=${encodeURIComponent(path)}`));
      },
    },
    'git.status': {
      bridge: true,
      title: '读 git 状态',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/git/status'));
      },
    },
    'memory.search': {
      bridge: true,
      title: '记忆向量检索',
      async run({ reply, params }) {
        reply?.(
          true,
          await apiPost('/api/memory/search', {
            query: params?.query || '',
            top_k: params?.top_k || params?.limit || 10,
          })
        );
      },
    },
    'memory.library': {
      bridge: true,
      title: '读记忆库清单',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/memory/library'));
      },
    },
    'session.info': {
      bridge: true,
      title: '读当前会话信息',
      run({ reply = () => {} }) {
        const { currentSessionId, displayTitle } = deps.getState();
        reply(true, { id: currentSessionId, title: displayTitle });
      },
    },
    'artifacts.list': {
      bridge: true,
      title: '读当前会话产物清单',
      async run({ reply = () => {}, get = async () => ({}) }) {
        const { messages, workspace, currentSessionId } = deps.getState();
        const derived = deps.filesTouchedInMessages(messages, workspace);
        const base = { session: currentSessionId || '', workspace: workspace || '' };
        if (!currentSessionId) {
          return reply(true, {
            ...base,
            tracked: false,
            backfilled: false,
            files: derived,
            note: derived.length ? '' : '新对话还没有产物。agent 改动工作区文件后会列在这里。',
          });
        }
        let r: {
          files?: { path: string; [k: string]: unknown }[];
          tracked?: boolean;
          backfilled?: boolean;
          note?: string;
        };
        try {
          r = (await get?.(`/api/artifacts?session=${encodeURIComponent(currentSessionId)}`)) as typeof r;
        } catch (e: unknown) {
          const msg = e instanceof Error ? e.message : String(e);
          return reply(true, {
            ...base,
            tracked: false,
            backfilled: false,
            files: derived,
            note: `读取产物记录失败: ${msg}`,
            error: msg,
          });
        }
        const seen = new Map();
        for (const f of r.files || []) seen.set(f.path, f);
        for (const f of derived) if (!seen.has(f.path)) seen.set(f.path, f);
        const files = [...seen.values()];
        const note = r.tracked
          ? r.note || (files.length ? '' : '本会话还没有改动过工作区里的文件。')
          : r.note ||
            '这个会话早于产物归属记录：这里只列出对话里明确写过的文件，shell 命令和截图产生的改动从下一轮任务开始记录。';
        reply(true, {
          ...base,
          tracked: !!r.tracked,
          backfilled: !!r.backfilled,
          files,
          note,
        });
      },
    },
    'composer.insert': {
      bridge: true,
      perm: 'composer.insert',
      title: '往输入框插入文本',
      run({ reply = () => {}, params = {} }) {
        const text = String(params.text || '');
        const cur = deps.getState().input;
        deps.setInput(cur ? `${cur}\n${text}` : text);
        reply(true, { ok: true });
      },
    },
    'session.create': {
      bridge: true,
      perm: 'session.create',
      title: '在指定工作区新建对话并预填输入框',
      async run({ reply = () => {}, params = {} }) {
        const ws = String(params.workspace || '').trim();
        if (ws && deps.normPath(ws).toLowerCase() !== deps.normPath(deps.getState().workspace).toLowerCase()) {
          await deps.applyWorkspace(ws);
          if (deps.normPath(deps.getState().workspace).toLowerCase() !== deps.normPath(ws).toLowerCase()) {
            return reply(false, `没能切换到工作区：${ws}`);
          }
        }
        await deps.startNewSession();
        const text = String(params.text || '');
        if (text) {
          deps.setInput(text);
          await deps.tick();
          deps.resetComposerHeight();
          deps.getState().composerInputEl?.focus();
        }
        const { currentSessionId, workspace } = deps.getState();
        reply(true, { id: currentSessionId, workspace });
      },
    },
    notify: {
      bridge: true,
      perm: 'notify',
      title: '发系统消息',
      run({ reply = () => {}, params = {}, ext, from }) {
        deps.pushMsg(deps.curKey(), {
          id: deps.nextId(),
          role: 'system',
          content: `[${ext?.title || from}] ${String(params.text || '')}`,
        });
        reply(true, { ok: true });
      },
    },
    'tool.run': {
      bridge: true,
      perm: 'tool.run',
      title: '调用宿主工具（走审批与沙箱）',
      async run({ reply, params, from }) {
        const tool = String(params?.tool || '').trim();
        if (!tool) return reply?.(false, '缺少 tool');
        const args = params?.args === undefined ? {} : params.args;
        type PluginToolRes = {
          need_approval?: boolean;
          risk?: string;
          reason?: string;
          ok?: boolean;
          text?: string;
          error?: string;
        };
        const call = async (approved: boolean) =>
          apiPost<PluginToolRes>('/api/plugins/tool', {
            plugin: from,
            session: deps.getState().currentSessionId || '',
            tool,
            args,
            approved,
          });
        let j = await call(false);
        if (j.need_approval) {
          const preview = JSON.stringify(args);
          const ok = await deps.confirmAsk(
            `插件「${from}」请求执行工具：\n\n${tool}\n参数：${preview.length > 500 ? preview.slice(0, 500) + '…' : preview}\n\n风险：${j.risk || ''}${j.reason ? '（' + j.reason + '）' : ''}\n\n允许吗？`
          );
          if (!ok) return reply?.(false, '用户拒绝');
          j = await call(true);
        }
        if (j.ok) reply?.(true, { text: j.text });
        else reply?.(false, j.error || '工具执行失败');
      },
    },
    'bus.publish': {
      bridge: true,
      title: '插件间广播（宿主 window 事件）',
      run({ reply = () => {}, params = {}, from }) {
        const topic = String(params.topic || '').trim();
        if (!topic) return reply(false, '缺少 topic');
        window.dispatchEvent(
          new CustomEvent('pawch:plugin-bus', { detail: { from, topic, payload: params.payload ?? null } })
        );
        reply(true, { delivered: 1 });
      },
    },
    'workspace.write': {
      bridge: true,
      perm: 'workspace.write',
      title: '写工作区文件（宿主替扩展问用户）',
      async run({ reply, params, ext, from }) {
        const path = String(params?.path || '').trim();
        const content = String(params?.content ?? '');
        if (!path) return reply?.(false, '缺少 path');
        if (
          !(await deps.confirmAsk(
            `插件「${ext?.title || from}」要写工作区文件：\n\n${path}（${content.length} 字节）\n\n允许吗？`
          ))
        ) {
          return reply?.(false, '用户拒绝');
        }
        try {
          const j = await apiPost<{ path?: string; bytes?: number }>('/api/workspace/file', { path, content });
          reply?.(true, { ok: true, path: j.path, bytes: j.bytes });
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : '写入失败');
        }
      },
    },
    'clipboard.write': {
      bridge: true,
      perm: 'clipboard',
      title: '写剪贴板（宿主页代写）',
      async run({ reply = () => {}, params = {} }) {
        const text = String(params.text ?? '');
        if (!text) return reply(false, '缺少 text');
        await deps.putClipboard(text);
        reply(true, { ok: true });
      },
    },
    'storage.read': {
      bridge: true,
      perm: 'storage',
      title: '读插件命名空间数据',
      async run({ reply, params, from }) {
        const key = String(params?.key || '');
        try {
          const j = await apiGet<{ ok?: boolean; value?: unknown; error?: string }>(
            `/api/plugin/data?name=${encodeURIComponent(from || '')}&key=${encodeURIComponent(key)}`,
            { cache: 'no-store' }
          );
          reply?.(!!j.ok, j.ok ? j.value : j.error || '读取失败');
        } catch (e: unknown) {
          if (e instanceof ApiError && e.status === 404) return reply?.(true, null);
          reply?.(false, e instanceof Error ? e.message : '读取失败');
        }
      },
    },
    'storage.write': {
      bridge: true,
      perm: 'storage',
      title: '写插件命名空间数据',
      async run({ reply, params, from }) {
        const key = String(params?.key || '');
        if (!/^[A-Za-z0-9_-]{1,64}$/.test(key)) return reply?.(false, '键名只能用字母数字与 - _（≤64 字符）');
        try {
          const j = await apiPut<{ bytes?: number }>('/api/plugin/data', {
            name: from,
            key,
            value: params?.value ?? null,
          });
          reply?.(true, { ok: true, bytes: j.bytes });
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : '写入失败');
        }
      },
    },
    'storage.delete': {
      bridge: true,
      perm: 'storage',
      title: '删插件命名空间数据',
      async run({ reply, params, from }) {
        const key = String(params?.key || '');
        if (!/^[A-Za-z0-9_-]{1,64}$/.test(key)) return reply?.(false, '键名只能用字母数字与 - _（≤64 字符）');
        try {
          const j = await apiDelete<{ found?: boolean }>(
            `/api/plugin/data?name=${encodeURIComponent(from || '')}&key=${encodeURIComponent(key)}`
          );
          reply?.(true, { ok: true, found: j.found });
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : '删除失败');
        }
      },
    },
    'usage.session': {
      bridge: true,
      title: '读当前会话用量',
      async run({ reply, get, params }) {
        const group = params?.group === 'model' ? 'model' : 'provider';
        const range = ['today', '7d', '30d', 'all'].includes(String(params?.range || ''))
          ? String(params?.range)
          : 'all';
        const { currentSessionId } = deps.getState();
        if (!currentSessionId) {
          let prices: { currency?: string; usd_cny_rate?: number; spend_total_usd?: number; spend_cap_usd?: number } = {};
          try {
            prices = (await get?.('/api/usage/prices')) as typeof prices;
          } catch {
            prices = {};
          }
          reply?.(true, {
            currency: prices.currency || 'USD',
            usd_cny_rate: prices.usd_cny_rate || 7.2,
            totals: { prompt_tokens: 0, cached_tokens: 0, completion_tokens: 0, requests: 0, errors: 0, cost_usd: 0 },
            priced: true,
            spend_total_usd: prices.spend_total_usd || 0,
            spend_cap_usd: prices.spend_cap_usd || 0,
            session: '',
          });
          return;
        }
        const sid = encodeURIComponent(currentSessionId);
        reply?.(true, await get?.(`/api/usage?group=${group}&range=${range}&session=${sid}`));
      },
    },
    'usage.models': {
      bridge: true,
      title: '读各模型历史用量占比',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/usage?group=model&range=all'));
      },
    },
    'session.usage': {
      bridge: true,
      title: '读上下文窗口占用（活数据）',
      run({ reply = () => {} }) {
        const { ctxUsage, apiTotals } = deps.getState();
        reply(true, {
          projected: ctxUsage.projected,
          pressure: ctxUsage.pressure,
          window: ctxUsage.window,
          breakdown: ctxUsage.breakdown,
          api: apiTotals,
        });
      },
    },
    'usage.prices': {
      bridge: true,
      title: '读价格表',
      async run({ reply = () => {}, get = async () => ({}) }) {
        reply(true, await get('/api/usage/prices'));
      },
    },
    'usage.prices.save': {
      bridge: true,
      perm: 'usage.prices',
      title: '保存价格表',
      async run({ reply, params }) {
        const body = {
          prices: Array.isArray(params?.prices) ? params.prices : [],
          currency: params?.currency === 'CNY' ? 'CNY' : 'USD',
          usd_cny_rate: Number(params?.usd_cny_rate) || 7.2,
        };
        try {
          const j = await apiPut<{ ok?: boolean; error?: string }>('/api/usage/prices', body);
          reply?.(j.ok !== false, j.ok !== false ? j : j.error || '保存失败');
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : '保存失败');
        }
      },
    },
    'usage.recompute': {
      bridge: true,
      perm: 'usage.prices',
      title: '按当前价格重算历史费用（宿主替扩展问用户）',
      async run({ reply }) {
        if (
          !(await deps.confirmAsk(
            '用当前价格表重算全部历史记录的费用？\n\n之前已记的账会按新价改写（累计花费同步刷新）。'
          ))
        ) {
          return reply?.(false, '用户取消');
        }
        try {
          const j = await apiPost<{ ok?: boolean; error?: string }>('/api/usage/recompute');
          reply?.(j.ok !== false, j.ok !== false ? j : j.error || '重算失败');
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : '重算失败');
        }
      },
    },
    'trace.recent': {
      bridge: true,
      title: '读最近任务事件流',
      async run({ reply = () => {}, get = async () => ({}), params = {} }) {
        const limit = Math.min(Math.max(Number(params.limit) || 10, 1), 50);
        const { currentSessionId } = deps.getState();
        const sid = currentSessionId ? `&session=${encodeURIComponent(currentSessionId)}` : '';
        reply(true, await get(`/api/trace?limit=${limit}${sid}`));
      },
    },
    'features.get': {
      bridge: true,
      title: '读功能脱敏快照',
      run({ reply = () => {} }) {
        const { features, roles, configs, gitRuntime, sandboxInfo } = deps.getState();
        reply(true, {
          features,
          roles: roles || {},
          configs: configs.map((c) => ({ id: c.id, label: deps.configLabel(c), model: c.model || '' })),
          git: gitRuntime,
          sandbox: sandboxInfo,
        });
      },
    },
    'features.set': {
      bridge: true,
      perm: 'settings.feature',
      title: '开关功能',
      run({ reply = () => {}, params = {} }) {
        const k = String(params.feature || '');
        if (!['roles', 'css_tool', 'galaxy', 'cancel_on_disconnect', 'self_mod'].includes(k)) {
          return reply(false, `未知功能键 ${k}`);
        }
        const v = params.value !== false;
        if ((deps.getState().features[k] || false) !== v) deps.toggleFeature(k);
        reply(true, { features: deps.getState().features });
      },
    },
    'settings.feature.save': {
      bridge: true,
      perm: 'settings.feature',
      title: '存功能设置（roles 全量替换语义）',
      run({ reply = () => {}, params = {} }) {
        const patch: Record<string, unknown> = {};
        const { roles } = deps.getState();
        if (params.roles && typeof params.roles === 'object') {
          const rolesParam = params.roles as Record<string, unknown>;
          const allow = ['summary', 'vision', 'video', 'audio', 'embedding', 'budget', 'subagent', 'subagent_mode'];
          const next = { ...roles };
          for (const k of allow) {
            if (rolesParam[k] === null) delete next[k];
            else if (typeof rolesParam[k] === 'string') next[k] = rolesParam[k];
          }
          if (Array.isArray(rolesParam.fallbacks)) next.fallbacks = rolesParam.fallbacks.slice();
          patch.roles = next;
        }
        if (!Object.keys(patch).length) return reply(false, '没有可写的字段');
        deps.autoSave(patch, 0);
        reply(true, { roles: patch.roles ?? roles });
      },
    },
    'action.run': {
      bridge: true,
      perm: 'action.run',
      title: '触发宿主动作（白名单枚举）',
      async run({ reply = () => {}, params = {} }) {
        const act = String(params.action || '');
        if (act === 'git.detect') {
          await deps.loadGitRuntime(true);
          reply(true, { git: deps.getState().gitRuntime });
        } else if (act === 'sandbox.detect') {
          await deps.loadSandboxInfo(true);
          reply(true, { sandbox: deps.getState().sandboxInfo });
        } else if (act === 'sandbox.probe') {
          await deps.runSandboxProbe();
          reply(true, { probe: deps.getState().sandboxProbe });
        } else if (act === 'skills.reload') {
          await deps.loadSkills();
          reply(true, { ok: true });
        } else if (act === 'ext.reload') {
          await deps.loadExt();
          reply(true, { ok: true });
        } else {
          reply(false, `未知动作 ${act}（git.detect / sandbox.detect / sandbox.probe / skills.reload / ext.reload）`);
        }
      },
    },
    'preview.open': {
      bridge: true,
      title: '右侧栏开文件预览标签',
      run({ reply = () => {}, params = {} }) {
        const path = String(params.path || '').trim();
        if (!path) return reply(false, '缺少 path');
        deps.openPreviewTab(path);
        reply(true, { ok: true });
      },
    },
    ...createSubagentOps({
      getState: () => {
        const s = deps.getState();
        return {
          currentSessionId: s.currentSessionId,
          computerLogBySession: s.computerLogBySession,
        };
      },
      setComputerLogBySession: deps.setComputerLogBySession,
      saveComputerLogs: deps.saveComputerLogs,
      subagentUpsert: deps.subagentUpsert,
      subagentStreamInit: deps.subagentStreamInit,
      subagentStreamPatch: deps.subagentStreamPatch,
      subagentStreamSettle: deps.subagentStreamSettle,
      appendThinking: deps.appendThinking,
      appendContent: deps.appendContent,
      settleThinking: deps.settleThinking,
      addToolPart: deps.addToolPart,
      settleToolArgs: deps.settleToolArgs,
      settleToolPart: deps.settleToolPart,
      trimParts: deps.trimParts,
    }),
  };

  return ops;
}
