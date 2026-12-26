<script>
  // 右侧面板「git」标签（2026-11-15 阶段 A-3，自 App.svelte 逐字平移）。
  // 审查清单/提交盒/就地 diff；数据（rv* 簇、gitInfo、dockCp）与动作（loadReview/doCommit 在
  // gitReviewController.ts，undoCheckpoint 在 messageActionsController.ts）——这里只渲染 + 上行。
  // 2026-11-23 内容改版：摘要/状态计数/两张汇总卡/逐行归属标签/时间线。
  import { createEventDispatcher, tick } from 'svelte';
  import { gitStatusLabel, ownBadge } from '../format.js';
  import { glideIndicator } from '../glide.js';
  import { extractToolAnchorLines } from './preview.js';
  import { fileTypeIconSvg } from '../fileIcons.js';
  import { scrollFade } from '../scrollFade.js';
  const dispatch = createEventDispatcher();

  export let focusPath = '';
  export let focusSeq = 0;
  export let focusTool = null;

  export let source = 'work'; // 'work' 未提交改动 | 'cum' 累计改动（bind 双向到根）
  export let files = []; // [{ path, status, adds, dels }]
  export let open = {}; // path → 是否展开 diff
  export let diff = {}; // path → { loading, text, error }
  export let baseline = ''; // source='task' 的检查点基线
  export let overview = null; // /api/git/overview：摘要/状态/两张卡/归属集合/时间线
  export let cumBase = ''; // 累计卡基线（展示用；后端算好的分叉点/HEAD）
  export let loading = false;
  export let error = '';
  export let dockCp = null; // { id, ... } 本任务起点检查点
  export let gitInfo = null; // { is_repo, git_missing, branch, head, upstream, ahead, behind }
  export let gitMissing = false;
  export let commitMsg = ''; // bind 双向到根
  export let commitBusy = false;
  export let commitSel = {}; // path → 是否勾选（暂存）
  export let commitSelN = 0;
  export let commitErr = '';
  export let warn = ''; // 后端带回来的人话提醒（无上游退化对比/陈旧子树），有清单时以细行显示

  const GIT_INSTALL_HINT = '装一个 Git for Windows（https://git-scm.com/downloads）后重启本软件即可恢复';
  // 二进制/文档类没有文本 diff，提示要说明白（文档现在会出现在清单里）
  const BINARY_EXT = new Set([
    'pdf', 'docx', 'xlsx', 'pptx',
    'png', 'jpg', 'jpeg', 'gif', 'webp', 'ico', 'svg',
    'zip', 'gz', '7z', 'tar', 'tgz',
    'exe', 'dll', 'so', 'dylib', 'class', 'pyc',
    'mp4', 'mov', 'webm', 'wav', 'mp3',
  ]);
  function isBinaryPath(p) {
    const name = String(p || '').split('/').pop().split('.').pop().toLowerCase();
    return BINARY_EXT.has(name);
  }

  // 大目录折叠（2026-11-21）：一次安装（Android SDK/JDK…）会在工作区留下上万未跟踪
  // 文件，逐条铺出来源码根本找不到。超过阈值的「全是未跟踪文件」的顶层目录默认折成
  // 一行带计数，点开才逐条列；展开后也只渲染前 400 条，避免一次插几万个 DOM。
  const GROUP_MIN = 200;
  const GROUP_RENDER_MAX = 400;
  let expandedGroups = {};
  function rowKey(r) {
    return r.kind === 'file' ? 'f:' + r.f.path : r.kind + ':' + r.top;
  }
  $: groupInfo = (() => {
    const byTop = new Map();
    for (const f of files) {
      const i = f.path.indexOf('/');
      if (i <= 0) continue;
      const top = f.path.slice(0, i);
      const arr = byTop.get(top);
      if (arr) arr.push(f);
      else byTop.set(top, [f]);
    }
    const collapsed = new Set();
    for (const [top, arr] of byTop) {
      if (arr.length >= GROUP_MIN && arr.every((f) => f.status === '?')) collapsed.add(top);
    }
    return { byTop, collapsed };
  })();
  $: rows = (() => {
    const out = [];
    const seen = new Set();
    const shown = new Map();
    for (const f of files) {
      const i = f.path.indexOf('/');
      const top = i > 0 ? f.path.slice(0, i) : '';
      if (!top || !groupInfo.collapsed.has(top)) {
        out.push({ kind: 'file', f });
        continue;
      }
      if (!seen.has(top)) {
        seen.add(top);
        out.push({ kind: 'group', top, count: groupInfo.byTop.get(top).length, expanded: !!expandedGroups[top] });
      }
      if (!expandedGroups[top]) continue;
      const n = shown.get(top) || 0;
      if (n < GROUP_RENDER_MAX) {
        out.push({ kind: 'file', f });
        shown.set(top, n + 1);
      } else if (n === GROUP_RENDER_MAX) {
        out.push({ kind: 'more', top, count: groupInfo.byTop.get(top).length - GROUP_RENDER_MAX });
        shown.set(top, n + 1);
      }
    }
    return out;
  })();

  // 归属标签的路径集合与逐行判定（未提交 > stash > 回滚 > 已提交）。
  // 在 $: 里直接引用集合，overview 更新后行才会重算——把集合藏进函数体不行
  // （Svelte 5 legacy 的依赖分析看不到函数内部）。
  $: ownSets = {
    dirty: new Set((overview && overview.dirty) || []),
    untracked: new Set((overview && overview.untracked_paths) || []),
    stash: new Set((overview && overview.stash_paths) || []),
    rollback: new Set((overview && overview.rollback_paths) || []),
  };
  $: badgedRows = rows.map((r) => {
    if (r.kind !== 'file') return r;
    const badge = overview
      ? ownBadge(!!r.f.tracked, r.f.path, ownSets.dirty, ownSets.stash, ownSets.rollback)
      : '';
    const isUntracked = r.f.status === '?' || ownSets.untracked.has(r.f.path);
    const pillBadge = isUntracked ? '未跟踪' : badge;
    return { ...r, badge, pillBadge, isUntracked };
  });
  $: ownCounts = (() => {
    const c = { committed: 0, uncommitted: 0, stash: 0, rollback: 0, untracked: 0 };
    for (const r of badgedRows) {
      if (r.kind !== 'file') continue;
      if (r.isUntracked) c.untracked += 1;
      if (r.badge === '已提交') c.committed += 1;
      else if (r.badge === '未提交') c.uncommitted += 1;
      else if (r.badge === 'stash') c.stash += 1;
      else if (r.badge === '回滚') c.rollback += 1;
    }
    return c;
  })();
  $: uncommittedN =
    ((overview && overview.staged) || 0) +
    ((overview && overview.unstaged) || 0) +
    ((overview && overview.untracked) || 0);
  // 提交盒只在**当前清单里**有未提交文件时铺：任务档现在也列已提交文件，不能因为
  // 别处还有未提交就显示「提交 0 个文件」（提交动作只提交当前清单里勾中的文件）。
  $: canCommit = overview ? files.some((f) => ownSets.dirty.has(f.path)) : files.length > 0;
  function pickSource(v) {
    if (v === source) return;
    source = v;
    dispatch('rangechanged', v); // 带上目标档：根上不必等 bind 回写再取
  }

  // diff 文本 → 带行号的着色行（纯展示逻辑，随面板走；自 App.svelte 逐字平移）
  function rvParse(text) {
    const out = [];
    let oldNo = 0;
    let newNo = 0;
    for (const ln of String(text || '').split('\n')) {
      if (/^(diff --git|index |old mode|new mode|similarity index|dissimilarity index|rename from|rename to|copy from|copy to|deleted file|new file|--- |\+\+\+ )/.test(ln)) {
        out.push({ t: 'meta', s: ln });
        continue;
      }
      const m = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(ln);
      if (m) {
        oldNo = Number(m[1]);
        newNo = Number(m[3]);
        out.push({ t: 'hunk', s: ln });
        continue;
      }
      if (ln.startsWith('\\')) {
        out.push({ t: 'meta', s: ln });
      } else if (ln.startsWith('+')) {
        out.push({ t: 'add', o: '', n: newNo, s: ln.slice(1) });
        newNo += 1;
      } else if (ln.startsWith('-')) {
        out.push({ t: 'del', o: oldNo, n: '', s: ln.slice(1) });
        oldNo += 1;
      } else {
        out.push({ t: 'ctx', o: oldNo, n: newNo, s: ln.startsWith(' ') ? ln.slice(1) : ln });
        oldNo += 1;
        newNo += 1;
      }
    }
    return out;
  }

  let handledRowSeq = 0;
  let handledDiffSeq = 0;
  function findToolDiffLine(row, tool) {
    if (!row || !tool) return null;
    const { addLines, delLines } = extractToolAnchorLines(tool);
    if (addLines.length) {
      const adds = [...row.querySelectorAll('.rv-dl-add .rv-dtx')];
      for (const needle of addLines) {
        const hit = adds.find((el) => (el.textContent || '').trim() === needle)
          || adds.find((el) => (el.textContent || '').includes(needle));
        if (hit) return hit.closest('.rv-dl');
      }
    }
    if (delLines.length) {
      const dels = [...row.querySelectorAll('.rv-dl-del .rv-dtx')];
      for (const needle of delLines) {
        const hit = dels.find((el) => (el.textContent || '').trim() === needle)
          || dels.find((el) => (el.textContent || '').includes(needle));
        if (hit) return hit.closest('.rv-dl');
      }
    }
    return null;
  }
  async function scrollToFocused(targetPath, seq, tool, diffEntry) {
    if (!seq || !targetPath || !files.some((f) => f.path === targetPath)) return;
    const top = String(targetPath).split('/')[0];
    if (top && !expandedGroups[top]) {
      expandedGroups = { ...expandedGroups, [top]: true };
    }
    await tick();
    const row = [...document.querySelectorAll('.rv-row')].find((el) => el.dataset.path === targetPath);
    if (!row) return;
    // 1) diff 文本已就绪且带了具体工具参数：精准定位到该次工具对应的改动行
    if (diffEntry && diffEntry.text && !diffEntry.loading) {
      if (handledDiffSeq === seq) return;
      handledDiffSeq = seq;
      handledRowSeq = seq;
      const lineEl = findToolDiffLine(row, tool);
      if (lineEl) {
        lineEl.scrollIntoView({ block: 'center', behavior: 'smooth' });
        return;
      }
      row.scrollIntoView({ block: 'start', behavior: 'smooth' });
      return;
    }
    // 2) diff 还在加载中：先把文件行滚进视野，等 diffText 回来再精确定位具体 hunk
    if (handledRowSeq !== seq) {
      handledRowSeq = seq;
      row.scrollIntoView({ block: 'start', behavior: 'smooth' });
    }
  }
  $: if (focusSeq && focusPath && files.length) {
    scrollToFocused(focusPath, focusSeq, focusTool, diff[focusPath]);
  }
</script>

<div class="git-pane" class:norepo={gitInfo && !gitInfo.is_repo}>
  {#if gitMissing}
    <!-- 缺 git 明说：撤销/检查点/改动/提交/审查 diff 都用不了 -->
    <div class="git-missing-note">没检测到 git：撤销、检查点、改动清单、提交、审查 diff 都用不了。{GIT_INSTALL_HINT}。</div>
  {:else if gitInfo && !gitInfo.is_repo}
    <!-- 只说事实：居中一行，不铺提示条、不画分隔线（2026-12-09 用户） -->
    <div class="trace-empty">工作区不在 git 仓库中</div>
  {:else if gitInfo && gitInfo.is_repo}
    <div class="git-status">
      <span class="git-ref" title={gitInfo.upstream ? `上游：${gitInfo.upstream}` : '未设置上游分支'}>
        <svg class="git-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.5" cy="6" r="2.5"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="17.5" cy="12" r="2.5"/><path d="M6.5 8.5v7M9 6h3.5a3 3 0 0 1 3 3v1"/></svg>
        <b>{gitInfo.branch}</b>{#if gitInfo.head}<span class="git-head">@{gitInfo.head}</span>{/if}
      </span>
      {#if gitInfo.ahead || gitInfo.behind}
        <span class="git-ab" title="相对上游的领先/落后提交数">{#if gitInfo.ahead}↑{gitInfo.ahead}{/if}{#if gitInfo.behind}↓{gitInfo.behind}{/if}</span>
      {/if}
      <span class="flex-sp"></span>
      {#if dockCp}
        <button class="rv-btn rv-undo" title="把本任务的全部文件改动回滚到任务起点（之后新建的已跟踪文件会被删除；shell 副作用不可回滚）" on:click={() => dispatch('undo')}>回滚到起点</button>
      {/if}
    </div>
    <!-- 概览：元信息双列 + 三态指标格 + 归属与特殊统计底栏 -->
    <div class="git-sec">
      <div class="git-sec-title">概览</div>
      <div class="git-box git-ov">
        <div class="git-meta-grid">
          <div class="git-meta-cell">
            <span class="git-meta-k">任务</span>
            <span class="git-meta-v git-mono" title={overview?.task?.base || '还没有任务起点检查点'}>{overview?.task?.short || '—'}</span>
          </div>
          <div class="git-meta-cell">
            <span class="git-meta-k">基线</span>
            {#if overview && overview.upstream}
              <span class="git-meta-v git-mono" title={cumBase ? `${cumBase}…HEAD（上游分叉点）` : '上游分叉点…HEAD'}>{overview.cumulative?.short || '—'}…HEAD</span>
            {:else}
              <span class="git-meta-v" title="未设置上游分支：基线为仓库根提交（第一次提交），只算改过的文件">无上游</span>
            {/if}
          </div>
        </div>
        <div class="git-tri">
          <div class="git-tri-cell" class:has={(overview?.staged || 0) > 0}>
            <span class="git-tri-n is-staged">{overview?.staged || 0}</span>
            <span class="git-tri-l">已暂存</span>
          </div>
          <div class="git-tri-cell" class:has={(overview?.unstaged || 0) > 0}>
            <span class="git-tri-n is-unstaged">{overview?.unstaged || 0}</span>
            <span class="git-tri-l">未暂存</span>
          </div>
          <div class="git-tri-cell" class:has={(overview?.untracked || 0) > 0}>
            <span class="git-tri-n is-untracked">{overview?.untracked || 0}</span>
            <span class="git-tri-l">未跟踪</span>
          </div>
        </div>
        <div class="git-ov-foot">
          <div class="git-owns-line" title="当前列表文件的归属统计">
            <span class="git-pill committed">已提交 <b>{ownCounts.committed}</b></span>
            <span class="git-pill uncommitted">未提交 <b>{ownCounts.uncommitted}</b></span>
            {#if ownCounts.stash > 0}<span class="git-pill stashed">草稿命中 <b>{ownCounts.stash}</b></span>{/if}
            {#if ownCounts.rollback > 0}<span class="git-pill rolled">回滚 <b>{ownCounts.rollback}</b></span>{/if}
            {#if ownCounts.untracked > 0}<span class="git-pill untracked">未跟踪 <b>{ownCounts.untracked}</b></span>{/if}
          </div>
          <div class="git-kinds-line">
            <span class:lit={(overview?.conflicts || 0) > 0}>冲突 <b>{overview?.conflicts || 0}</b></span>
            <span class:lit={(overview?.renames || 0) > 0}>重命名 <b>{overview?.renames || 0}</b></span>
            <span class:lit={(overview?.binaries || 0) > 0}>二进制 <b>{overview?.binaries || 0}</b></span>
            <span class:lit={(overview?.stash || 0) > 0}>草稿箱 <b>{overview?.stash || 0}</b></span>
          </div>
        </div>
      </div>
    </div>
    <!-- 改动范围：三档单选行（不再用三张卡） -->
    <div class="git-sec">
      <div class="git-sec-title">改动范围</div>
      <div class="git-box glide-tabs-y" use:glideIndicator={{ axis: 'y' }}>
        <button class="git-src" class:active={source === 'work'} title="工作区当前所有未提交的改动（暂存/未暂存/未跟踪），相对最后一次提交" on:click={() => pickSource('work')}>
          <span class="git-src-t">未提交改动</span>
          <span class="git-src-st"><span class="review-add">+{overview?.uncommitted?.adds || 0}</span><span class="review-del">-{overview?.uncommitted?.dels || 0}</span><span class="git-src-f">{overview?.uncommitted?.files || 0} 个文件</span></span>
        </button>
        <button class="git-src" class:active={source === 'cum'} title="已跟踪文件对上游分叉点（无上游时为最后一次提交）；未提交文件对各自首次被记录的快照" on:click={() => pickSource('cum')}>
          <span class="git-src-t">累计改动</span>
          <span class="git-src-st"><span class="review-add">+{overview?.cumulative?.adds || 0}</span><span class="review-del">-{overview?.cumulative?.dels || 0}</span><span class="git-src-f">{overview?.cumulative?.files || 0} 个文件</span></span>
        </button>
      </div>
    </div>
    {#if overview && overview.warning}
      <div class="git-missing-note">{overview.warning}</div>
    {/if}
  {/if}
  {#if warn && files.length}
    <!-- 后端人话提醒（如：陈旧子树）：细行显示，不弹不打扰 -->
    <div class="git-missing-note">{warn}</div>
  {/if}
  {#if canCommit && gitInfo && gitInfo.is_repo && !gitMissing}
    <!-- 提交：说明 + 已选数量 + 提交按钮（不再挤在清单顶上的一行） -->
    <div class="git-sec">
      <div class="git-sec-title">提交</div>
      <div class="git-box git-commit">
        <textarea
          class="commit-msg"
          rows="1"
          spellcheck="false"
          bind:value={commitMsg}
        ></textarea>
        <div class="git-commit-foot">
          <span>已选 {commitSelN} 个文件</span>
          <span class="flex-sp"></span>
          <button
            class="commit-go"
            disabled={commitBusy || !commitSelN}
            title="只做本地 commit，不推送；未跟踪文件默认不勾"
            on:click={() => dispatch('commit')}
          >
            {commitBusy ? '提交中…' : `提交 ${commitSelN} 个文件`}
          </button>
        </div>
      </div>
    </div>
    {#if commitErr}<div class="git-error">{commitErr}</div>{/if}
  {/if}
  {#if gitInfo && gitInfo.is_repo}
  {#if loading && !files.length}
    <div class="trace-empty">加载中…</div>
  {:else if error && !files.length}
    <div class="rp-empty">{error}</div>
  {:else if !files.length}
    <div class="rv-empty">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" /><path d="M8.5 12h7" /></svg>
      <div class="rv-empty-t">{source === 'cum' ? '相对基线没有改动' : source === 'work' ? '工作区没有未提交的改动' : '本任务还没有改动'}</div>
      <div class="rv-empty-d">
        {#if source === 'cum'}
          已跟踪文件对上游分叉点，未提交文件对各自首次被记录的快照。
        {:else if source === 'work'}
          暂存、未暂存和未跟踪的文件都会列在这里（相对最后一次提交）。
        {:else}
          agent 修改/创建文件后，这里会列出改动清单（相对本次任务起点）。
        {/if}
      </div>
    </div>
  {:else}
    <div class="git-sec git-files-sec">
      <div class="git-sec-title">文件 <span class="git-sec-count">{files.length} 个</span></div>
      <div class="git-box git-filebox">
        <div class="rv-list scroll-fade" use:scrollFade>
      {#each badgedRows as r (rowKey(r))}
        {#if r.kind === 'group'}
          <button
            class="rv-group"
            title={`${r.top}/：${r.count} 个未跟踪文件，点击${r.expanded ? '收起' : '展开'}`}
            on:click={() => (expandedGroups = { ...expandedGroups, [r.top]: !r.expanded })}
          >
            <svg class="rv-fico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 6.5h6l2 2h9v10h-17z" /></svg>
            <span class="rv-fname">{r.top}/</span>
            <span class="rv-gcount">{r.count} 个文件</span>
            <svg class="rv-chev" class:open={r.expanded} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
          </button>
        {:else if r.kind === 'more'}
          <div class="rv-more">还有 {r.count} 个文件未显示（目录太大，已折叠）</div>
        {:else}
          {@const f = r.f}
          {@const name = f.path.split(/[\\/]/).pop()}
          {@const dir = f.path.split(/[\\/]/).slice(0, -1).join('/')}
          {@const dc = diff[f.path] || {}}
          {@const rvIcon = fileTypeIconSvg(f.path)}
          <div class="rv-row" class:open={!!open[f.path]} data-path={f.path}>
            <button
              class="rv-file"
              class:added={f.status === 'A' || f.status === '?'}
              class:deleted={f.status === 'D'}
              class:nocheck={r.badge !== '未提交'}
              title={`${f.path}\n${gitStatusLabel(f.status)}\n右键：审查改动 / 预览 / 复制路径`}
              on:click={() => dispatch('togglerow', f)}
              on:contextmenu={(e) => {
                e.preventDefault();
                dispatch('menu', { x: e.clientX, y: e.clientY, path: f.path, file: f });
              }}
            >
              {#if rvIcon}
                <span class="rv-fico rv-fico-ft" aria-hidden="true">{@html rvIcon}</span>
              {:else}
                <svg class="rv-fico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M7 3.5h6.5L18 8v12.5H7z" /><path d="M13.5 3.5V8H18" /></svg>
              {/if}
              <span class="rv-fname">{name}</span>
              {#if dir}<span class="rv-fdir">{dir}/</span>{/if}
              <span class="rv-tail">
                {#if r.pillBadge && r.pillBadge !== '已提交' && r.pillBadge !== '未提交'}
                  <!-- 提交归属：置于 +A -D 前面，液态玻璃胶囊（保留 未跟踪 / stash / 回滚） -->
                  <span
                    class="rv-own"
                    class:committed={r.pillBadge === '已提交'}
                    class:uncommitted={r.pillBadge === '未提交'}
                    class:stashed={r.pillBadge === 'stash'}
                    class:rolled={r.pillBadge === '回滚'}
                    class:untracked={r.pillBadge === '未跟踪'}
                    title="提交归属"
                  >{r.pillBadge}</span>
                {/if}
                <!-- 未跟踪文件也有增删数（任务档后端按行数补了 adds）；无数字时保留等宽占位，保证 +A -D 与前面标签列对齐 -->
                {#if f.status !== '?' || f.adds || f.dels}
                  <span class="rv-stat"><span class="review-add">+{f.adds}</span><span class="review-del">-{f.dels}</span></span>
                {:else}
                  <span class="rv-stat rv-stat-empty" aria-hidden="true"></span>
                {/if}
              </span>
              <svg class="rv-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
            </button>
            {#if r.badge === '未提交'}
              <!-- 提交勾选框：正右缘、无底色描边（2026-11-22 用户：同模型选择里的方框） -->
              <input
                class="rv-check"
                type="checkbox"
                checked={!!commitSel[f.path]}
                title={`提交这个文件（${gitStatusLabel(f.status)}）`}
                on:change={() => dispatch('togglefile', f.path)}
              />
            {/if}
            {#if open[f.path]}
              <div class="rv-diffwrap">
                {#if dockCp}
                  <div class="rv-diffbar">
                    <button class="rv-fileundo" title="只把这一个文件恢复到任务开始前，其它文件不动" on:click={() => dispatch('undofile', f.path)}>撤销此文件的改动</button>
                  </div>
                {/if}
                {#if dc.loading}
                  <div class="rv-diffnote">加载中…</div>
                {:else if dc.error}
                  <div class="rv-diffnote">读取失败: {dc.error}</div>
                {:else if !dc.text}
                  {#if isBinaryPath(f.path)}
                    <div class="rv-diffnote">二进制文件，没有文本 diff；可在产物面板预览。</div>
                  {:else}
                    <div class="rv-diffnote">没有可显示的 diff（文件已删除，或没有文本改动）。</div>
                  {/if}
                {:else}
                  <div class="rv-diff-scroll scroll-fade" use:scrollFade>
                    <pre class="rv-diff">{#each rvParse(dc.text) as l, i (i)}<span class="rv-dl rv-dl-{l.t}">{#if l.t === 'add' || l.t === 'del' || l.t === 'ctx'}<span class="rv-dno">{l.o}</span><span class="rv-dno">{l.n}</span>{/if}<span class="rv-dtx">{l.s}</span></span>{/each}</pre>
                  </div>
                {/if}
              </div>
            {/if}
          </div>
        {/if}
      {/each}
        </div>
      </div>
    </div>
  {/if}
  {/if}
</div>

<style>
  /* git 面板样式：自 App.svelte 逐字平移（.rv-warn 与 .rv-menu 弹窗留在根）。
     .rp-empty 在 App.svelte 仍有原件；.trace-empty 原件已迁出。 */
  .trace-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12px;
  }
  .rp-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.7;
    padding: 0 16px;
  }
  .flex-sp {
    flex: 1;
  }
  .git-missing-note {
    padding: 9px 12px;
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--tint-orange-fg);
    border-bottom: 1px solid var(--g2);
  }
  /* —— git 面板状态行（分支 / HEAD / 领先落后）—— */
  .git-ref {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--g7);
    font-size: 13px;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .git-ref b {
    font-weight: 600;
  }
  .git-ico {
    width: 15px;
    height: 15px;
    flex: 0 0 auto;
    color: var(--g5);
  }
  .git-head {
    color: var(--g5);
    font-family: monospace;
    font-size: 11.5px;
  }
  .git-ab {
    color: var(--g6);
    font-family: monospace;
    font-size: 11.5px;
  }
  /* —— git 面板（概览 / 改动范围 / 提交 / 文件）—— */
  .git-pane {
    /* 撑满右栏视口，最后一块「文件」清单自动向下延展对齐下边缘且留出呼吸边距 */
    flex: 1 0 auto;
    height: 100%;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 2px 4px 0;
  }
  /* 非 git 仓库：撑满可视区，把那一行字居中（2026-12-09 用户） */
  .git-pane.norepo {
    flex: 1;
    justify-content: center;
  }
  .git-status {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0;
  }
  /* 提交：说明 + 已选数量 + 按钮，整块进分节 */
  .commit-msg {
    display: block;
    width: 100%;
    box-sizing: border-box;
    min-height: 36px;
    max-height: none;
    height: auto;
    padding: 8px 12px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--g7);
    font: 12.5px/1.5 inherit;
    resize: vertical;
    outline: none;
  }
  .git-commit-foot {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 10px 7px 12px;
    color: var(--g5);
    font-size: 11.5px;
  }
  .commit-go {
    flex: none;
    height: 28px;
    padding: 0 12px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    /* 跟全站主按钮一致：透明底 + 描边，不铺实底（2026-12-06 用户指出黑底突兀） */
    background: transparent;
    border: 1px solid var(--g3);
    color: var(--g7);
    font-size: 12px;
    font-weight: 620;
    cursor: pointer;
    border-radius: 7px;
    font-family: inherit;
  }
  .commit-go:hover:not(:disabled) {
    background: transparent;
    border-color: var(--g5);
  }
  .commit-go:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .git-error {
    font-size: 12px;
    color: var(--tint-red-fg);
    white-space: pre-wrap;
    word-break: break-word;
    padding: 0 4px;
  }
  /* —— git 面板：概览 / 改动范围 / 提交 / 文件四个分节 —— */
  .git-sec {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  .git-sec.git-files-sec {
    flex: 1 1 0%;
    min-height: 220px;
    padding-bottom: 10px;
    box-sizing: border-box;
  }
  .git-filebox {
    flex: 0 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .git-sec-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--g6);
  }
  .git-sec-count {
    margin-left: auto;
    font-size: 11.5px;
    font-weight: 400;
    color: var(--g5);
  }
  .git-box {
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
    overflow: hidden;
    background: transparent;
  }
  .git-box.glide-tabs-y {
    overflow: visible;
  }
  .git-box.glide-tabs-y::before {
    display: none;
  }
  .git-box.glide-tabs-y :global(.glide-bar) {
    left: -1.5px;
  }
  .git-box > * + * {
    position: relative;
  }
  .git-box > * + *::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
    pointer-events: none;
  }
  /* 概览仪表卡片：双列元信息 + 三态指标格 + 归属/特殊项底栏 */
  .git-meta-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }
  .git-meta-cell {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 12px;
    min-width: 0;
  }
  .git-meta-cell + .git-meta-cell {
    border-left: 1px solid var(--settings-nav-line);
  }
  .git-meta-k {
    flex: none;
    font-size: 11.5px;
    color: var(--g5);
  }
  .git-meta-v {
    min-width: 0;
    font-size: 12px;
    color: var(--g7);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .git-mono {
    font-family: Consolas, monospace;
    font-size: 11.5px;
  }
  .git-tri {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    padding: 8px 4px;
  }
  .git-tri-cell {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 2px 6px;
  }
  .git-tri-cell + .git-tri-cell {
    border-left: 1px solid var(--settings-nav-line);
  }
  .git-tri-n {
    font-size: 16px;
    font-weight: 600;
    line-height: 1.2;
    font-variant-numeric: tabular-nums;
    color: var(--g4);
    transition: color 0.16s ease;
  }
  .git-tri-cell.has .git-tri-n.is-staged {
    color: var(--tint-green-fg);
  }
  .git-tri-cell.has .git-tri-n.is-unstaged {
    color: var(--tint-orange-fg);
  }
  .git-tri-cell.has .git-tri-n.is-untracked {
    color: var(--tint-cyan-fg);
  }
  .git-tri-l {
    font-size: 11px;
    color: var(--g5);
  }
  .git-ov-foot {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 9px 12px;
  }
  .git-owns-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .git-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    line-height: 1.45;
    white-space: nowrap;
    /* 玻璃材质靠边、高光和投影显形，不铺色：中性玻璃边 + 顶部高光 + 底部内阴影 + 外投影。
       浅色下原来的白边白玻璃叠白面板会隐形；边框用全站控件描边变量，随壁纸/主题自适应。 */
    border: 1px solid var(--settings-nav-line);
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.5) 0%, rgba(255, 255, 255, 0.06) 100%);
    backdrop-filter: blur(8px) saturate(130%);
    -webkit-backdrop-filter: blur(8px) saturate(130%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.92),
      inset 0 -1px 0 rgba(0, 0, 0, 0.06),
      0 1px 2px rgba(0, 0, 0, 0.1),
      0 2px 6px rgba(0, 0, 0, 0.04);
    color: var(--g6);
    font-weight: 500;
  }
  :global([data-theme='dark']) .git-pill {
    border-color: rgba(255, 255, 255, 0.12);
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.08) 0%, rgba(255, 255, 255, 0.02) 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.14),
      0 1px 2px rgba(0, 0, 0, 0.22);
  }
  .git-pill b {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .git-pill::before {
    content: '';
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: currentColor;
    box-shadow: 0 0 4px color-mix(in srgb, currentColor 55%, transparent);
    opacity: 0.9;
  }
  .git-pill.committed {
    color: var(--tint-blue-fg);
  }
  .git-pill.uncommitted {
    color: var(--tint-orange-fg);
  }
  .git-pill.stashed {
    color: var(--tint-yellow-fg);
  }
  .git-pill.rolled {
    color: var(--g6);
  }
  .git-pill.untracked {
    color: var(--tint-cyan-fg);
  }
  /* 浅色：归属色再深一档，11px 小字在有色玻璃上也够清楚（深色模式沿用上面的亮色变量） */
  :global([data-theme='light']) .git-pill.committed {
    color: #34599f;
  }
  :global([data-theme='light']) .git-pill.uncommitted,
  :global([data-theme='light']) .git-pill.stashed {
    color: #775400;
  }
  :global([data-theme='light']) .git-pill.untracked {
    color: #0b6376;
  }
  .git-kinds-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 4px 10px;
    font-size: 11px;
    color: var(--g5);
  }
  .git-kinds-line b {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    color: var(--g5);
  }
  .git-kinds-line .lit,
  .git-kinds-line .lit b {
    color: var(--g7);
  }
  /* 三档改动范围：单选行（替代原三张卡） */
  .git-src {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 9px 12px;
    border: 0;
    background: transparent;
    font: inherit;
    text-align: left;
    cursor: pointer;
    color: var(--g6);
    transition: color 0.16s ease;
  }
  .git-src:hover {
    color: var(--g7);
  }
  .git-src.active {
    color: #1d4ed8;
  }
  :global([data-theme='dark']) .git-src.active {
    color: #8cb6ff;
  }
  .git-src-t {
    font-size: 13px;
  }
  .git-src.active .git-src-t {
    font-weight: 600;
  }
  .git-src-st {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .git-src-f {
    width: 54px;
    text-align: right;
    color: var(--g5);
  }
  /* 归属标签：液态玻璃胶囊 + 状态微光圆点（去彩色实底，与全站玻璃规范一致） */
  .rv-own {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1.45;
    padding: 1px 7px;
    border-radius: 999px;
    /* 同概览胶囊：只做玻璃材质（中性边 + 高光 + 投影），不铺色 */
    border: 1px solid var(--settings-nav-line);
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.46) 0%, rgba(255, 255, 255, 0.05) 100%);
    backdrop-filter: blur(8px) saturate(130%);
    -webkit-backdrop-filter: blur(8px) saturate(130%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.9),
      inset 0 -1px 0 rgba(0, 0, 0, 0.05),
      0 1px 2px rgba(0, 0, 0, 0.08);
    color: var(--g6);
    white-space: nowrap;
  }
  :global([data-theme='dark']) .rv-own {
    border-color: rgba(255, 255, 255, 0.12);
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.08) 0%, rgba(255, 255, 255, 0.02) 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.14),
      0 1px 2px rgba(0, 0, 0, 0.22);
  }
  .rv-own::before {
    content: '';
    width: 4.5px;
    height: 4.5px;
    border-radius: 50%;
    background: currentColor;
    box-shadow: 0 0 4px color-mix(in srgb, currentColor 55%, transparent);
    opacity: 0.9;
  }
  .rv-own.committed {
    color: var(--tint-blue-fg);
  }
  .rv-own.uncommitted {
    color: var(--tint-orange-fg);
  }
  .rv-own.stashed {
    color: var(--tint-yellow-fg);
  }
  .rv-own.rolled {
    color: var(--g6);
  }
  .rv-own.untracked {
    color: var(--tint-cyan-fg);
  }
  /* 浅色：行内归属标签同样深一档，深色模式不变 */
  :global([data-theme='light']) .rv-own.committed {
    color: #34599f;
  }
  :global([data-theme='light']) .rv-own.uncommitted,
  :global([data-theme='light']) .rv-own.stashed {
    color: #775400;
  }
  :global([data-theme='light']) .rv-own.untracked {
    color: #0b6376;
  }
  /* 增删计数（git 面板行与卡片共用） */
  .review-add {
    flex: none;
    color: var(--tint-green-fg);
    font-family: monospace;
    font-size: 11.5px;
  }
  .review-del {
    flex: none;
    color: var(--tint-red-fg);
    font-family: monospace;
    font-size: 11.5px;
  }
  /* 刷新：转圈图标，加载中不重复点 */
  .rv-btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    background: transparent;
    border: none;
    color: var(--g6);
    font-size: 12px;
    font-family: inherit;
    padding: 4px 6px;
    border-radius: 6px;
    cursor: pointer;
  }
  .rv-btn:hover {
    background: transparent;
    color: var(--g7);
  }
  .rv-undo {
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--settings-nav-line);
    border-radius: 7px;
  }
  .rv-refresh {
    width: 26px;
    height: 26px;
    padding: 0;
  }
  .rv-btn svg {
    width: 15px;
    height: 15px;
  }
  .rv-btn.spin svg {
    animation: rv-spin 0.9s linear infinite;
  }
  @keyframes rv-spin {
    to {
      transform: rotate(360deg);
    }
  }
  .rv-list {
    flex: 0 1 auto;
    min-height: 0;
    padding: 0;
    overflow-y: auto;
    overflow-x: hidden;
    --fade-size: 28px;
  }
  /* 清单行分隔线：和设置页/时间线同口径，左右各留 12px */
  .rv-list > * + * {
    position: relative;
  }
  .rv-list > * + *::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
    pointer-events: none;
  }
  /* 超大未跟踪目录的折叠行（SDK/JDK 安装目录一次上万文件，逐条铺会把源码淹没） */
  .rv-group {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    height: 38px;
    padding: 0 12px;
    background: transparent;
    border: none;
    color: var(--g7);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }
  .rv-group:hover {
    background: transparent;
  }
  .rv-group:hover .rv-fico,
  .rv-group:hover .rv-chev,
  .rv-chev.open {
    color: var(--g7);
  }
  .rv-group .rv-fico {
    flex: none;
    width: 14px;
    height: 14px;
    color: var(--g5);
  }
  .rv-gcount {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 11px;
    color: var(--g5);
    font-family: monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rv-chev.open {
    transform: rotate(180deg);
  }
  .rv-more {
    padding: 7px 12px;
    font-size: 11px;
    color: var(--g5);
  }
  .rv-empty {
    margin: auto;
    text-align: center;
    color: var(--g5);
    font-size: 12.5px;
    line-height: 1.7;
    padding: 24px 16px;
  }
  .rv-empty svg {
    width: 30px;
    height: 30px;
    color: var(--g4);
    margin-bottom: 8px;
  }
  .rv-empty-t {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--g6);
  }
  .rv-empty-d {
    font-size: 12.5px;
    line-height: 1.8;
    margin-top: 4px;
  }
  .rv-empty-link {
    margin-top: 10px;
    padding: 4px 10px;
    background: transparent;
    border: 1px solid var(--g3);
    border-radius: 6px;
    color: var(--g6);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .rv-empty-link:hover {
    border-color: var(--g4);
    color: var(--g7);
  }
  /* 行：紧凑行——文件名粗体 + 目录暗色，右侧增删 + 展开箭头。
     未提交档行首多一个提交勾选框：行改 flex，勾选框不参与伸缩、文件按钮吃掉余量、
     diff 展开块整行换行（flex-basis:100%），收起/展开两种态都不破版 */
  .rv-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    position: relative;
  }
  /* 提交勾选框：正右缘、无底色描边自绘勾（2026-11-22 用户：同模型选择里的方框，ModelPicker 同套） */
  .rv-check {
    appearance: none;
    width: 15px;
    height: 15px;
    flex: none;
    margin: 0 10px 0 0;
    display: inline-grid;
    place-items: center;
    border: 1.5px solid var(--g3);
    border-radius: 3px;
    background: transparent;
    cursor: pointer;
  }
  .rv-check:hover {
    border-color: var(--g5);
  }
  .rv-check:checked {
    border-color: var(--g6);
  }
  .rv-check:checked::before {
    content: '';
    width: 7px;
    height: 4px;
    border-left: 1.5px solid var(--g7);
    border-bottom: 1.5px solid var(--g7);
    transform: rotate(-45deg) translate(0, -1px);
  }
  .rv-file {
    flex: 1 1 0%; /* basis 0 + 可收缩：勾选框（正右缘）才不会被 width:100% 顶到换行 */
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 12px;
    background: transparent;
    border: none;
    color: var(--g7);
    font-size: 13px;
    font-family: inherit;
    text-align: left;
    cursor: pointer;
  }
  .rv-file.nocheck {
    /* 没勾选框的行右侧留出同宽空位：标签/箭头和带勾选框的行对齐（15px 勾选框 + 10px 间距） */
    padding-right: 37px;
  }
  .rv-file:hover {
    /* 悬停也不铺底色：点开后鼠标往往还停在行上，用户不要把文件行变成一条背景条。
       可点性由手型光标和右侧箭头表达。 */
    background: transparent;
  }
  .rv-file:not(.added):not(.deleted):hover .rv-fico,
  .rv-file:hover .rv-chev,
  .rv-row.open .rv-chev {
    color: var(--g7);
  }
  /* 点开文件后不给整行铺底色：用户只想要展开的 diff，不要一条背景条
     （展开态由右侧箭头旋转表达）。 */
  .rv-row.open .rv-file {
    background: transparent;
  }
  /* 展开/选中的文件：文件名转蓝（与侧栏/其它面板选中态统一） */
  .rv-row.open .rv-file .rv-fname {
    color: var(--ref-fg);
    font-weight: 600;
  }
  .rv-file .rv-fico {
    flex: none;
    width: 14px;
    height: 14px;
    color: var(--g5);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .rv-file .rv-fico-ft :global(svg) {
    width: 100%;
    height: 100%;
    display: block;
  }
  .rv-file.added .rv-fico {
    color: var(--tint-green-fg);
  }
  .rv-file.deleted .rv-fico {
    color: var(--tint-red-fg);
  }
  .rv-fname {
    flex: none;
    font-weight: 400;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rv-fdir {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 11.5px;
    color: var(--g5);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rv-tail {
    flex: none;
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .rv-stat {
    flex: none;
    min-width: 68px;
    display: inline-flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
    font-family: monospace;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .rv-stat .review-add,
  .rv-stat .review-del {
    min-width: 28px;
    text-align: right;
  }
  .rv-chev {
    flex: none;
    width: 14px;
    height: 14px;
    color: var(--g5);
    transition: transform 0.12s;
  }
  .rv-row.open .rv-chev {
    transform: rotate(180deg);
  }
  /* 就地展开的 diff：固定高度 + 上下柔淡遮罩 + 自适应面板宽度自动折行（无需左右拖动） */
  .rv-diffwrap {
    flex: 1 1 100%; /* 父行是 flex-wrap：展开的 diff 独占一行，不跟勾选框/文件名并排 */
    min-width: 0;
    position: relative;
    /* 代码区不再铺一层底色（与面板同底），增删/命中行自己的着色保留 */
    background: transparent;
    border-top: none;
  }
  .rv-diffwrap::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--divider-fade);
    pointer-events: none;
  }
  .rv-diff-scroll {
    max-height: 280px;
    overflow-y: auto;
    overflow-x: hidden;
    --fade-size: 28px;
  }
  /* 逐文件撤销：展开的 diff 顶部右侧，只影响这一个文件 */
  .rv-diffbar {
    display: flex;
    justify-content: flex-end;
    padding: 6px 12px 2px;
  }
  .rv-fileundo {
    border: 1px solid var(--g4);
    background: transparent;
    color: var(--g5);
    font-size: 11.5px;
    padding: 3px 9px;
    border-radius: 6px;
    cursor: pointer;
  }
  .rv-fileundo:hover {
    border-color: var(--g5);
    color: var(--ref-fg);
  }
  .rv-diffnote {
    padding: 12px;
    font-size: 12.5px;
    color: var(--g5);
  }
  .rv-diff {
    margin: 0;
    padding: 8px 0;
    width: 100%;
    box-sizing: border-box;
    font-family: Consolas, 'Courier New', monospace;
    font-size: 12px;
    line-height: 1.6;
  }
  .rv-dl {
    display: flex;
    align-items: stretch;
    width: 100%;
    min-width: 0;
  }
  .rv-dno {
    flex: none;
    width: 34px;
    padding-right: 7px;
    text-align: right;
    color: var(--g4);
    user-select: none;
    font-variant-numeric: tabular-nums;
  }
  .rv-dtx {
    flex: 1 1 0%;
    min-width: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    word-break: break-word;
    padding-right: 10px;
    color: var(--g6);
  }
  .rv-dl-add {
    background: color-mix(in srgb, var(--tint-green-bg) 55%, transparent);
  }
  .rv-dl-add .rv-dtx {
    color: var(--tint-green-fg);
  }
  .rv-dl-add .rv-dno {
    color: color-mix(in srgb, var(--tint-green-fg) 55%, var(--g4));
  }
  .rv-dl-del {
    background: color-mix(in srgb, var(--tint-red-bg) 55%, transparent);
  }
  .rv-dl-del .rv-dtx {
    color: var(--tint-red-fg);
  }
  .rv-dl-del .rv-dno {
    color: color-mix(in srgb, var(--tint-red-fg) 55%, var(--g4));
  }
  .rv-dl-hunk {
    background: transparent;
  }
  .rv-dl-hunk .rv-dtx {
    color: var(--diff-hunk-fg);
    padding-left: 4px;
  }
  .rv-dl-hunk .rv-dno {
    color: var(--g4);
  }
  .rv-dl-meta .rv-dtx {
    color: var(--g5);
    padding-left: 4px;
  }
</style>
