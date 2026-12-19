import { apiPost } from '../api';

// 子代理流补丁、安卓模拟器桥接与电脑操作实时事件表（从 App.svelte UI_OPS 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps 回调回到 App.svelte 顶层赋值。

export interface SubagentStreamTool {
  id: string;
  name: string;
  args: string;
  status: string;
}

export interface SubagentStreamMsg {
  id?: string;
  role?: string;
  content?: string;
  parts?: unknown[];
  tools?: SubagentStreamTool[];
  streaming?: boolean;
}

export interface UiOpContext {
  child?: string;
  label?: string;
  task?: string;
  text?: string;
  id?: string;
  name?: string;
  args?: string;
  ok?: boolean;
  preview?: string;
  content?: number;
  reasoning?: number;
  status?: string;
  session?: string;
  title?: string;
  on?: boolean;
  from?: string;
  key?: string;
  tab?: string;
  mode?: string;
  open?: boolean;
  path?: string;
  ext?: { title?: string; [k: string]: unknown };
  usage?: Record<string, unknown>;
  action?: unknown;
  reply?: (ok: boolean, data?: unknown) => void;
  get?: (url: string) => Promise<Record<string, unknown>>;
  params?: Record<string, unknown>;
  [k: string]: unknown;
}

export interface UiOpEntry {
  kind?: string;
  bridge?: boolean;
  perm?: string;
  title: string;
  risk?: 'safe' | 'normal' | 'destructive';
  internal?: boolean;
  args?: string;
  run: (ctx: UiOpContext) => unknown;
}

export interface SubagentOpsDeps {
  getState: () => {
    currentSessionId: string;
    computerLogBySession: Record<string, unknown[]>;
  };
  setComputerLogBySession: (v: Record<string, unknown[]>) => void;
  saveComputerLogs: () => void;
  subagentUpsert: (m: UiOpContext, status: string) => void;
  subagentStreamInit: (child: string, task: string) => void;
  subagentStreamPatch: (child: string, fn: (a: SubagentStreamMsg) => SubagentStreamMsg) => void;
  subagentStreamSettle: (child: string) => void;
  appendThinking: (parts: unknown[], text: string) => unknown[];
  appendContent: (parts: unknown[], text: string) => unknown[];
  settleThinking: (parts: unknown[]) => unknown[];
  addToolPart: (parts: unknown[], item: unknown) => unknown[];
  settleToolArgs: (parts: unknown[], idx: number, name: string, args: string) => unknown[];
  settleToolPart: (parts: unknown[], name: string, ok: boolean, preview: string, id: string) => unknown[];
  trimParts: (parts: unknown[], content: number, reasoning: number) => unknown[];
}

export function createSubagentOps(deps: SubagentOpsDeps): Record<string, UiOpEntry> {
  return {
    'subagent.queued': {
      kind: 'subagent.queued',
      title: '（内部）子代理排队',
      risk: 'safe',
      internal: true,
      args: 'dispatch/parent/label/task',
      run(m) {
        deps.subagentUpsert(m, 'queued');
      },
    },
    'subagent.spawned': {
      kind: 'subagent.spawned',
      title: '（内部）子代理派发',
      risk: 'safe',
      internal: true,
      args: 'dispatch/parent/child/label/model/task',
      run(m) {
        deps.subagentUpsert(m, 'running');
        if (m.child) deps.subagentStreamInit(m.child, m.task || m.label || '');
      },
    },
    'subagent.stream.reasoning': {
      kind: 'subagent.stream.reasoning',
      title: '（内部）子代理思考流',
      risk: 'safe',
      internal: true,
      args: 'child/text',
      run(m) {
        if (m.child && m.text) {
          const text = m.text;
          deps.subagentStreamPatch(m.child, (a) => ({
            ...a,
            parts: deps.appendThinking(a.parts || [], text),
            streaming: true,
          }));
        }
      },
    },
    'subagent.stream.content': {
      kind: 'subagent.stream.content',
      title: '（内部）子代理正文流',
      risk: 'safe',
      internal: true,
      args: 'child/text',
      run(m) {
        if (m.child && m.text) {
          const text = m.text;
          deps.subagentStreamPatch(m.child, (a) => ({
            ...a,
            content: (a.content || '') + text,
            parts: deps.appendContent(a.parts || [], text),
            streaming: true,
          }));
        }
      },
    },
    'subagent.stream.tool_call': {
      kind: 'subagent.stream.tool_call',
      title: '（内部）子代理工具调用',
      risk: 'safe',
      internal: true,
      args: 'child/id/name/args',
      run(m) {
        if (m.child && m.name) {
          const name = m.name;
          deps.subagentStreamPatch(m.child, (a) => {
            const tools = a.tools || [];
            const cid = m.id || '';
            const dup = cid ? tools.findIndex((t) => t.id === cid) : -1;
            if (dup >= 0) {
              const nextTools = tools.slice();
              nextTools[dup] = { ...nextTools[dup], name, args: m.args || '' };
              return {
                ...a,
                tools: nextTools,
                parts: deps.settleToolArgs(a.parts || [], dup, name, m.args || ''),
                streaming: true,
              };
            }
            const toolIndex = tools.length;
            return {
              ...a,
              tools: [...tools, { id: cid, name, args: m.args || '', status: 'running' }],
              parts: deps.addToolPart(deps.settleThinking(a.parts || []), {
                toolIndex,
                id: cid,
                name,
                args: m.args || '',
                status: 'running',
              }),
              streaming: true,
            };
          });
        }
      },
    },
    'subagent.stream.tool_args': {
      kind: 'subagent.stream.tool_args',
      title: '（内部）子代理工具参数',
      risk: 'safe',
      internal: true,
      args: 'child/id/name/args',
      run(m) {
        if (m.child && m.name) {
          const name = m.name;
          deps.subagentStreamPatch(m.child, (a) => {
            const tools = a.tools || [];
            const cid = m.id || '';
            let hit = cid ? tools.findIndex((t) => t.id === cid) : -1;
            if (hit < 0) {
              for (let i = tools.length - 1; i >= 0; i--) {
                if (tools[i].name === name && tools[i].status === 'running') {
                  hit = i;
                  break;
                }
              }
            }
            if (hit < 0) {
              const toolIndex = tools.length;
              return {
                ...a,
                tools: [...tools, { id: cid, name, args: m.args || '', status: 'running' }],
                parts: deps.addToolPart(deps.settleThinking(a.parts || []), {
                  toolIndex,
                  id: cid,
                  name,
                  args: m.args || '',
                  status: 'running',
                }),
                streaming: true,
              };
            }
            const nextTools = tools.slice();
            nextTools[hit] = { ...nextTools[hit], args: m.args || '' };
            return {
              ...a,
              tools: nextTools,
              parts: deps.settleToolArgs(a.parts || [], hit, name, m.args || ''),
              streaming: true,
            };
          });
        }
      },
    },
    'subagent.stream.tool_result': {
      kind: 'subagent.stream.tool_result',
      title: '（内部）子代理工具结果',
      risk: 'safe',
      internal: true,
      args: 'child/id/name/ok/preview',
      run(m) {
        if (m.child && m.name) {
          const name = m.name;
          deps.subagentStreamPatch(m.child, (a) => ({
            ...a,
            parts: deps.settleToolPart(a.parts || [], name, !!m.ok, m.preview || '', m.id || ''),
            streaming: true,
          }));
        }
      },
    },
    'subagent.stream.step_reset': {
      kind: 'subagent.stream.step_reset',
      title: '（内部）子代理步回退',
      risk: 'safe',
      internal: true,
      args: 'child/content/reasoning',
      run(m) {
        if (m.child) {
          deps.subagentStreamPatch(m.child, (a) => ({
            ...a,
            parts: deps.trimParts(a.parts || [], m.content || 0, m.reasoning || 0),
          }));
        }
      },
    },
    'subagent.done': {
      kind: 'subagent.done',
      title: '（内部）子代理完成',
      risk: 'safe',
      internal: true,
      args: 'dispatch/parent/child/label/status/tokens/duration_ms',
      run(m) {
        deps.subagentUpsert(m, m.status || 'done');
        if (m.child) deps.subagentStreamSettle(m.child);
      },
    },
    'subagent.cancelled': {
      kind: 'subagent.cancelled',
      title: '（内部）子代理取消',
      risk: 'safe',
      internal: true,
      args: 'dispatch/parent/child',
      run(m) {
        deps.subagentUpsert(m, 'cancelled');
        if (m.child) deps.subagentStreamSettle(m.child);
      },
    },

    // —— 安卓模拟器插件面板 ——
    'android.state': {
      bridge: true,
      title: '读安卓模拟器状态',
      async run({ reply, get }) {
        reply?.(true, await get?.('/api/android/state'));
      },
    },
    'android.frame': {
      bridge: true,
      title: '读当前帧快照（带 seq：没变只回小 JSON 不带图；无帧全 null）',
      async run({ reply, get, params }) {
        const seq = params?.seq;
        const s = seq != null ? `?seq=${encodeURIComponent(String(seq))}` : '';
        reply?.(true, await get?.('/api/android/frame' + s));
      },
    },
    'android.action': {
      bridge: true,
      perm: 'android.control',
      title: '安卓动作（ep=start/stop/touch/key + payload）',
      async run({ reply, params }) {
        const ep = String(params?.ep || '');
        if (!['start', 'stop', 'touch', 'key'].includes(ep)) {
          return reply?.(false, '不支持的动作: ' + ep);
        }
        try {
          const j = await apiPost<{ error?: string }>('/api/android/' + ep, params?.payload || {});
          !j.error ? reply?.(true, j) : reply?.(false, j.error);
        } catch (e: unknown) {
          reply?.(false, e instanceof Error ? e.message : String(e));
        }
      },
    },

    // —— 操作电脑实时动作 ——
    'computer.action': {
      kind: 'computer.action',
      title: '（内部）电脑操作动作',
      risk: 'safe',
      internal: true,
      args: 'action/screenshot',
      run(m) {
        const { currentSessionId, computerLogBySession } = deps.getState();
        const key = m.session || currentSessionId || '@new';
        if (!m.action) return;
        const log = computerLogBySession[key] || [];
        deps.setComputerLogBySession({ ...computerLogBySession, [key]: [m.action, ...log].slice(0, 50) });
        deps.saveComputerLogs();
      },
    },
  };
}
