<script>
  import Select from '../Select.svelte';
  import { createEventDispatcher, onDestroy } from 'svelte';
  import { parseMcpImportJson } from './mcpImport.js';

  const dispatch = createEventDispatcher();
  export let tab = '';
  export let servers = [];
  // 壳里 target=_blank 会被 on_new_window 拒掉：OAuth 授权链接必须交给系统默认浏览器
  function openExternal(e, url) {
    if (window.agentWinApi && window.agentWinApi.openExternal) {
      e.preventDefault();
      window.agentWinApi.openExternal(url);
    }
  }
  // MCP 配置所在文件（settings.json 的 mcp_servers）
  export let settingsPath = '';
  // 保存（新增/更新）走 App 侧同一套请求并返回结果；其余动作继续 dispatch
  export let saveMcp = async () => ({ ok: false, error: '保存通道未接' });

  function mcpAction(action, name, server) { dispatch('action', { action, name, server }); }

  const EMPTY_FORM = () => ({
    name: '',
    transport: 'stdio',
    command: '',
    args: '',
    env: '',
    url: '',
    headers: '',
    oauth: 'none',
    oauth_client_id: '',
    oauth_client_secret: '',
    oauth_scope: '',
    enabled: true,
  });
  let mcpForm = EMPTY_FORM();
  // 新建/编辑共用：editingName 非空 = 编辑已有服务（记住原名称，改名前定位旧配置）
  let addOpen = false;
  let editingName = '';
  let saving = false;
  let mcpMsg = '';
  // JSON 一键导入态（与新建/编辑表单互斥）
  let importOpen = false;
  let importText = '';
  let importing = false;
  $: importPreview = parseMcpImportJson(importText, servers.map((s) => s.name));
  // 操作类提示只在本页停留期间有效，下次进入本页（切页签/重开设置）就清
  $: if (tab === 'mcp') mcpMsg = '';
  // 每个 server 的工具清单默认收起；单条工具描述也默认收起，点击再展开
  let toolsOpen = {};
  let toolDescOpen = {};
  // 授权中每 3 秒刷新一次状态
  let pollTimer = null;
  $: pendingAuth = servers.some((s) => s.oauth_status?.status === 'pending');
  $: if (pendingAuth && !pollTimer) {
    pollTimer = setInterval(() => dispatch('reload'), 3000);
  } else if (!pendingAuth && pollTimer) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
  });

  // 本地 = stdio；远端 = http / sse（以及其它非 stdio transport）
  $: mcpGroups = [
    { label: '本地 MCP', items: servers.filter((s) => (s.transport || 'stdio') === 'stdio') },
    { label: '远端 MCP', items: servers.filter((s) => (s.transport || 'stdio') !== 'stdio') },
  ].filter((g) => g.items.length);
  $: isHttp = mcpForm.transport === 'http' || mcpForm.transport === 'sse';
  $: canSave =
    !!mcpForm.name.trim() &&
    (isHttp ? !!mcpForm.url.trim() : !!mcpForm.command.trim());

  function resetMcpForm() {
    mcpForm = EMPTY_FORM();
  }
  function newMcp() {
    mcpMsg = '';
    importOpen = false;
    addOpen = true;
    editingName = '';
    resetMcpForm();
  }
  function openImportJson() {
    mcpMsg = '';
    addOpen = false;
    editingName = '';
    importOpen = true;
  }
  function cancelImportJson() {
    importOpen = false;
    importText = '';
    mcpMsg = '';
  }
  async function runImportJson() {
    if (importing || !importPreview.servers.length) return;
    importing = true;
    mcpMsg = '';
    let okCount = 0;
    const failed = [];
    try {
      for (const item of importPreview.servers) {
        try {
          const r = await saveMcp(item.server, item.exists ? item.server.name : '');
          if (r && !r.error) okCount++;
          else failed.push(`${item.server.name}: ${r?.error || '未知错误'}`);
        } catch (e) {
          failed.push(`${item.server.name}: ${e.message || e}`);
        }
      }
    } finally {
      importing = false;
    }
    if (!failed.length) {
      importOpen = false;
      importText = '';
      mcpMsg = `已导入 ${okCount} 个 MCP 服务`;
    } else if (okCount > 0) {
      mcpMsg = `已导入 ${okCount} 个，${failed.length} 个失败：${failed[0]}`;
    } else {
      mcpMsg = `导入失败: ${failed[0]}`;
    }
  }
  function editMcp(sv) {
    mcpMsg = '';
    importOpen = false;
    addOpen = true;
    editingName = sv.name;
    const env = (sv.env || []).map((e) => `${e.key}=${e.hint || ''}`).join('\n');
    const headers = (sv.headers || []).map((h) => `${h.key}: ${h.hint || ''}`).join('\n');
    mcpForm = {
      name: sv.name,
      transport: sv.transport || 'stdio',
      command: sv.command || '',
      args: (sv.args || []).join(' '),
      env,
      url: sv.url || '',
      headers,
      oauth: sv.oauth?.type || 'none',
      oauth_client_id: sv.oauth?.client_id || '',
      oauth_client_secret: sv.oauth?.has_client_secret ? '••••••••' : '',
      oauth_scope: sv.oauth?.scope || '',
      enabled: sv.enabled !== false,
    };
  }
  function cancelForm() {
    addOpen = false;
    editingName = '';
    resetMcpForm();
    mcpMsg = '';
  }
  // headers 写法：每行 `Key: Value`（值里可以有冒号，按第一个冒号切）
  function parseHeaders(text) {
    const out = {};
    for (const line of (text || '').split('\n')) {
      const t = line.trim();
      if (!t) continue;
      const i = t.indexOf(':');
      if (i > 0) out[t.slice(0, i).trim()] = t.slice(i + 1).trim();
    }
    return out;
  }
  // env 写法：每行 `KEY=VALUE`
  function parseEnv(text) {
    const out = {};
    for (const line of (text || '').split('\n')) {
      const t = line.trim();
      if (!t) continue;
      const i = t.indexOf('=');
      if (i > 0) out[t.slice(0, i).trim()] = t.slice(i + 1).trim();
    }
    return out;
  }
  function buildServer() {
    if (isHttp) {
      const oauth =
        mcpForm.oauth !== 'none'
          ? {
              type: mcpForm.oauth,
              client_id: mcpForm.oauth_client_id.trim(),
              client_secret: mcpForm.oauth_client_secret.trim(),
              scope: mcpForm.oauth_scope.trim(),
            }
          : null;
      return {
        name: mcpForm.name.trim(),
        transport: mcpForm.transport,
        url: mcpForm.url.trim(),
        headers: parseHeaders(mcpForm.headers),
        command: '',
        args: [],
        env: {},
        oauth,
        enabled: mcpForm.enabled !== false,
      };
    }
    return {
      name: mcpForm.name.trim(),
      transport: 'stdio',
      command: mcpForm.command.trim(),
      args: mcpForm.args.trim() ? mcpForm.args.trim().split(/\s+/) : [],
      env: parseEnv(mcpForm.env),
      url: '',
      headers: {},
      oauth: null,
      enabled: mcpForm.enabled !== false,
    };
  }
  async function saveForm() {
    if (saving || !canSave) return;
    const wasEdit = !!editingName;
    const srv = buildServer();
    saving = true;
    let r = { ok: false, error: '保存失败' };
    try {
      r = (await saveMcp(srv, wasEdit ? editingName : '')) || r;
    } catch (e) {
      r = { ok: false, error: e.message || String(e) };
    } finally {
      saving = false;
    }
    // save 成功时 /api/mcp 返回的是整份列表（没有 ok 字段）；只有 error 才是失败
    if (r && !r.error) {
      addOpen = false;
      editingName = '';
      resetMcpForm();
      mcpMsg = wasEdit ? '已保存' : '已添加';
    } else {
      mcpMsg = `保存失败: ${r?.error || '未知错误'}`;
    }
  }
</script>

      {#if tab === 'mcp'}
        <div class="sub-row">
          <button class="btn primary btn-plus" on:click={newMcp}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
            新建 MCP
          </button>
          <button class="btn btn-plus" on:click={openImportJson} title="粘贴 Claude Desktop / Cursor 通用 MCP JSON 一键导入">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12"/><path d="m7 10 5 5 5-5"/><path d="M5 20h14"/></svg>
            导入 JSON
          </button>
          <button class="icon-act" title="刷新" aria-label="刷新" on:click={() => dispatch('reload')}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>
          </button>
          <span class="mcp-msg">{mcpMsg}</span>
        </div>
        {#if addOpen || editingName}
          <div class="mcp-form">
            <div class="g-sec">
              <div class="g-sec-title">基本信息</div>
              <div class="g-box">
                <div class="f-row">
                  <span class="f-label">名称</span>
                  <div class="f-ctrl">
                    <input class="inp" bind:value={mcpForm.name} />
                  </div>
                </div>
                <div class="f-row">
                  <span class="f-label">传输方式</span>
                  <div class="f-ctrl">
                    <Select
                      value={mcpForm.transport}
                      title="transport"
                      options={[
                        { value: 'stdio', label: 'stdio（本地子进程）' },
                        { value: 'http', label: 'http（远端 MCP）' },
                        { value: 'sse', label: 'sse（远端 MCP·SSE 长连接）' },
                      ]}
                      on:change={(e) => (mcpForm.transport = e.detail)}
                    />
                  </div>
                </div>
              </div>
            </div>

            {#if isHttp}
              <div class="g-sec">
                <div class="g-sec-title">连接</div>
                <div class="g-box">
                  <div class="f-row">
                    <span class="f-label">地址</span>
                    <div class="f-ctrl wide"><input class="inp" bind:value={mcpForm.url} /></div>
                  </div>
                </div>
              </div>

              <div class="g-sec">
                <div class="g-sec-title">请求头</div>
                <div class="g-box">
                  <div class="g-editor">
                    <textarea class="ta" spellcheck="false" bind:value={mcpForm.headers}></textarea>
                  </div>
                </div>
              </div>

              <div class="g-sec">
                <div class="g-sec-title">认证</div>
                <div class="g-box">
                  <div class="f-row">
                    <span class="f-label">认证方式</span>
                    <div class="f-ctrl">
                      <Select
                        value={mcpForm.oauth}
                        title="认证方式"
                        options={[
                          { value: 'none', label: '无 / 自定义请求头' },
                          { value: 'authorization_code', label: 'OAuth 授权码（浏览器登录）' },
                          { value: 'client_credentials', label: 'OAuth 客户端凭据' },
                        ]}
                        on:change={(e) => (mcpForm.oauth = e.detail)}
                      />
                    </div>
                  </div>
                  {#if mcpForm.oauth !== 'none'}
                    <div class="f-row">
                      <span class="f-label">客户端 ID</span>
                      <div class="f-ctrl"><input class="inp" bind:value={mcpForm.oauth_client_id} /></div>
                    </div>
                    {#if mcpForm.oauth === 'client_credentials'}
                      <div class="f-row">
                        <span class="f-label">客户端密钥</span>
                        <div class="f-ctrl"><input class="inp" type="password" bind:value={mcpForm.oauth_client_secret} /></div>
                      </div>
                    {/if}
                    <div class="f-row">
                      <span class="f-label">授权范围</span>
                      <div class="f-ctrl"><input class="inp" bind:value={mcpForm.oauth_scope} /></div>
                    </div>
                  {/if}
                </div>
              </div>
            {:else}
              <div class="g-sec">
                <div class="g-sec-title">启动</div>
                <div class="g-box">
                  <div class="f-row">
                    <span class="f-label">命令</span>
                    <div class="f-ctrl"><input class="inp" bind:value={mcpForm.command} /></div>
                  </div>
                  <div class="f-row">
                    <span class="f-label">参数</span>
                    <div class="f-ctrl"><input class="inp" bind:value={mcpForm.args} /></div>
                  </div>
                </div>
              </div>

              <div class="g-sec">
                <div class="g-sec-title">环境变量</div>
                <div class="g-box">
                  <div class="g-editor">
                    <textarea class="ta" spellcheck="false" bind:value={mcpForm.env}></textarea>
                  </div>
                </div>
              </div>
            {/if}

            <div class="form-actions">
              <button class="btn" on:click={cancelForm}>取消</button>
              <button class="btn primary" on:click={saveForm} disabled={saving || !canSave}>{saving ? '保存中…' : '保存'}</button>
            </div>
          </div>
        {:else if importOpen}
          <div class="mcp-form">
            <div class="g-sec">
              <div class="g-sec-title">
                <span>粘贴 MCP JSON</span>
                <span class="imp-hint">兼容 mcpServers / servers / 单条对象</span>
              </div>
              <div class="g-box">
                <div class="g-editor">
                  <textarea
                    class="ta ta-import"
                    spellcheck="false"
                    placeholder={'{\n  "mcpServers": {\n    "memory": {\n      "command": "npx",\n      "args": ["-y", "@modelcontextprotocol/server-memory"]\n    }\n  }\n}'}
                    bind:value={importText}
                  ></textarea>
                </div>
              </div>
            </div>

            {#if importPreview.errors.length}
              <div class="imp-errs">
                {#each importPreview.errors as err}
                  <div class="imp-err">{err}</div>
                {/each}
              </div>
            {/if}

            {#if importPreview.servers.length}
              <div class="g-sec">
                <div class="g-sec-title">解析预览（{importPreview.servers.length} 个）</div>
                <div class="g-box imp-preview">
                  {#each importPreview.servers as item (item.server.name)}
                    <div class="imp-row">
                      <div class="imp-meta">
                        <div class="imp-head">
                          <span class="imp-name">{item.server.name}</span>
                          <span class="imp-tag">{item.server.transport}</span>
                          {#if item.exists}
                            <span class="imp-tag warn">覆盖已有</span>
                          {:else}
                            <span class="imp-tag add">新增</span>
                          {/if}
                        </div>
                        <div class="imp-desc">
                          {item.server.transport === 'stdio'
                            ? `${item.server.command} ${(item.server.args || []).join(' ')}`
                            : item.server.url}
                        </div>
                      </div>
                    </div>
                  {/each}
                </div>
              </div>
            {/if}

            <div class="form-actions">
              <button class="btn" on:click={cancelImportJson} disabled={importing}>取消</button>
              <button
                class="btn primary"
                on:click={runImportJson}
                disabled={importing || !importPreview.servers.length}
              >
                {importing ? '导入中…' : importPreview.servers.length ? `导入 ${importPreview.servers.length} 个` : '导入'}
              </button>
            </div>
          </div>
        {:else if servers.length}
          {#each mcpGroups as g (g.label)}
            <div class="group-label">{g.label}</div>
            <div class="list-box">
              {#each g.items as sv (sv.name)}
                <div class="list-item">
                  <div class="plug-row">
                    <div class="plug-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 21.5v-4.5"/><path d="M9 8V3M15 8V3"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/></svg></div>
                    <div class="plug-meta">
                      <div class="plug-title">{sv.name}</div>
                      <div class="plug-desc">
                        {sv.transport === 'stdio' ? `${sv.command} ${(sv.args || []).join(' ')}` : `${(sv.transport || '').toUpperCase()} · ${sv.url}`}
                      </div>
                    </div>
                    <span class="flex-sp"></span>
                    <span
                      class="status-dot"
                      class:online={sv.online}
                      class:offline={!sv.online}
                      title={sv.online ? '在线' : '离线'}
                      aria-label={sv.online ? '在线' : '离线'}
                    ></span>
                    <button class="icon-act" title="重连" aria-label="重连" on:click={() => mcpAction('refresh', sv.name)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><g transform="rotate(45 12 12)"><path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/></g></svg>
                    </button>
                    <button class="icon-act" title="编辑" aria-label="编辑" on:click={() => editMcp(sv)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/></svg>
                    </button>
                    <button class="icon-act danger" title="删除" aria-label="删除" on:click={() => mcpAction('remove', sv.name)}>
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>
                    </button>
                    <button class="switch" class:on={sv.enabled} role="switch" aria-checked={sv.enabled} aria-label="{sv.name} 启用/停用" on:click={() => mcpAction('toggle', sv.name)}><span class="knob"></span></button>
                    {#if sv.tools?.length}
                      <svg
                        class="mcp-caret"
                        class:open={!!toolsOpen[sv.name]}
                        viewBox="0 0 24 24"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="2"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        role="button"
                        tabindex="0"
                        aria-label={toolsOpen[sv.name] ? '收起可用工具' : '展开可用工具'}
                        title={`可用工具 ${sv.tools.length} 个`}
                        on:click={() => (toolsOpen = { ...toolsOpen, [sv.name]: !toolsOpen[sv.name] })}
                        on:keydown={(e) => (e.key === 'Enter' || e.key === ' ') && (toolsOpen = { ...toolsOpen, [sv.name]: !toolsOpen[sv.name] })}
                      ><path d="m6 9 6 6 6-6"/></svg>
                    {/if}
                  </div>
                  {#if sv.tools?.length && toolsOpen[sv.name]}
                    <div class="mcp-detail">
                      {#each sv.tools as t}
                        {@const tk = `${sv.name}::${t.name}`}
                        <div class="mcp-kv">
                          {#if t.desc}
                            <button
                              type="button"
                              class="mcp-k-btn"
                              aria-expanded={!!toolDescOpen[tk]}
                              on:click={() => (toolDescOpen = { ...toolDescOpen, [tk]: !toolDescOpen[tk] })}
                            >
                              <span class="mcp-k">{t.name}</span>
                              <svg
                                class="mcp-sub-caret"
                                class:open={!!toolDescOpen[tk]}
                                viewBox="0 0 24 24"
                                fill="none"
                                stroke="currentColor"
                                stroke-width="2"
                                stroke-linecap="round"
                                stroke-linejoin="round"
                              ><path d="m6 9 6 6 6-6"/></svg>
                            </button>
                            {#if toolDescOpen[tk]}
                              <div class="mcp-v-wrap">{t.desc}</div>
                            {/if}
                          {:else}
                            <span class="mcp-k">{t.name}</span>
                          {/if}
                        </div>
                      {/each}
                    </div>
                  {/if}
                  {#if sv.oauth}
                    <div class="sub-row mcp-oauth">
                      <span class="mcp-status">
                        {#if sv.oauth_status?.status === 'pending'}授权中…
                        {:else if sv.oauth_status?.status === 'error'}授权失败
                        {:else if sv.oauth_status?.oauth?.state === 'authorized'}已授权
                        {:else if sv.oauth_status?.oauth?.state === 'expiring'}即将过期（自动续）
                        {:else}未授权{/if}
                      </span>
                      <button class="btn ghost" on:click={() => mcpAction('oauth_authorize', sv.name)}>
                        {sv.oauth_status?.oauth?.state === 'none' || !sv.oauth_status?.oauth ? '授权' : '重新授权'}
                      </button>
                      {#if sv.oauth_status?.oauth && sv.oauth_status.oauth.state !== 'none'}
                        <button class="btn ghost danger" on:click={() => mcpAction('oauth_revoke', sv.name)}>撤销</button>
                      {/if}
                      {#if sv.oauth_status?.status === 'pending' && sv.oauth_status?.authorization_url}
                        <a href={sv.oauth_status.authorization_url} target="_blank" rel="noreferrer" on:click={(e) => openExternal(e, sv.oauth_status.authorization_url)}>点这里完成授权</a>
                      {/if}
                      {#if sv.oauth_status?.status === 'error'}
                        <span class="mcp-status" style="color: var(--tint-red-fg, #e5484d)">{sv.oauth_status.message}</span>
                      {/if}
                    </div>
                  {/if}
                </div>
              {/each}
            </div>
          {/each}
        {/if}
        {#if settingsPath}
          <div class="param-hint">配置：<code>{settingsPath}</code>（mcp_servers）</div>
        {/if}
      {/if}

<style>
  .mcp-msg {
    font-size: 12px;
    color: var(--g5);
  }
  /* 首个分组贴近「新建 MCP」，和插件/定时首块对齐（父级 settings-content 有 20px flex gap） */
  .sub-row + .group-label {
    margin-top: -10px;
  }
  .mcp-oauth {
    margin: -2px 4px 8px 46px;
  }
  .mcp-status {
    font-size: 11px;
    color: var(--g5);
  }
  /* 只用呼吸灯表示状态：在线绿、离线红，不再显示文字 */
  .status-dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }
  .status-dot.online {
    background: var(--tint-green-fg);
    animation: mcp-breath-green 1.8s ease-in-out infinite;
  }
  .status-dot.offline {
    background: var(--tint-red-fg);
    animation: mcp-breath-red 1.8s ease-in-out infinite;
  }
  @keyframes mcp-breath-green {
    0%,
    100% {
      opacity: 0.55;
      box-shadow: 0 0 0 0 color-mix(in srgb, var(--tint-green-fg) 45%, transparent);
    }
    50% {
      opacity: 1;
      box-shadow: 0 0 0 4px transparent;
    }
  }
  @keyframes mcp-breath-red {
    0%,
    100% {
      opacity: 0.55;
      box-shadow: 0 0 0 0 color-mix(in srgb, var(--tint-red-fg) 45%, transparent);
    }
    50% {
      opacity: 1;
      box-shadow: 0 0 0 4px transparent;
    }
  }
  /* 与定时任务卡片同款的展开箭头与详情键值行 */
  .mcp-caret {
    width: 13px;
    height: 13px;
    flex: none;
    color: var(--g5);
    cursor: pointer;
    outline: none;
    transition: transform 0.12s;
  }
  .mcp-caret:focus {
    outline: none;
  }
  .mcp-caret:focus-visible {
    outline: 1px solid var(--ref-fg);
    border-radius: 3px;
  }
  .mcp-caret.open {
    transform: rotate(180deg);
  }
  .mcp-detail {
    position: relative;
    margin-top: 2px;
    padding: 2px 0 4px;
  }
  .mcp-detail::before,
  .mcp-kv + .mcp-kv::before {
    content: '';
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .mcp-kv {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px 12px;
  }
  .mcp-k-btn {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .mcp-sub-caret {
    width: 12px;
    height: 12px;
    flex: none;
    color: var(--g5);
    transition: transform 0.12s;
  }
  .mcp-sub-caret.open {
    transform: rotate(180deg);
  }
  .mcp-v-wrap {
    font-size: 12px;
    line-height: 1.55;
    color: var(--g6);
    white-space: pre-wrap;
    word-break: break-word;
    padding: 2px 0 2px;
  }
  .mcp-k {
    flex: none;
    font-size: 13px;
    color: var(--g5);
  }
  .mcp-v {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    color: var(--g6);
    text-align: right;
  }

  /* —— 新建 / 编辑表单：与定时任务表单同一套口径 —— */
  .mcp-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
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
  /* 地址通常很长，这一行单独放宽；其余控件仍 200 */
  .f-ctrl.wide { width: 420px; }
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
  .inp:focus { border-color: var(--g5); }
  .inp:read-only { color: var(--g6); }
  .g-editor { padding: 10px 0 12px; }
  .ta {
    display: block;
    width: 100%;
    height: 72px;
    resize: vertical;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--g6);
    font: 12.5px/1.7 Consolas, "Courier New", monospace;
    outline: none;
  }
  .ta-import {
    height: 168px;
    color: var(--g7);
  }
  .ta-import::placeholder {
    color: var(--g5);
  }
  .imp-hint {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
  }
  .imp-errs {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 0 2px;
  }
  .imp-err {
    font-size: 12px;
    color: var(--tint-red-fg);
  }
  .imp-preview {
    padding: 0;
  }
  .imp-row {
    position: relative;
    padding: 10px 12px;
  }
  .imp-row + .imp-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 10px;
    right: 10px;
    height: 1px;
    background: var(--divider-fade);
  }
  .imp-meta {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .imp-head {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .imp-name {
    font-size: 13px;
    font-weight: 550;
    color: var(--g7);
  }
  .imp-tag {
    font-size: 11px;
    line-height: 1.4;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--g3);
    background-color: transparent;
    color: var(--g6);
  }
  .imp-tag.add {
    border-color: color-mix(in srgb, var(--tint-blue-fg) 42%, transparent) !important;
    color: var(--tint-blue-fg);
  }
  .imp-tag.warn {
    border-color: color-mix(in srgb, var(--tint-yellow-fg) 45%, transparent) !important;
    color: var(--tint-yellow-fg);
  }
  .imp-desc {
    font-size: 12px;
    color: var(--g5);
    font-family: Consolas, "Courier New", monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
    padding-top: 4px;
  }
  /* MCP 外层卡片（.list-box）保持全局液态玻璃质感；内层行与展开详情透明，避免叠第二层玻璃 */
  :global(#app) .list-box .list-item .plug-row,
  :global(#app) .list-box .mcp-detail {
    background-image: none !important;
    background-color: transparent !important;
    box-shadow: none !important;
    backdrop-filter: none !important;
    -webkit-backdrop-filter: none !important;
    border-color: transparent !important;
  }
</style>
