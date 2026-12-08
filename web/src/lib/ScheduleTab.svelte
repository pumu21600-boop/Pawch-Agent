<script>
  import Select from '../Select.svelte';
  import ScheduleCronPicker from '../ScheduleCronPicker.svelte';

  export let tab = '';
  export let workspace = '';
  export let recentWorkspaces = [];
  export let sessions = [];
  export let currentSessionId = '';
  export let language = 'zh';

  // —— 定时任务（cron 到点唤醒无头会话；完成状态直接落卡片）——
  let schedulesData = [];
  let schedMsg = '';
  // 操作类提示只在本页停留期间有效，下次进入本页（切页签/重开设置）就清
  $: if (tab === 'schedule') schedMsg = '';
  // 通用确认弹窗（桌面壳 WebView2 不实现 window.confirm，同 App 侧 ConfirmModal）
  let confirmModal = null;
  function confirmAsk(text) {
    return new Promise((resolve) => {
      confirmModal = { text, resolve };
    });
  }
  let schedLoading = false;
  let schedSaving = false;
  // 渠道配置候选（执行模型选择；GET /api/settings 的 configs，含 id/label/model/models）
  let schedConfigs = [];
  // 编辑器：null = 关；isNew = 新建（id 空）。档位三档语义见 SCHED_MODES
  let schedEditor = null;
  // 列表里展开详情的任务 id（同一时间只展开一条）
  let schedOpenId = null;
  function toggleSchedDetail(id) {
    schedOpenId = schedOpenId === id ? null : id;
  }
  // 三档（2026-11-08 与「高危」下拉合并成一个：无人值守没有人点允许，高危策略由
  // 档位推导——只读/自动命中审批一律拒绝并回喂，完全访问全免审，
  // 后端 schedule::unattended_on_approval；标签不带括号说明）
  const SCHED_MODES = [
    { value: 'read-only', label: '只读' },
    { value: 'auto', label: '自动' },
    { value: 'full-access', label: '完全访问' },
  ];
  // 老任务档位归一（旧档名/空串 → 三档之一，映射与后端 normalize_mode 一致）
  function normApprovalMode(v) {
    const s = String(v || '').trim();
    if (s === 'suggest' || s === 'sandbox') return 'read-only';
    if (s === '' || s === 'auto-edit' || s === 'full-auto') return 'auto';
    if (s === 'read-only' || s === 'auto' || s === 'full-access') return s;
    return 'auto';
  }
  function schedModeText(t) {
    const m = normApprovalMode(t.approval_mode);
    return (SCHED_MODES.find((x) => x.value === m) || SCHED_MODES[1]).label;
  }
  // 工作区：默认跟随触发时的当前工作区；下拉里给最近项目（去重）
  function wsLabel(w) {
    return String(w).split(/[\\/]/).filter(Boolean).pop() || w;
  }
  // 2026-10-08 修：options={fn()} 在模板里不建依赖（Svelte4 只跟踪表达式直接引用
  // 的变量，函数体里读的 schedConfigs/workspace/recentWorkspaces 换了不重算）——
  // 真机实测：列表还在加载时开编辑器，供应商下拉永远只有「跟随当前激活配置」一项。
  // 改走响应式声明：$: 语句跟踪函数体依赖，源数据一换选项就重算。
  $: wsOpts = wsOptions();
  function normWs(p) {
    return String(p || '').trim().replace(/[\\/]+$/, '').replace(/\\/g, '/').toLowerCase();
  }
  function newFixedSessionId() {
    return typeof crypto !== 'undefined' && crypto.randomUUID
      ? crypto.randomUUID()
      : `sched-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  }
  function defaultFixedSessionId(list, curId, targetWs) {
    const wsKey = normWs(targetWs);
    const arr = Array.isArray(list) ? list : [];
    const matchWs = (s) => !wsKey || (s && normWs(s.workspace) === wsKey);
    const cur = curId ? arr.find((s) => s && s.id === curId) : null;
    if (cur && matchWs(cur)) return cur.id;
    const first = arr.find(matchWs);
    if (first) return first.id;
    return newFixedSessionId();
  }
  function fixedSessionOptions(list, curId, selectedId, targetWs) {
    const opts = [];
    const seen = new Set();
    const wsKey = normWs(targetWs);
    const arr = Array.isArray(list) ? list : [];
    const matchWs = (s) => !wsKey || (s && normWs(s.workspace) === wsKey);
    const cur = curId ? arr.find((s) => s && s.id === curId) : null;
    if (cur && matchWs(cur)) {
      seen.add(cur.id);
      const t = (cur.title || '').trim() || cur.id.slice(0, 8);
      opts.push({ value: cur.id, label: `当前对话 · ${t}`, hint: cur.id.slice(0, 8) });
    }
    for (const s of arr) {
      if (!s || !s.id || seen.has(s.id) || !matchWs(s)) continue;
      seen.add(s.id);
      const title = (s.title || '').trim() || s.id.slice(0, 8);
      opts.push({ value: s.id, label: title, hint: s.id.slice(0, 8) });
    }
    const sel = String(selectedId || '').trim();
    if (sel && !seen.has(sel)) {
      opts.push({ value: sel, label: `指定会话 · ${sel.slice(0, 12)}`, hint: '未开过' });
    }
    return opts;
  }
  $: effectiveSchedWs = (schedEditor && schedEditor.workspace) || workspace;
  $: fixedSessOpts = fixedSessionOptions(sessions, currentSessionId, schedEditor && schedEditor.session_id, effectiveSchedWs);
  // —— 模型二级菜单（与功能桥接同款）：首项跟随当前激活配置，下面按渠道分组、
  // 点渠道展开它名下的模型。值编码成 "配置id::模型"，选中时拆回 config_id/model
  // 两个字段存（后端字段不动，落库值与旧任务一致）。
  function schedModelsOf(c) {
    return (c.models && c.models.length ? c.models : [c.model]).filter(Boolean);
  }
  // 编辑回显：config_id+model → 复合值。老任务只存了配置 id 的规范成「id::该配置
  // 当前模型」（与功能桥接的取值规范化同款），否则会跟分组里同一条模型各显示一遍
  function schedModelValue(e) {
    if (!e || !e.config_id) return '';
    const c = schedConfigs.find((x) => x.id === e.config_id);
    const m = String(e.model || '').trim() || (c ? String(c.model || schedModelsOf(c)[0] || '').trim() : '');
    return m ? `${e.config_id}::${m}` : e.config_id;
  }
  $: schedModelOpts = (() => {
    const opts = [{ value: '', label: '跟随当前激活配置' }];
    for (const c of schedConfigs) {
      const items = schedModelsOf(c).map((m) => ({ value: `${c.id}::${m}`, label: m }));
      if (items.length) opts.push({ group: c.name, items });
    }
    // 当前值不在任何分组里（配置被删）时补一条回显项，别让下拉空着
    const cur = schedEditor ? schedModelValue(schedEditor) : '';
    if (cur && !opts.some((o) => o.group && o.items.some((it) => it.value === cur))) {
      const model = String((schedEditor && schedEditor.model) || '').trim();
      opts.splice(1, 0, { value: cur, label: model ? `配置已不在 · ${model}` : cur });
    }
    return opts;
  })();
  // 选中值同样走 $: 声明——模板里调函数读不到函数体里的 schedConfigs（同上面那个坑）
  $: schedModelCur = schedEditor ? schedModelValue(schedEditor) : '';
  function wsOptions() {
    const seen = new Set();
    const opts = [{ value: '', label: '跟随当前工作区' }];
    for (const w of [workspace, ...recentWorkspaces]) {
      if (w && !seen.has(w)) {
        seen.add(w);
        opts.push({ value: w, label: wsLabel(w) });
      }
    }
    return opts;
  }
  async function loadSchedules() {
    schedLoading = true;
    // 只清上一次加载留下的「读取失败」：操作反馈（已保存/触发失败…）留到下一次操作，
    // 不被加载抹掉。2026-10-08 修：这行原在 try/catch 之后——catch 刚设的错误
    // 在同一同步块里又被无条件擦掉，「服务没起时读取失败」永远看不见（死代码）。
    if (schedMsg.startsWith('读取失败')) schedMsg = '';
    try {
      const [r, st] = await Promise.all([
        fetch('/api/schedules').then((r) => r.json()),
        fetch('/api/settings', { cache: 'no-store' }).then((r) => r.json()).catch(() => ({})),
      ]);
      schedConfigs = (st.configs || []).map((c) => ({
        id: c.id,
        name: c.name || c.provider_id || c.id.slice(0, 8),
        model: c.model || '',
        models: c.models || [],
        context_length: c.context_length || 0,
      }));
      schedulesData = r.schedules || [];
    } catch (e) {
      schedMsg = `读取失败: ${e.message || e}`;
    } finally {
      schedLoading = false;
    }
    // 只清自己留下的读取失败：操作反馈（已保存/触发失败…）留到下一次操作，不被加载抹掉
    if (schedMsg.startsWith('读取失败')) schedMsg = '';
  }
  function newSchedule() {
    schedMsg = '';
    schedOpenId = null;
    // 输入框一律留空不预填：cron/超时都有占位提示，留空走默认（超时缺省 1800）
    schedEditor = {
      id: '',
      name: '',
      kind: 'message',
      cron: '',
      once_ts: 0,
      message: '',
      memory_days: '',
      session_mode: 'new',
      session_id: '',
      workspace: '',
      approval_mode: 'auto',
      enabled: true,
      timeout_secs: '',
      budget_tokens: '',
      config_id: '',
      model: '',
      isNew: true,
      next_run_ts: 0,
    };
  }
  function editSchedule(t) {
    // 已完成的单次任务：打开编辑即重新启用，保存后回到「待运行」（时间要改到将来）
    const revive = t.once_ts > 0 && t.last_status === 'done' && t.enabled === false;
    schedMsg = revive ? '已完成的单次任务：保存会重新启用，请把时间改到将来' : '';
    // 任务类型已统一为「发消息」：老记忆提醒任务编辑时把回顾指令落成普通消息正文
    const isMemory = (t.kind || 'message') === 'memory';
    const message = isMemory ? `回顾最近 ${t.memory_days || 3} 天的对话，找出要跟进的事项。` : t.message || '';
    // 超时回显为空 + 占位符，不显示突兀的 0；保存时留空按 1800 发（见 saveSchedule）
    schedEditor = {
      ...t,
      kind: 'message',
      message,
      enabled: revive ? true : t.enabled !== false,
      isNew: false,
      timeout_secs: Number(t.timeout_secs) || '',
      memory_days: t.memory_days || '',
      budget_tokens: t.budget_tokens ? Number(t.budget_tokens) : '',
      approval_mode: normApprovalMode(t.approval_mode),
      config_id: t.config_id || '',
      model: t.model || '',
      next_run_ts: revive ? 0 : Number(t.next_run_ts) || 0,
    };
    schedOpenId = null;
  }
  async function saveSchedule() {
    const e = schedEditor;
    if (!e || schedSaving) return;
    // body 先组装：fetch 调用点往后 16 行内必须出现 .json()（scripts/check_fetch_json.mjs 硬体检）
    const body = {
      id: e.id || '',
      name: e.name,
      kind: 'message',
      cron: e.cron,
      once_ts: Number(e.once_ts) || 0,
      message: e.message,
      memory_days: Number(e.memory_days) || 3,
      session_mode: e.session_mode,
      session_id: e.session_id,
      workspace: e.workspace || '',
      approval_mode: e.approval_mode,
      enabled: e.enabled !== false,
      // 留空 = 1800（与服务端 DEFAULT_TIMEOUT_SECS 对齐，显式发值不靠「0 走默认」隐式契约，F10）
      timeout_secs: Number(e.timeout_secs) || 1800,
      // 上下文上限（tokens）：留空=0=跟全局/渠道口径，填了本任务硬覆盖
      budget_tokens: Number(e.budget_tokens) || 0,
      config_id: e.config_id || '',
      model: e.model || '',
    };
    if (!String(body.name || '').trim()) {
      schedMsg = '任务名称不能为空';
      return;
    }
    if (!String(body.message || '').trim()) {
      schedMsg = '唤醒消息不能为空';
      return;
    }
    if (body.session_mode === 'fixed' && !String(body.session_id || '').trim()) {
      schedMsg = '请选择目标会话';
      return;
    }
    // 单次模式没选时间（或周期模式没产出 cron）：本地拦下，不发请求
    if (!String(body.cron || '').trim() && !body.once_ts) {
      schedMsg = '还没选执行时间';
      return;
    }
    // 单次时间已过：本地直接提示，不等服务端校验（已跑完停用的任务编辑不受限，与服务端口径一致）
    if (body.once_ts && body.enabled && body.once_ts <= Math.floor(Date.now() / 1000)) {
      schedMsg = '单次任务的时间要设在将来';
      return;
    }
    schedSaving = true;
    try {
      const r = await fetch('/api/schedules', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      }).then((r) => r.json());
      if (r.ok) {
        schedEditor = null;
        schedOpenId = null;
        await loadSchedules();
        schedMsg = '已保存'; // 放在加载之后：loadSchedules 会清提示，顺序反了就被抹掉
      } else {
        schedMsg = `保存失败: ${r.error}`;
        // 编辑器里挂着的任务已从列表消失（被删除/外部清掉）：关掉编辑器，说人话
        if (String(r.error || '').includes('任务不存在')) {
          schedEditor = null;
          schedMsg = '这条任务已不在列表里（可能已被删除），请重新创建';
        }
      }
    } catch (err) {
      schedMsg = `保存失败: ${err.message || err}`;
    } finally {
      schedSaving = false;
    }
  }
  async function deleteSchedule(id) {
    if (!(await confirmAsk('删除这条定时任务？（已跑出的会话与记录保留）'))) return;
    try {
      const r = await fetch(`/api/schedules?id=${encodeURIComponent(id)}`, { method: 'DELETE' }).then((r) => r.json());
      if (r.ok) {
        if (schedOpenId === id) schedOpenId = null;
        await loadSchedules();
        schedMsg = '已删除';
      } else {
        schedMsg = `删除失败: ${r.error}`;
      }
    } catch (e) {
      schedMsg = `删除失败: ${e.message || e}`;
    }
  }
  // 列表里的启停开关：保存接口是整条覆盖，按任务原字段组 body 只翻 enabled
  let togglingIds = {};
  function scheduleBody(t, enabled) {
    return {
      id: t.id,
      name: t.name,
      kind: t.kind || 'message',
      cron: t.cron || '',
      once_ts: Number(t.once_ts) || 0,
      message: t.message || '',
      memory_days: Number(t.memory_days) || 3,
      session_mode: t.session_mode || 'new',
      session_id: t.session_id || '',
      workspace: t.workspace || '',
      approval_mode: normApprovalMode(t.approval_mode),
      enabled,
      timeout_secs: Number(t.timeout_secs) || 1800,
      budget_tokens: Number(t.budget_tokens) || 0,
      config_id: t.config_id || '',
      model: t.model || '',
    };
  }
  async function toggleSchedule(t) {
    if (togglingIds[t.id]) return;
    const turnOn = t.enabled === false;
    if (turnOn && Number(t.once_ts) > 0 && Number(t.once_ts) <= Math.floor(Date.now() / 1000)) {
      schedMsg = '已完成的单次任务请点编辑，把时间改到将来后再启用';
      return;
    }
    togglingIds = { ...togglingIds, [t.id]: true };
    try {
      const r = await fetch('/api/schedules', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(scheduleBody(t, turnOn)),
      }).then((r) => r.json());
      if (r.ok) {
        await loadSchedules();
        schedMsg = turnOn ? '已启用' : '已停用';
      } else {
        schedMsg = `操作失败: ${r.error}`;
      }
    } catch (e) {
      schedMsg = `操作失败: ${e.message || e}`;
    } finally {
      togglingIds = { ...togglingIds, [t.id]: false };
    }
  }
  function schedLastTs(t) {
    return Math.max(Number(t.last_run_ts) || 0, Number(t.last_manual_ts) || 0);
  }
  function schedMessageText(t) {
    if ((t.kind || 'message') === 'memory') {
      return `到点回顾最近 ${t.memory_days || 3} 天的对话，找出要跟进的事项。`;
    }
    return t.message || '';
  }
  function schedConfigText(t) {
    if (!t.config_id) return '跟随当前激活配置';
    const cfg = schedConfigs.find((c) => c.id === t.config_id);
    const name = cfg?.name || String(t.config_id).slice(0, 8);
    return t.model ? `${name} · ${t.model}` : name;
  }
  function schedSessionText(t) {
    return t.session_mode === 'fixed' ? '固定会话' : '每轮新会话';
  }
  function schedBudgetText(t) {
    return t.budget_tokens ? `${Number(t.budget_tokens).toLocaleString()} tokens` : '跟随全局/渠道';
  }
  // 列表分组：周期任务 / 单次任务；组内保持原始位置，不按启停或时间重新沉底
  $: schedGroups = (() => {
    const recurring = [];
    const once = [];
    for (const t of schedulesData) (Number(t.once_ts) > 0 ? once : recurring).push(t);
    return [
      { title: '周期任务', items: recurring },
      { title: '单次任务', items: once },
    ].filter((g) => g.items.length);
  })();
  // unix 秒 → 本地时间字符串（定时任务的运行时间展示）
  function fmtTs(ts) {
    if (!ts) return '—';
    const d = new Date(ts * 1000);
    const p = (n) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
  }
  function fmtShortTs(ts) {
    const s = fmtTs(ts);
    return s === '—' ? '' : s.slice(5);
  }
  function schedState(t) {
    // 状态位只表示「当前」：启用的任务一律待运行；上次结果和时间在摘要/详情里，
    // 不再把「上次完成/上次出错」顶成状态（2026-12-06 用户）。
    if (t.enabled === false) {
      if (Number(t.once_ts) > 0 && (t.last_status || '') === 'done') return { cls: 'done', text: '已完成' };
      return { cls: '', text: '' };
    }
    return { cls: 'run', text: '待运行' };
  }
  // 组件化回归修复（审计 02）：响应式声明必须在 <script> 顶层——原先缩进在 fmtTs
  // 函数体内被 Svelte 当普通 JS 标签编译，切页签永远不会自动拉列表
  $: if (tab === 'schedule') loadSchedules();
</script>

      {#if tab === 'schedule'}
        <div class="sub-row">
          <button class="btn primary btn-plus" on:click={newSchedule}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
            新建任务
          </button>
          <button class="icon-act" title="刷新" aria-label="刷新" on:click={loadSchedules}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
          </button>
          <span class="hint">{schedMsg}</span>
        </div>
        {#if schedEditor}
          <div class="sched-form">
            <div class="g-sec">
              <div class="g-sec-title">基本信息</div>
              <div class="g-box">
                <div class="f-row">
                  <span class="f-label">名称</span>
                  <div class="f-ctrl"><input class="inp" bind:value={schedEditor.name} /></div>
                </div>
              </div>
            </div>

            <div class="g-sec">
              <div class="g-sec-title">
                <span>执行时间</span>
                {#if schedEditor.enabled !== false && schedEditor.next_run_ts}<span class="sec-side">下次运行 {fmtShortTs(schedEditor.next_run_ts)}</span>{/if}
              </div>
              <div class="g-box">
                <ScheduleCronPicker bind:cron={schedEditor.cron} bind:onceTs={schedEditor.once_ts} {language} />
              </div>
            </div>

            <div class="g-sec">
              <div class="g-sec-title">消息</div>
              <div class="g-box">
                <div class="g-editor">
                  <textarea class="ta" spellcheck="false" bind:value={schedEditor.message}></textarea>
                </div>
              </div>
            </div>

            <div class="g-sec">
              <div class="g-sec-title">执行设置</div>
              <div class="g-box">
                <div class="f-row">
                  <span class="f-label">工作区</span>
                  <div class="f-ctrl">
                    <Select
                      value={schedEditor.workspace || ''}
                      title="工作区"
                      options={wsOpts}
                      on:change={(e) => {
                        schedEditor.workspace = e.detail;
                        if (schedEditor.session_mode === 'fixed') {
                          const wsKey = normWs(e.detail || workspace);
                          const cur = sessions.find((s) => s && s.id === schedEditor.session_id);
                          if (cur && wsKey && normWs(cur.workspace) !== wsKey) {
                            schedEditor.session_id = defaultFixedSessionId(sessions, currentSessionId, e.detail || workspace);
                          }
                        }
                      }}
                    />
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">模型</span>
                  <div class="f-ctrl">
                    <!-- 与功能桥接同款二级菜单：点渠道展开模型；值 = 配置id::模型，拆回两字段存 -->
                    <Select
                      accentSelected
                      value={schedModelCur}
                      title="执行模型：留空跟随当前激活配置；点渠道名展开后选模型"
                      options={schedModelOpts}
                      on:change={(e) => {
                        const v = String(e.detail || '');
                        const i = v.indexOf('::');
                        schedEditor.config_id = i < 0 ? v : v.slice(0, i);
                        schedEditor.model = i < 0 ? '' : v.slice(i + 2);
                      }}
                    />
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">会话模式</span>
                  <div class="f-ctrl">
                    <Select
                      value={schedEditor.session_mode}
                      title="会话模式"
                      options={[
                        { value: 'new', label: '每轮新会话' },
                        { value: 'fixed', label: '固定会话' },
                      ]}
                      on:change={(e) => {
                        schedEditor.session_mode = e.detail;
                        if (e.detail === 'fixed' && !String(schedEditor.session_id || '').trim()) {
                          schedEditor.session_id = defaultFixedSessionId(sessions, currentSessionId, schedEditor.workspace || workspace);
                        }
                      }}
                    />
                  </div>
                </div>
                {#if schedEditor.session_mode === 'fixed'}
                  <div class="f-row">
                    <span class="f-label">目标会话</span>
                    <div class="f-ctrl">
                      <Select
                        value={schedEditor.session_id}
                        title="目标会话"
                        options={fixedSessOpts}
                        on:change={(e) => {
                          schedEditor.session_id = e.detail;
                        }}
                      />
                    </div>
                  </div>
                {/if}
                <div class="f-row">
                  <span class="f-label">审批档位</span>
                  <div class="f-ctrl">
                    <!-- 高危策略由档位推导——只读/自动命中审批拒绝、完全访问全免审 -->
                    <Select
                      value={schedEditor.approval_mode}
                      title="审批档位"
                      options={SCHED_MODES}
                      on:change={(e) => (schedEditor.approval_mode = e.detail)}
                    />
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">超时上限</span>
                  <div class="f-ctrl">
                    <div class="ctrl-num">
                      <input class="inp" type="number" min="0" bind:value={schedEditor.timeout_secs} />
                      <span class="unit">秒</span>
                    </div>
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">上下文上限</span>
                  <div class="f-ctrl">
                    <div class="ctrl-num">
                      <input
                        class="inp"
                        type="number"
                        min="0"
                        bind:value={schedEditor.budget_tokens}
                        title="本任务的上下文 token 预算。留空=跟全局设置或渠道的 context_length；要读更多历史、不想被过早裁剪就填大值。超过模型真实窗口会报错，按你渠道的量力填。"
                      />
                      <span class="unit">tokens</span>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <div class="form-actions">
              <button class="btn" on:click={() => (schedEditor = null)}>取消</button>
              <button class="btn primary" on:click={saveSchedule} disabled={schedSaving}>{schedSaving ? '保存中…' : '保存'}</button>
            </div>
          </div>
        <!-- 与技能页同款：编辑器开着只留编辑器，列表让位（2026-10-05 真机实测回归：
             编辑时该任务还挂在下面） -->
        {:else if schedLoading && !schedulesData.length}
          <div class="trace-empty">加载中…</div>
        {:else if schedGroups.length}
          <div class="sched-groups">
            {#each schedGroups as g (g.title)}
              <section class="g-sec">
                <div class="g-sec-title">{g.title}</div>
                <div class="g-box">
                  {#each g.items as t (t.id)}
                    {@const st = schedState(t)}
                    {@const open = schedOpenId === t.id}
                    {@const last = schedLastTs(t)}
                    {@const next = Number(t.next_run_ts) || 0}
                    <div class="s-card" class:off={t.enabled === false}>
                      <div class="s-head">
                        <div class="s-task">
                          <div class="s-ico">
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/></svg>
                          </div>
                          <div class="s-meta">
                            <span class="s-name" title={t.name}>{t.name}</span>
                            {#if last || (next && t.enabled !== false)}
                              <div class="s-summary">
                                {#if last}<span>上次 {fmtShortTs(last)}</span>{/if}
                                {#if next && t.enabled !== false}<span>下次 {fmtShortTs(next)}</span>{/if}
                              </div>
                            {/if}
                          </div>
                        </div>
                        {#if st.text}<span class="s-state {st.cls}"><span class="s-dot"></span>{st.text}</span>{/if}
                        <div class="s-ctrl">
                          <button
                            class="switch"
                            class:on={t.enabled !== false}
                            role="switch"
                            aria-checked={t.enabled !== false}
                            aria-label={t.enabled !== false ? '停用' : '启用'}
                            disabled={togglingIds[t.id]}
                            on:click={() => toggleSchedule(t)}
                          >
                            <span class="knob"></span>
                          </button>
                          <button class="s-act" title="编辑" aria-label="编辑" on:click={() => editSchedule(t)}>
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/></svg>
                          </button>
                          <button class="s-act del" title="删除" aria-label="删除" on:click={() => deleteSchedule(t.id)}>
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
                          </button>
                          <svg
                            class="s-caret"
                            class:open
                            viewBox="0 0 24 24"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="2"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                            on:click={() => toggleSchedDetail(t.id)}
                          ><path d="m6 9 6 6 6-6"/></svg>
                        </div>
                      </div>
                      {#if open}
                        <div class="s-detail">
                          <div class="s-kv"><span class="s-k">任务内容</span><span class="s-v">{schedMessageText(t)}</span></div>
                          <div class="s-kv"><span class="s-k">执行频率</span><span class="s-v">{t.cron_text}</span></div>
                          <div class="s-kv"><span class="s-k">工作区</span><span class="s-v">{t.workspace ? wsLabel(t.workspace) : '跟随当前工作区'}</span></div>
                          <div class="s-kv"><span class="s-k">执行模型</span><span class="s-v">{schedConfigText(t)}</span></div>
                          <div class="s-kv"><span class="s-k">审批档位</span><span class="s-v">{schedModeText(t)}</span></div>
                          <div class="s-kv"><span class="s-k">会话模式</span><span class="s-v">{schedSessionText(t)}</span></div>
                          <div class="s-kv"><span class="s-k">超时上限</span><span class="s-v">{Number(t.timeout_secs) || 1800} 秒</span></div>
                          <div class="s-kv"><span class="s-k">上下文上限</span><span class="s-v">{schedBudgetText(t)}</span></div>
                          {#if t.last_error}<div class="s-kv"><span class="s-k">上次错误</span><span class="s-v">{t.last_error}</span></div>{/if}
                        </div>
                      {/if}
                    </div>
                  {/each}
                </div>
              </section>
            {/each}
          </div>
        {/if}
      {/if}

      {#if confirmModal}
        <div class="modal-backdrop" on:click={() => { const r = confirmModal.resolve; confirmModal = null; r(false); }}>
          <div class="modal confirm-modal" on:click|stopPropagation>
            <div class="modal-head">
              <b>确认删除</b>
              <span class="flex-sp"></span>
              <button class="btn ghost confirm-x" title="关闭" aria-label="关闭" on:click={() => { const r = confirmModal.resolve; confirmModal = null; r(false); }}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
              </button>
            </div>
            <div class="confirm-text">{confirmModal.text}</div>
            <div class="confirm-actions">
              <button class="btn" on:click={() => { const r = confirmModal.resolve; confirmModal = null; r(false); }}>取消</button>
              <button class="btn strong danger" on:click={() => { const r = confirmModal.resolve; confirmModal = null; r(true); }}>删除</button>
            </div>
          </div>
        </div>
      {/if}

<style>
  .confirm-modal {
    width: min(420px, 92vw);
  }
  .confirm-modal .modal-head {
    padding-bottom: 10px;
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .confirm-x {
    width: 30px;
    height: 30px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
  }
  .confirm-x svg {
    width: 14px;
    height: 14px;
  }
  .confirm-text {
    white-space: pre-line;
    font-size: 13px;
    line-height: 1.75;
    color: var(--g7);
  }
  .confirm-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }

  /* —— 编辑表单：无标题，分区 + 大框，左侧标题、右侧等宽控件 —— */
  .sched-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    margin-top: 0;
  }
  .g-sec { display: flex; flex-direction: column; gap: 8px; }
  .g-sec-title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .sec-side {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
  }
  .g-box {
    /* 2026-12-08 用户：浅色下白框 → 统一控件口径 1px --settings-nav-line */
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    padding: 0 12px;
    background: transparent;
  }
  .f-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 10px 0;
  }
  .f-row + .f-row { border-top: 1px solid var(--settings-nav-line); }
  .f-label {
    flex: none;
    width: 72px;
    font-size: 13px;
    color: var(--g7);
  }
  .f-ctrl {
    flex: none;
    width: 200px;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }
  .f-ctrl :global(.csel-label) {
    flex: 1;
    text-align: center;
  }
  .inp {
    width: 100%;
    height: 32px;
    box-sizing: border-box;
    padding: 0 10px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 7px;
    background: transparent;
    color: var(--g7);
    font: inherit;
    font-size: 12.5px;
    text-align: center;
    outline: none;
  }
  .inp::placeholder { color: var(--g5); }
  .inp:focus { border-color: var(--g5); }
  .ctrl-num { display: flex; align-items: center; gap: 8px; width: 100%; }
  .ctrl-num .inp { flex: 1; width: auto; min-width: 0; }
  .ctrl-num .unit {
    flex: none;
    width: 40px;
    text-align: center;
    font-size: 12px;
    color: var(--g5);
  }
  .g-editor { padding: 10px 0 12px; }
  .ta {
    display: block;
    width: 100%;
    height: 120px;
    resize: vertical;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g6);
    font: 12.5px/1.7 Consolas, 'Courier New', monospace;
    outline: none;
  }
  .ta::placeholder { color: var(--g5); }
  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
    padding-top: 4px;
  }

  /* —— 列表：图标 + 标题 / 中间状态 / 右侧操作 —— */
  .sched-groups {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  /* 首个分组贴近「新建任务」，和插件页的首块对齐（父级 settings-content 有 20px flex gap） */
  .sub-row + .sched-groups {
    margin-top: -10px;
  }
  .s-card { padding: 9px 0; }
  .s-card + .s-card { border-top: 1px solid var(--settings-nav-line); }
  .s-card.off .s-name,
  .s-card.off .s-summary,
  .s-card.off .s-ico { opacity: 0.65; }
  .s-head {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    align-items: center;
    column-gap: 14px;
    min-width: 0;
  }
  .s-task { grid-column: 1; display: flex; align-items: center; gap: 10px; min-width: 0; }
  .s-ico {
    width: 34px;
    height: 34px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 9px;
    background: var(--veil);
    color: var(--g6);
  }
  .s-ico svg { width: 18px; height: 18px; }
  .s-meta { display: flex; flex-direction: column; gap: 3px; min-width: 0; }
  .s-name {
    font-size: 13px;
    font-weight: 400;
    color: var(--g7);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .s-summary {
    display: flex;
    flex-wrap: wrap;
    gap: 3px 10px;
    font-size: 11.5px;
    color: var(--g5);
  }
  .s-state {
    grid-column: 2;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    justify-self: center;
    font-size: 11px;
    line-height: 1.4;
    white-space: nowrap;
  }
  .s-state.run { color: var(--g7); }
  .s-state.done { color: var(--tint-green-fg); }
  .s-state.warn { color: var(--tint-orange-fg); }
  .s-state.err { color: var(--tint-red-fg); }
  .s-state.off { color: var(--g5); }
  .s-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
    animation: s-breathe 2.2s ease-in-out infinite;
  }
  @keyframes s-breathe {
    0%, 100% { opacity: 0.5; transform: scale(0.85); }
    50% { opacity: 1; transform: scale(1.15); }
  }
  .s-ctrl { grid-column: 3; display: flex; align-items: center; justify-self: end; gap: 4px; }
  .s-act {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--g5);
    cursor: pointer;
  }
  .s-act svg { width: 14px; height: 14px; }
  .s-act:hover { background: transparent; color: var(--g7); }
  .s-act.del { color: var(--tint-red-fg); }
  .s-act.del:hover { background: transparent; color: var(--tint-red-fg); }
  .s-caret {
    width: 13px;
    height: 13px;
    flex: none;
    color: var(--g5);
    cursor: pointer;
    transition: transform 0.12s;
  }
  .s-caret.open { transform: rotate(180deg); }
  .s-detail {
    margin-top: 10px;
    padding-top: 2px;
    border-top: 1px solid var(--settings-nav-line);
  }
  .s-kv {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 24px;
    padding: 7px 0;
  }
  .s-kv + .s-kv { border-top: 1px solid var(--settings-nav-line); }
  .s-k {
    flex: none;
    width: 72px;
    font-size: 13px;
    color: var(--g5);
  }
  .s-v {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    color: var(--g6);
    text-align: right;
    overflow-wrap: anywhere;
  }
</style>
