import { apiGet, apiPost } from '../api';
import { settleThinking } from '../chat.js';

const SUBAGENT_CHIP_HIDDEN_KEY = 'pawchSubagentChipHidden';
const SUBAGENT_DISMISSED_KEY = 'pawchSubagentDismissed';
const COMPUTER_LOG_KEY = 'pawchComputerLogs';

export interface SubagentPart {
  type?: string;
  status?: string;
  preview?: string;
  [k: string]: unknown;
}

export interface SubagentTool {
  id?: string;
  name?: string;
  status?: string;
  [k: string]: unknown;
}

export interface SubagentMsg {
  id: string;
  role: string;
  content?: string;
  parts?: SubagentPart[];
  tools?: SubagentTool[];
  streaming?: boolean;
}

export interface SubagentLiveEntry {
  dispatch: string;
  parent?: string;
  child?: string;
  label?: string;
  model?: string;
  task?: string;
  status: string;
  started_at?: number;
  tokens?: number;
  duration_ms?: number;
  isolation?: string;
  branch?: string;
}

export interface SubagentComputerDeps {
  getState: () => {
    currentSessionId: string | null;
    subagentLive: Record<string, SubagentLiveEntry>;
    subagentChipHidden: string[];
    subagentDismissed: string[];
    subagentStreamMsgs: Record<string, SubagentMsg[]>;
    rpTabs: { key: string; [k: string]: unknown }[];
    computerLogBySession: Record<string, unknown[]>;
    computerOpenShots: Record<number, boolean>;
  };
  setState: (patch: Partial<{
    subagentLive: Record<string, SubagentLiveEntry>;
    subagentPanelOpen: boolean;
    subagentHistory: unknown[];
    subagentChipHidden: string[];
    subagentDismissed: string[];
    subagentStreamMsgs: Record<string, SubagentMsg[]>;
    rpTabs: { key: string; [k: string]: unknown }[];
    rightPanelOpen: boolean;
    computerLogBySession: Record<string, unknown[]>;
    computerPanelOpen: boolean;
    computerOpenShots: Record<number, boolean>;
  }>) => void;
  closeRpTab: (key: string) => void;
  setTerminalOpen: (v: boolean) => void;
  activateRpTab: (key: string) => void;
}

export function createSubagentComputerController(deps: SubagentComputerDeps) {
  function loadSubagentChipHidden(): string[] {
    try {
      const a = JSON.parse(localStorage.getItem(SUBAGENT_CHIP_HIDDEN_KEY) || '[]');
      return Array.isArray(a) ? a.filter((x) => typeof x === 'string') : [];
    } catch {
      return [];
    }
  }

  function saveSubagentChipHidden() {
    try {
      localStorage.setItem(
        SUBAGENT_CHIP_HIDDEN_KEY,
        JSON.stringify(deps.getState().subagentChipHidden.slice(-40))
      );
    } catch {}
  }

  function dismissSubagentChip() {
    const st = deps.getState();
    const key = st.currentSessionId || '@new';
    if (st.subagentChipHidden.includes(key)) return;
    deps.setState({ subagentChipHidden: [...st.subagentChipHidden, key].slice(-40) });
    saveSubagentChipHidden();
  }

  function loadSubagentDismissed(): string[] {
    try {
      const a = JSON.parse(localStorage.getItem(SUBAGENT_DISMISSED_KEY) || '[]');
      return Array.isArray(a) ? a.filter((x) => typeof x === 'string') : [];
    } catch {
      return [];
    }
  }

  function dismissSubagentDispatch(dispatchId: string) {
    if (!dispatchId) return;
    const st = deps.getState();
    if (!st.subagentDismissed.includes(dispatchId)) {
      const next = [...st.subagentDismissed, dispatchId].slice(-200);
      deps.setState({ subagentDismissed: next });
      try {
        localStorage.setItem(SUBAGENT_DISMISSED_KEY, JSON.stringify(next));
      } catch {}
    }
    const key = 'subagent:' + dispatchId;
    if (st.rpTabs.some((t) => t.key === key)) deps.closeRpTab(key);
  }

  function revealSubagentChip(sid: string) {
    const cur = deps.getState().subagentChipHidden;
    if (!sid || !cur.includes(sid)) return;
    deps.setState({ subagentChipHidden: cur.filter((x) => x !== sid) });
    saveSubagentChipHidden();
  }

  function subagentStreamInit(child: string, taskText: string) {
    const msgs = deps.getState().subagentStreamMsgs;
    if (!child || msgs[child]) return;
    deps.setState({
      subagentStreamMsgs: {
        ...msgs,
        [child]: [
          { id: 'sub-u-' + child, role: 'user', content: taskText || '' },
          { id: 'sub-a-' + child, role: 'assistant', content: '', parts: [], streaming: true },
        ],
      },
    });
  }

  function subagentStreamPatch(child: string, fn: (a: SubagentMsg) => SubagentMsg) {
    const msgs = deps.getState().subagentStreamMsgs;
    const cur = msgs[child] || [
      { id: 'sub-a-' + child, role: 'assistant', content: '', parts: [], streaming: true },
    ];
    const last = cur[cur.length - 1];
    const next =
      last && last.role === 'assistant'
        ? [...cur.slice(0, -1), fn(last)]
        : [...cur, fn({ id: 'sub-a-' + child, role: 'assistant', content: '', parts: [], streaming: true })];
    deps.setState({ subagentStreamMsgs: { ...msgs, [child]: next } });
  }

  function subagentStreamSettle(child: string) {
    const msgs = deps.getState().subagentStreamMsgs;
    if (!child || !msgs[child]) return;
    subagentStreamPatch(child, (a) => ({
      ...a,
      parts: (settleThinking(a.parts || []) as SubagentPart[]).map((p) =>
        p.type === 'tool' && p.status === 'running'
          ? { ...p, status: 'fail', preview: p.preview || '已中断' }
          : p
      ),
      tools: Array.isArray(a.tools)
        ? a.tools.map((t) => (t.status === 'running' ? { ...t, status: 'fail' } : t))
        : a.tools,
      streaming: false,
    }));
  }

  function fmtSubagentTime(ts: number) {
    if (!ts) return '';
    const d = new Date(ts);
    const p = (n: number) => String(n).padStart(2, '0');
    return `${p(d.getHours())}:${p(d.getMinutes())}`;
  }

  function subagentUpsert(m: Partial<SubagentLiveEntry> & { dispatch: string }, status: string) {
    const live = deps.getState().subagentLive;
    const known = live[m.dispatch];
    if (!known && (status === 'queued' || status === 'running') && m.parent) revealSubagentChip(m.parent);
    const prev: Partial<SubagentLiveEntry> = known || {};
    deps.setState({
      subagentLive: {
        ...live,
        [m.dispatch]: {
          dispatch: m.dispatch,
          parent: m.parent || prev.parent || '',
          child: m.child || prev.child || '',
          label: m.label || prev.label || '子代理',
          model: m.model || prev.model || '',
          task: m.task || prev.task || '',
          status,
          started_at: m.started_at || prev.started_at || Date.now(),
          tokens: m.tokens ?? prev.tokens ?? 0,
          duration_ms: m.duration_ms ?? prev.duration_ms ?? 0,
          isolation: m.isolation || prev.isolation || '',
          branch: m.branch || prev.branch || '',
        },
      },
    });
  }

  function openSubagentTab(d: SubagentLiveEntry) {
    if (!d || !d.dispatch) return;
    const key = 'subagent:' + d.dispatch;
    const tabs = deps.getState().rpTabs;
    if (!tabs.some((t) => t.key === key)) {
      deps.setState({
        rpTabs: [
          ...tabs,
          {
            key,
            kind: 'subagent',
            dispatch: d.dispatch,
            title: d.label || '子代理',
            snapshot: { ...d },
          },
        ],
      });
    }
    deps.setState({ rightPanelOpen: true });
    deps.setTerminalOpen(false);
    deps.activateRpTab(key);
  }

  async function loadSubagentHistory() {
    const r = await apiGet<{ dispatches?: unknown[] }>('/api/subagents').catch(() => null);
    if (r) deps.setState({ subagentHistory: r.dispatches || [] });
  }

  async function openSubagentPanel() {
    deps.setState({ subagentPanelOpen: true });
    await loadSubagentHistory();
  }

  async function cancelSubagent(dispatch: string) {
    const r = await apiPost<{ ok?: boolean }>('/api/subagents/cancel', { dispatch }).catch(() => null);
    const live = deps.getState().subagentLive;
    if (r && r.ok && live[dispatch]) {
      deps.setState({ subagentLive: { ...live, [dispatch]: { ...live[dispatch], status: 'cancelled' } } });
    }
  }

  function subagentStatusText(s: string) {
    const map: Record<string, string> = {
      queued: '排队中',
      running: '执行中',
      done: '完成',
      cancelled: '已取消',
      timeout: '超时',
      error: '失败',
    };
    return map[s] || s || '未知';
  }

  function loadComputerLogs(): Record<string, unknown[]> {
    try {
      const m = JSON.parse(localStorage.getItem(COMPUTER_LOG_KEY) || '{}');
      return m && typeof m === 'object' ? m : {};
    } catch {
      return {};
    }
  }

  function saveComputerLogs() {
    try {
      let logs = deps.getState().computerLogBySession;
      const keys = Object.keys(logs);
      if (keys.length > 40) {
        const trimmed: Record<string, unknown[]> = {};
        for (const k of keys.slice(-40)) trimmed[k] = logs[k];
        logs = trimmed;
        deps.setState({ computerLogBySession: trimmed });
      }
      localStorage.setItem(COMPUTER_LOG_KEY, JSON.stringify(logs));
    } catch {}
  }

  function shotPathOf(line: string) {
    const m = String(line || '').match(/screenshots\/[^\s]+\.png/);
    return m ? m[0] : null;
  }

  function toggleComputerShot(i: number) {
    const shots = deps.getState().computerOpenShots;
    deps.setState({ computerOpenShots: { ...shots, [i]: !shots[i] } });
  }

  function dismissComputerHint() {
    const st = deps.getState();
    const key = st.currentSessionId || '@new';
    const logs = { ...st.computerLogBySession };
    delete logs[key];
    deps.setState({ computerLogBySession: logs });
    saveComputerLogs();
  }

  function openComputerPanel() {
    deps.setState({ computerPanelOpen: true });
  }

  function closeComputerPanel() {
    deps.setState({ computerPanelOpen: false });
  }

  return {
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
  };
}
