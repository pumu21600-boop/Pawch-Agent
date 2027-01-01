import { apiGet, apiPost } from '../api';

const EXT_ICONS: Record<string, string> = {
  'demo-note': '<path d="m12 3.2 2.6 5.3 5.9.9-4.3 4.2 1 5.9-5.2-2.8-5.2 2.8 1-5.9L3.5 9.4l5.9-.9z"/>',
  android: '<path d="M2.5 18.7a9.5 9.5 0 0 1 19 0z"/><path d="M7.2 9.1 5.4 5.3"/><path d="M16.8 9.1 18.6 5.3"/><circle cx="7.8" cy="14.3" r="1.4" fill="currentColor" stroke="none"/><circle cx="16.2" cy="14.3" r="1.4" fill="currentColor" stroke="none"/>',
  board: '<path d="M4.6 16.5a7.6 7.6 0 1 1 14.8 0"/><path d="M12 14.5 15.5 9.5"/><circle cx="12" cy="15" r="0.9" fill="currentColor" stroke="none"/>',
  trace: '<path d="M5 6.5h11.5M5 12h6.5M5 17.5h13.5"/><circle cx="19.6" cy="6.5" r="1.4"/><circle cx="14.4" cy="12" r="1.4"/><circle cx="21.4" cy="17.5" r="1.4"/>',
  usage: '<circle cx="12" cy="12" r="8.4"/><path d="M8.8 7.5 12 12l3.2-4.5"/><path d="M12 12v5.2"/><path d="M9.3 13.8h5.4"/>',
  browser: '<circle cx="12" cy="12" r="8.4"/><path d="M3.6 12h16.8"/><ellipse cx="12" cy="12" rx="3.8" ry="8.4"/>',
  selfmod: '<circle cx="12" cy="12" r="3.2"/><path d="M12 3.2v3M12 17.8v3M3.2 12h3M17.8 12h3M5.8 5.8l2.1 2.1M16.1 16.1l2.1 2.1M18.2 5.8l-2.1 2.1M7.9 16.1l-2.1 2.1"/>',
  roles: '<circle cx="6" cy="12" r="2.6"/><circle cx="18" cy="12" r="2.6"/><path d="M8.6 12h6.8M8.6 12l2.2-2.2M8.6 12l2.2 2.2M15.4 12l-2.2-2.2M15.4 12l2.2 2.2"/>',
  'css-ui': '<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M14.5 6.5l3 3"/>',
  nebula: '<circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none"/><ellipse cx="12" cy="12" rx="8.4" ry="3.2" transform="rotate(-24 12 12)"/><circle cx="18.8" cy="9" r="1" fill="currentColor" stroke="none"/><circle cx="5.6" cy="14.8" r="0.9" fill="currentColor" stroke="none"/>',
  'disconnect-cancel': '<path d="M10 13a4 4 0 0 0 5.7 0l2.3-2.3a4 4 0 0 0-5.7-5.7L11 6.3"/><path d="M14 11a4 4 0 0 0-5.7 0L6 13.3a4 4 0 0 0 5.7 5.7l1.3-1.3"/><path d="M4 4l16 16"/>',
  computer: '<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M9 20.5h6M12 16.5v4"/>',
};

const EXT_ICON_FALLBACK =
  '<path d="M9 6V4.5a2 2 0 1 1 4 0V6h4a1 1 0 0 1 1 1v4h1.5a2 2 0 1 1 0 4H18v4a1 1 0 0 1-1 1h-4v-1.5a2 2 0 1 0-4 0V20H5a1 1 0 0 1-1-1v-4h1.5a2 2 0 1 0 0-4H4V7a1 1 0 0 1 1-1z"/>';

export const RP_TAB_ICONS: Record<string, string> = {
  artifacts:
    '<path d="M21 8.2 12 3.4 3 8.2v7.6l9 4.8 9-4.8z"/><path d="M3 8.2l9 4.8 9-4.8"/><path d="M12 13v7.6"/>',
  git: '<circle cx="6.5" cy="6" r="2.5"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="17.5" cy="12" r="2.5"/><path d="M6.5 8.5v7M9 6h3.5a3 3 0 0 1 3 3v1"/>',
  web: '<circle cx="12" cy="12" r="8.4"/><path d="M3.6 12h16.8"/><ellipse cx="12" cy="12" rx="3.8" ry="8.4"/>',
  trace: '<path d="M5 6.5h11.5M5 12h6.5M5 17.5h13.5"/><circle cx="19.6" cy="6.5" r="1.4"/><circle cx="14.4" cy="12" r="1.4"/><circle cx="21.4" cy="17.5" r="1.4"/>',
  board: '<path d="M4.6 16.5a7.6 7.6 0 1 1 14.8 0"/><path d="M12 14.5 15.5 9.5"/><circle cx="12" cy="15" r="0.9" fill="currentColor" stroke="none"/>',
  usage: '<circle cx="12" cy="12" r="8.4"/><path d="M8.8 7.5 12 12l3.2-4.5"/><path d="M12 12v5.2"/><path d="M9.3 13.8h5.4"/>',
  android: '<path d="M2.5 18.7a9.5 9.5 0 0 1 19 0z"/><path d="M7.2 9.1 5.4 5.3"/><path d="M16.8 9.1 18.6 5.3"/><circle cx="7.8" cy="14.3" r="1.4" fill="currentColor" stroke="none"/><circle cx="16.2" cy="14.3" r="1.4" fill="currentColor" stroke="none"/>',
  file: '<path d="M7 3.5h6.5L18 8v12.5H7z"/><path d="M13.5 3.5V8H18"/><path d="M9.5 12h5M9.5 15h5"/>',
  diff: '<rect x="3.5" y="4.5" width="7" height="15" rx="1.2"/><rect x="13.5" y="4.5" width="7" height="15" rx="1.2"/><path d="M5.3 12h3.4"/><path d="M15.3 12h3.4M17 10.3v3.4"/>',
  bgtask:
    '<rect x="3" y="8" width="14" height="13" rx="2"/><path d="M7 8V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-2M8.5 12v5l4-2.5z"/>',
  subagent:
    '<rect x="3" y="9" width="13" height="11" rx="3"/><path d="M9.5 9V6M7.5 14v1.5M11.5 14v1.5"/><path d="M19 3v6M16 6h6"/>',
};

export interface SkillRootItem {
  source?: string;
  [k: string]: unknown;
}

export interface ExtItem {
  name: string;
  mount?: unknown;
  [k: string]: unknown;
}

export interface CapabilitiesDeps {
  getState: () => {
    androidProbing: boolean;
    enabledExts: ExtItem[];
  };
  setState: (patch: Partial<{
    skillsData: Record<string, unknown>[];
    skillsRoots: SkillRootItem[];
    skillsLoading: boolean;
    mcpServers: Record<string, unknown>[];
    mcpSettingsPath: string;
    wasmPlugins: Record<string, unknown>[];
    mcpLoading: boolean;
    gitRuntime: Record<string, unknown> | null;
    sandboxProbe: Record<string, unknown> | null;
    sandboxProbeBusy: boolean;
    appVersion: Record<string, unknown> | null;
    androidRuntime: Record<string, unknown> | null;
    androidProbing: boolean;
    sandboxInfo: Record<string, unknown> | null;
    extList: ExtItem[];
    extInfo: { builtin_dir: string; user_dir: string; app_dir: string; workspace_dir: string };
    extMsg: string;
    settingsMsg: string;
  }>) => void;
  confirmAsk: (msg: string, alertOnly?: boolean) => Promise<boolean>;
  syncHostExtInstalls: () => void;
  openExt: (ext: ExtItem) => void;
}

export function createCapabilitiesController(deps: CapabilitiesDeps) {
  let extListPromise: Promise<void> | null = null;
  let extLoadRetry = 0;

  async function loadSkills() {
    deps.setState({ skillsLoading: true });
    try {
      const r = await apiGet<{ skills?: Record<string, unknown>[]; roots?: SkillRootItem[] }>('/api/skills');
      const roots = (r.roots || [])
        .slice()
        .sort((a, b) => (a.source === 'builtin' ? 0 : 1) - (b.source === 'builtin' ? 0 : 1));
      deps.setState({ skillsData: r.skills || [], skillsRoots: roots });
    } catch {
      deps.setState({ skillsData: [], skillsRoots: [] });
    }
    deps.setState({ skillsLoading: false });
  }

  async function loadVersion() {
    try {
      const appVersion = await apiGet<Record<string, unknown>>('/api/version', { cache: 'no-store' });
      deps.setState({ appVersion });
    } catch {
      deps.setState({ appVersion: null });
    }
  }

  async function runSandboxProbe() {
    deps.setState({ sandboxProbeBusy: true });
    try {
      const sandboxProbe = await apiGet<Record<string, unknown>>('/api/sandbox/selftest', { cache: 'no-store' });
      deps.setState({ sandboxProbe });
    } catch (e: unknown) {
      deps.setState({ sandboxProbe: { error: e instanceof Error ? e.message : String(e) } });
    }
    deps.setState({ sandboxProbeBusy: false });
  }

  async function loadGitRuntime() {
    try {
      const gitRuntime = await apiGet<Record<string, unknown>>('/api/git/info', { cache: 'no-store' });
      deps.setState({ gitRuntime });
    } catch {
      deps.setState({ gitRuntime: null });
    }
  }

  async function loadAndroidRuntime() {
    if (deps.getState().androidProbing) return;
    deps.setState({ androidProbing: true });
    try {
      const androidRuntime = await apiGet<Record<string, unknown>>('/api/android/probe', { cache: 'no-store' });
      deps.setState({ androidRuntime });
    } catch (e: unknown) {
      deps.setState({ androidRuntime: { ok: false, error: e instanceof Error ? e.message : String(e) } });
    }
    deps.setState({ androidProbing: false });
  }

  async function loadSandboxInfo(refresh?: boolean) {
    try {
      const sandboxInfo = await apiGet<Record<string, unknown>>(
        `/api/sandbox/info${refresh ? '?refresh=1' : ''}`,
        { cache: 'no-store' }
      );
      deps.setState({ sandboxInfo });
    } catch {
      deps.setState({ sandboxInfo: null });
    }
  }

  async function loadMcp() {
    deps.setState({ mcpLoading: true });
    try {
      const r = await apiGet<{
        servers?: Record<string, unknown>[];
        settings_path?: string;
        wasm?: Record<string, unknown>[];
      }>('/api/mcp');
      deps.setState({
        mcpServers: r.servers || [],
        mcpSettingsPath: r.settings_path || '',
        wasmPlugins: r.wasm || [],
      });
    } catch {
      deps.setState({ mcpServers: [], mcpSettingsPath: '', wasmPlugins: [] });
    }
    deps.setState({ mcpLoading: false });
  }

  async function mcpAction(action: string, name: string, server?: Record<string, unknown>) {
    if (
      action === 'remove' &&
      !(await deps.confirmAsk(`删除 MCP 服务「${name}」？\n配置与已授权状态会一并移除，不可恢复。`))
    ) {
      return { ok: false, error: '已取消' };
    }
    let r: { ok?: boolean; error?: string; tools_found?: number; tx?: { message?: string } } = {};
    try {
      r = await apiPost<typeof r>('/api/mcp', { action, name, server });
      if (r.error) deps.setState({ settingsMsg: `MCP ${action} 失败: ${r.error}` });
      if (action === 'refresh' && r.ok) deps.setState({ settingsMsg: `已连接，发现 ${r.tools_found} 个工具` });
      if (action === 'oauth_authorize' && r.tx) deps.setState({ settingsMsg: r.tx.message || '授权已发起' });
      if (action === 'oauth_revoke') deps.setState({ settingsMsg: '已撤销授权' });
    } catch (e: unknown) {
      r = { ok: false, error: e instanceof Error ? e.message : String(e) };
      deps.setState({ settingsMsg: `MCP ${action} 失败: ${r.error}` });
    }
    await loadMcp();
    return r;
  }

  function extIcon(name: string) {
    return EXT_ICONS[name] || '';
  }

  function menuExtIcon(name: string) {
    return EXT_ICONS[name] || EXT_ICON_FALLBACK;
  }

  function rpTabIcon(t: { kind: string; name?: string }) {
    return t.kind === 'ext' ? menuExtIcon(t.name || '') : RP_TAB_ICONS[t.kind] || RP_TAB_ICONS.file;
  }

  function loadExt() {
    extListPromise = (async () => {
      try {
        const r = await apiGet<{
          plugins?: ExtItem[];
          builtin_dir?: string;
          user_dir?: string;
          app_dir?: string;
          workspace_dir?: string;
        }>('/api/plugins', { cache: 'no-store' });
        deps.setState({
          extList: r.plugins || [],
          extInfo: {
            builtin_dir: r.builtin_dir || '',
            user_dir: r.user_dir || r.app_dir || '',
            app_dir: r.app_dir || '',
            workspace_dir: r.workspace_dir || '',
          },
        });
        deps.syncHostExtInstalls();
      } catch (e: unknown) {
        deps.setState({
          extList: [],
          extMsg: `读取插件失败: ${e instanceof Error ? e.message : String(e)}`,
        });
        if (extLoadRetry < 5) {
          extLoadRetry += 1;
          setTimeout(loadExt, 2000);
        }
      }
    })();
    return extListPromise;
  }

  function rpOpenExtByName(name: string) {
    const e = deps.getState().enabledExts.find((x) => x.name === name);
    if (e && e.mount) deps.openExt(e);
  }

  return {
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
  };
}
