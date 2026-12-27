import { apiDelete, apiPost } from '../api';

export interface SessionSummary {
  id: string;
  title?: string;
  workspace: string;
  created_at: string;
  updated_at?: string;
  pinned?: boolean;
  [k: string]: unknown;
}

export interface SidebarRow {
  type: string;
  s?: SessionSummary;
  [k: string]: unknown;
}

export interface RenameModalState {
  kind: 'session' | 'workspace' | string;
  target: string;
  orig: string;
  value: string;
}

export interface WorkspaceProjectsDeps {
  getState: () => {
    workspace: string;
    workspaceBorn: Record<string, number>;
    searchQ: string;
    expandedFlags: Record<string, boolean>;
    checkedIds: string[];
    currentSessionId: string | null;
    sidebarView: string;
    flatSessions: SessionSummary[];
    displayRows: SidebarRow[];
    legacySessions: SessionSummary[];
    foldersBusy: boolean;
    renameModal: RenameModalState | null;
  };
  setState: (patch: Partial<{
    expandedFlags: Record<string, boolean>;
    sideMenuOpen: boolean;
    manageMode: boolean;
    checkedIds: string[];
    sidebarView: string;
    foldersBusy: boolean;
    foldersMsg: string;
    projMenuPath: string | null;
    sessMenuId: string | null;
    renameModal: RenameModalState | null;
    currentTitle: string;
  }>) => void;
  normPath: (p: string) => string;
  applyWorkspace: (path: string, opts?: { autoPick?: boolean }) => Promise<unknown>;
  startNewSession: (workspace?: string) => Promise<unknown>;
  confirmAsk: (msg: string, alertOnly?: boolean) => Promise<boolean>;
  loadSessions: () => Promise<unknown>;
  loadSettings: () => Promise<unknown>;
  settleCurrentSessionAfterListChange: () => Promise<unknown>;
}

export function createWorkspaceProjectsController(deps: WorkspaceProjectsDeps) {
  function isLegacySession(s: SessionSummary) {
    const born = deps.getState().workspaceBorn[s.workspace];
    if (!born) return false;
    const created = Date.parse(s.created_at);
    const updated = s.updated_at ? Date.parse(s.updated_at) || created : created;
    return Number.isFinite(updated) && updated < born;
  }

  function toggleProjectRow(path: string) {
    const st = deps.getState();
    if (st.searchQ) return;
    const next = { ...st.expandedFlags, [path]: !st.expandedFlags[path] };
    deps.setState({ expandedFlags: next });
    localStorage.setItem('projExpanded', JSON.stringify(next));
  }

  async function switchProject(path: string, opts?: { autoPick?: boolean }) {
    if (deps.normPath(path).toLowerCase() === deps.normPath(deps.getState().workspace).toLowerCase()) return;
    await deps.applyWorkspace(path, opts);
  }

  async function newSessionInProject(path: string, _active?: boolean) {
    if (deps.normPath(deps.getState().workspace).toLowerCase() !== deps.normPath(path).toLowerCase()) {
      await switchProject(path, { autoPick: false });
      if (deps.normPath(deps.getState().workspace).toLowerCase() !== deps.normPath(path).toLowerCase()) return;
    }
    await deps.startNewSession(path);
  }

  function enterManage() {
    deps.setState({ sideMenuOpen: false, manageMode: true, checkedIds: [] });
  }

  function exitManage() {
    deps.setState({ manageMode: false, checkedIds: [] });
  }

  function toggleChecked(id: string) {
    const cur = deps.getState().checkedIds;
    deps.setState({ checkedIds: cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id] });
  }

  function manageVisibleIds() {
    const st = deps.getState();
    return st.sidebarView === 'list'
      ? st.flatSessions.map((s) => s.id)
      : st.displayRows.filter((r) => r.type === 'conv' && r.s).map((r) => r.s!.id);
  }

  async function batchDelete() {
    const st = deps.getState();
    if (!st.checkedIds.length || !(await deps.confirmAsk(`删除选中的 ${st.checkedIds.length} 条会话？不可恢复`))) return;
    for (const id of st.checkedIds) {
      await apiDelete(`/api/session?id=${encodeURIComponent(id)}`).catch(() => {});
    }
    const hadCurrent = !!st.currentSessionId && st.checkedIds.includes(st.currentSessionId);
    deps.setState({ checkedIds: [] });
    await deps.loadSessions();
    if (hadCurrent) await deps.settleCurrentSessionAfterListChange();
  }

  function pickView(v: string) {
    deps.setState({ sidebarView: v, sideMenuOpen: false });
    localStorage.setItem('sidebarView', v);
  }

  async function addProject() {
    try {
      const r = await apiPost<{ canceled?: boolean; path?: string }>('/api/workspace/picker');
      if (r.canceled || !r.path) return;
      await deps.applyWorkspace(r.path);
    } catch (e: unknown) {
      await deps.confirmAsk(`选择文件夹失败：${e instanceof Error ? e.message : String(e)}`, true);
    }
  }

  async function addWorkspaceFolder() {
    if (deps.getState().foldersBusy) return;
    deps.setState({ foldersBusy: true, foldersMsg: '' });
    try {
      const r = await apiPost<{ canceled?: boolean; path?: string; error?: string }>('/api/workspace/picker');
      if (r && r.canceled) return;
      const path = r && r.path;
      if (!path) {
        deps.setState({ foldersMsg: (r && r.error) || '没有选择文件夹' });
        return;
      }
      const r2 = await apiPost<{ error?: string }>('/api/workspace/folders', { op: 'add', path });
      if (r2.error) {
        deps.setState({ foldersMsg: r2.error });
        return;
      }
      await deps.loadSettings();
      deps.setState({ foldersMsg: '已添加' });
    } catch (e: unknown) {
      deps.setState({ foldersMsg: `添加失败: ${e instanceof Error ? e.message : String(e)}` });
    } finally {
      deps.setState({ foldersBusy: false });
    }
  }

  async function removeWorkspaceFolder(path: string) {
    if (!(await deps.confirmAsk(`从项目移除这个副目录？\n${path}\n只移出项目，不删除磁盘上的文件。`))) return;
    deps.setState({ foldersMsg: '' });
    try {
      const r = await apiPost<{ error?: string }>('/api/workspace/folders', { op: 'remove', path });
      if (r.error) {
        deps.setState({ foldersMsg: r.error });
        return;
      }
      await deps.loadSettings();
    } catch (e: unknown) {
      deps.setState({ foldersMsg: `移除失败: ${e instanceof Error ? e.message : String(e)}` });
    }
  }

  async function removeProject(path: string, name: string) {
    if (deps.normPath(path).toLowerCase() === deps.normPath(deps.getState().workspace).toLowerCase()) {
      await deps.confirmAsk(`「${name}」是当前正在使用的项目，不能移除。\n先切换到其他项目，再来移除它。`, true);
      return;
    }
    if (!(await deps.confirmAsk(`移除项目「${name}」？\n这个项目下的会话会一起删除（不可恢复）；磁盘上的文件夹保留。`))) return;
    deps.setState({ projMenuPath: null });
    await apiPost('/api/workspace/remove', { path }).catch(() => {});
    await deps.loadSettings();
    await deps.loadSessions();
  }

  async function togglePin(s: SessionSummary) {
    deps.setState({ sessMenuId: null });
    await apiPost('/api/sessions/meta', { id: s.id, pinned: !s.pinned }).catch(() => {});
    await deps.loadSessions();
  }

  async function deleteSessionRow(s: SessionSummary) {
    deps.setState({ sessMenuId: null });
    if (!(await deps.confirmAsk('删除会话「' + (s.title || '无标题') + '」？不可恢复'))) return;
    await apiDelete('/api/session?id=' + encodeURIComponent(s.id)).catch(() => {});
    await deps.loadSessions();
    if (s.id === deps.getState().currentSessionId) await deps.settleCurrentSessionAfterListChange();
  }

  async function clearLegacySessions() {
    const legacy = deps.getState().legacySessions;
    const ids = legacy.map((s) => s.id);
    if (!ids.length) return;
    const sample = legacy.slice(0, 3).map((s) => '「' + (s.title || '无标题') + '」').join('、');
    if (!(await deps.confirmAsk(`清空 ${ids.length} 条历史会话？\n\n${sample}${ids.length > 3 ? ' 等' : ''}\n\n这些是以前同名文件夹留下的旧对话，删除后不可恢复（其余会话不受影响）。`))) return;
    for (const id of ids) {
      await apiDelete('/api/session?id=' + encodeURIComponent(id)).catch(() => {});
    }
    await deps.loadSessions();
    const curSid = deps.getState().currentSessionId;
    if (curSid && ids.includes(curSid)) await deps.settleCurrentSessionAfterListChange();
  }

  function submitRename() {
    const modal = deps.getState().renameModal;
    if (!modal) return;
    const v = modal.value.trim();
    deps.setState({ renameModal: null });
    if (modal.kind === 'session') {
      if (v && v !== modal.orig) {
        apiPost('/api/sessions/meta', { id: modal.target, title: v }).then(() => {
          if (modal.target === deps.getState().currentSessionId) {
            deps.setState({ currentTitle: v.slice(0, 60) });
          }
          deps.loadSessions();
        }).catch(() => {});
      }
    } else {
      apiPost('/api/workspace/alias', { path: modal.target, name: v })
        .then(() => deps.loadSettings())
        .catch(() => {});
    }
  }

  return {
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
  };
}
