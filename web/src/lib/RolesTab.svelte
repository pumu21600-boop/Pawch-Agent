<script>
  import Select from '../Select.svelte';

  export let tab = '';
  // 功能桥接（角色路由）：features.roles 关掉时整个分区收起（App 侧也会把页签切走）
  export let rolesShown = true;
  export let configs = [];
  export let configLabel = () => '';
  // roles 本体在 App 侧（applyState 灌、后端 settings.roles），这里改完整体回传
  export let roles = {};
  export let autoSave = () => {};

  // 功能桥接每行左侧的小图标（24 画布 stroke 路径）
  const ROLE_ICONS = {
    summary: '<path d="M5 6h14M5 12h9M5 18h12"/>',
    embedding: '<circle cx="6" cy="12" r="2"/><circle cx="18" cy="6" r="2"/><circle cx="18" cy="18" r="2"/><path d="M8 11l8-4M8 13l8 4"/>',
    vision: '<rect x="3.5" y="5" width="17" height="14" rx="2"/><circle cx="9" cy="10" r="1.5"/><path d="m5 17 5-5 3 3 2-2 4 4"/>',
    video: '<rect x="3.5" y="6" width="12" height="12" rx="2"/><path d="m15.5 10 5-3v10l-5-3z"/>',
    audio: '<path d="M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4"/>',
    subagent: '<circle cx="9" cy="8" r="3"/><path d="M4 19c.6-3.4 2.8-5 5-5s4.4 1.6 5 5"/><circle cx="17" cy="9" r="2.4"/><path d="M16 15c2.4.2 3.9 1.6 4.4 4"/>',
  };

  // 功能桥接按「渠道」分组，点渠道才展开它名下的模型；
  // 每个渠道的可选模型 = 设置-模型配置里那串逗号清单（models）。值编码成
  // "配置id::模型"，后端 find_channel 认这个后缀（老值纯配置 id 仍然能跑）。
  function modelsOf(c) {
    return (c.models && c.models.length ? c.models : [c.model]).filter(Boolean);
  }
  /// 某模型的实际能力：模型级覆盖 > 配置级（与后端 caps_for 同口径）。
  /// 功能桥接必须按模型过滤——配置级 video=false 不代表里面的 qwen3-vl-plus 不支持视频。
  function capsOf(c, m) {
    return c.model_params?.[m]?.capabilities || c.capabilities || {};
  }
  /// 按能力过滤后的分组：只把真正支持该能力的模型放进二级菜单。
  /// 整组没有可用模型就不显示这一组；菜单仍是「渠道分组 → 模型」两级结构。
  function groups(list, cap) {
    return list
      .map((c) => {
        const models = modelsOf(c).filter((m) => !cap || capsOf(c, m)[cap]);
        if (!models.length) return null;
        return {
          group: configLabel(c),
          items: models.map((m) => ({ value: `${c.id}::${m}`, label: m })),
        };
      })
      .filter(Boolean);
  }
  function cfgIdOf(v) {
    return String(v || '').split('::')[0];
  }
  // 老值兼容：纯配置 id/名字 → 规范成 "id::当前模型"。不规范化的话它会和分组里
  // 同一条模型各显示一遍（真机实测「为啥有两个 agnes-3.0-flash」）。
  function normValue(v) {
    if (!v) return null;
    const cid = cfgIdOf(v);
    const c = configs.find((x) => x.id === cid || x.name === cid);
    if (!c || String(v).includes('::')) return v;
    const m = (c.model || modelsOf(c)[0] || '').trim();
    return m ? `${c.id}::${m}` : v;
  }
  // 当前值不在任何分组里（配置被删/模型被删）时补一条回显项，别让下拉空着
  function withCurrent(value, opts) {
    if (!value) return opts;
    const hit = opts.some((o) => o.group && o.items.some((it) => it.value === value));
    if (hit) return opts;
    const cid = cfgIdOf(value);
    const c = configs.find((x) => x.id === cid || x.name === cid);
    const model = String(value).includes('::') ? String(value).split('::')[1] : c?.model || '未选模型';
    return [{ value, label: c ? `${configLabel(c)} · ${model}` : String(value) }, ...opts];
  }
  const roleValue = (k) => normValue(roles[k]);

  // 子代理二选一：跟随主渠道 / 指定模型（按渠道分组，和其他功能桥接同一个二级菜单）。
  // 指定模型 = 旧的 subagent_mode=custom + roles.subagent；不再单独占一行。
  // 旧设置里残留的 subagent_mode=ask 按「跟随主渠道」显示（该档已下线）。
  function subagentValue(r) {
    if (r?.subagent_mode === 'custom' && r?.subagent) return normValue(r.subagent);
    return 'parent';
  }
  // 当前选中的是不是「指定模型」值（parent 是模式项，不该拿去分组里找）
  const subagentModel = (r) => {
    const v = subagentValue(r);
    return v === 'parent' ? null : v;
  };
</script>

{#if tab === 'roles' && rolesShown}
  <!-- 按用途分组：小标题 + 一个内容框，行间分隔线（2026-12-06 用户确认） -->
  <div class="roles-groups">
    <section class="roles-sec">
      <div class="roles-title">文本</div>
      <div class="roles-box list-box">
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.summary}</svg></span>
      <span class="role-name">会话摘要</span>
      <div class="role-ctl">
        <Select
          value={roleValue('summary')}
          accentSelected
          title="会话摘要角色"
          options={[
            { value: null, label: '未配置：由主力渠道代跑摘要' },
            ...withCurrent(roleValue('summary'), groups(configs)),
          ]}
          on:change={(e) => {
            roles = { ...roles, summary: e.detail };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.embedding}</svg></span>
      <span class="role-name">向量嵌入</span>
      <div class="role-ctl">
        <Select
          value={roleValue('embedding')}
          accentSelected
          title="向量嵌入角色（记忆库语义检索用）"
          options={[
            { value: null, label: '未配置：记忆库用本地哈希向量（离线可用）' },
            ...withCurrent(roleValue('embedding'), groups(configs)),
          ]}
          on:change={(e) => {
            roles = { ...roles, embedding: e.detail };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
      </div>
    </section>
    <section class="roles-sec">
      <div class="roles-title">多模态</div>
      <div class="roles-box list-box">
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.vision}</svg></span>
      <span class="role-name">图片理解</span>
      <div class="role-ctl">
        <Select
          value={roleValue('vision')}
          accentSelected
          title="图片理解专家"
          options={[
            { value: null, label: '未配置' },
            ...withCurrent(
              roleValue('vision'),
              groups(configs, 'vision'),
            ),
          ]}
          on:change={(e) => {
            roles = { ...roles, vision: e.detail };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.video}</svg></span>
      <span class="role-name">视频理解</span>
      <div class="role-ctl">
        <Select
          value={roleValue('video')}
          accentSelected
          title="视频理解专家"
          options={[
            { value: null, label: '未配置' },
            ...withCurrent(
              roleValue('video'),
              groups(configs, 'video'),
            ),
          ]}
          on:change={(e) => {
            roles = { ...roles, video: e.detail };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.audio}</svg></span>
      <span class="role-name">音频理解</span>
      <div class="role-ctl">
        <Select
          value={roleValue('audio')}
          accentSelected
          title="音频理解专家"
          options={[
            { value: null, label: '未配置' },
            ...withCurrent(
              roleValue('audio'),
              groups(configs, 'audio'),
            ),
          ]}
          on:change={(e) => {
            roles = { ...roles, audio: e.detail };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
      </div>
    </section>
    <section class="roles-sec">
      <div class="roles-title">子代理</div>
      <div class="roles-box list-box">
    <div class="role-row">
      <span class="role-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{@html ROLE_ICONS.subagent}</svg></span>
      <span class="role-name">子代理</span>
      <div class="role-ctl">
        <Select
          value={subagentValue(roles)}
          accentSelected
          title="子代理派发模型：跟随主渠道 / 指定模型"
          options={[
            { value: 'parent', label: '跟随主渠道' },
            // 指定模型：和其他功能桥接一样按渠道分组（点渠道展开模型），不再挤在一个平铺组里
            ...withCurrent(subagentModel(roles), groups(configs)),
          ]}
          on:change={(e) => {
            const v = e.detail;
            if (v === 'parent') roles = { ...roles, subagent_mode: null };
            else roles = { ...roles, subagent_mode: 'custom', subagent: v };
            autoSave({ roles }, 0);
          }}
        />
      </div>
    </div>
      </div>
    </section>
  </div>
{/if}

<style>
  .roles-groups {
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .roles-sec {
    display: flex;
    flex-direction: column;
    gap: 9px;
  }
  .roles-title {
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .roles-box {
    margin-top: 0;
  }
  .role-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    padding: 10px 12px;
  }
  .role-ico {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    color: var(--g5);
  }
  .role-ico svg {
    width: 18px;
    height: 18px;
  }
  .role-name {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    color: var(--g7);
  }
  .role-ctl {
    flex: none;
    width: 300px;
    max-width: 55%;
    min-width: 0;
  }
  /* 自绘下拉（Select 组件）在各容器里的尺寸：组件内部样式管外观，这里只调整体布局 */
  .role-ctl :global(.csel) {
    font-size: 12px;
    padding: 6px 8px;
  }
</style>
