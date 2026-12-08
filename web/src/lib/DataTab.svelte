<script>
  // 数据管理（2026-11-02，2026-11-03 改版）：
  // 安装目录 / 数据目录都是可编辑输入框（📂 选目录或直接填），改了才能点「迁移」；
  // 迁移只复制不删旧，完成后自动重启后端，再弹窗问旧目录「删除 / 我自己删」。
  export let tab = '';

  let info = null;
  let loading = false;
  let busy = '';
  let msg = '';
  let err = '';
  // 操作类提示只在本页停留期间有效，下次进入本页（切页签/重开设置）就清
  $: if (tab === 'data') {
    msg = '';
    err = '';
  }
  let installInput = '';
  let dataInput = '';
  // 迁移/导入完成后的旧目录清理弹窗：{ install, data, kind: 'migrate'|'import' }
  let cleanup = null;
  // 迁移前确认弹窗（大框列表排版）：{ installFrom, installTo, dataFrom, dataTo, changedInstall, changedData }
  let migrateAsk = null;
  // 导入进度（后端解压时目录在增长，前端 400ms 轮询）
  let progress = null;
  let pct = 0;
  let progTimer = null;

  async function api(path, body) {
    const res = await fetch(path, body === undefined ? {} : {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    const j = await res.json().catch(() => ({}));
    if (!res.ok || j.error) throw new Error(j.error || `HTTP ${res.status}`);
    return j;
  }

  const norm = (s) => (s || '').trim().replace(/[\\/]+$/, '').toLowerCase();
  const isAbs = (s) => /^[a-zA-Z]:[\\/]/.test((s || '').trim()) || /^\\\\/.test((s || '').trim());
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  async function load() {
    loading = true;
    err = '';
    try {
      info = await api('/api/data/info');
      installInput = info.install_dir;
      dataInput = info.data_dir;
    } catch (e) {
      err = e.message || String(e);
    } finally {
      loading = false;
    }
  }
  $: if (tab === 'data' && !info && !loading) load();

  $: changedInstall = !!info && norm(installInput) !== norm(info.install_dir);
  $: changedData = !!info && norm(dataInput) !== norm(info.data_dir);
  $: canMigrate = !busy && !!info && (changedInstall || changedData) && isAbs(installInput) && isAbs(dataInput);

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / 1024 / 1024 / 1024).toFixed(1) + ' GB';
    if (v >= 1024 * 1024) return (v / 1024 / 1024).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(0) + ' KB';
    return v + ' B';
  }

  async function pick(kind) {
    err = '';
    try {
      const p = await api('/api/data/pick', { kind });
      if (!p.path) return;
      if (kind === 'install') installInput = p.path;
      else if (kind === 'data') dataInput = p.path;
    } catch (e) {
      err = e.message || String(e);
    }
  }

  async function openDir(which) {
    try {
      await api('/api/data/open', { which });
    } catch (e) {
      err = e.message || String(e);
    }
  }

  async function waitForRestart(oldStarted) {
    for (let i = 0; i < 120; i++) {
      await sleep(500);
      try {
        // 导入会换掉 server.token（导出包刻意不带令牌）：先拉一次静态首页让服务补发新 cookie，
        // 否则下面带旧 cookie 的 /api/data/info 永远 401，界面就卡在「正在重启后端…」。
        await fetch('/', { cache: 'no-store' });
        const d = await api('/api/data/info');
        if (d.started_at && d.started_at !== oldStarted) return true;
      } catch {
        // 重启窗口内连不上，继续等
      }
    }
    return false;
  }

  async function doMigrate() {
    if (!canMigrate) return;
    msg = '';
    err = '';
    // 确认弹窗改成大框列表（安装/数据各一行，旧 → 新；描边 + 行间分隔线）
    migrateAsk = {
      installFrom: info.install_dir,
      installTo: installInput.trim(),
      dataFrom: info.data_dir,
      dataTo: dataInput.trim(),
      changedInstall,
      changedData,
    };
  }

  async function runMigrate() {
    const m = migrateAsk;
    if (!m) return;
    migrateAsk = null;
    const started0 = (info && info.started_at) || 0;
    busy = 'migrate';
    try {
      const r = await api('/api/data/migrate', {
        install_dir: m.installTo,
        data_dir: m.dataTo,
        // 缓存不迁移（2026-11-12）：cache 可再生，且运行中的 WebView2 文件会被锁住；
        // 微调规则/自定义 CSS 已改存数据目录的 ui-prefs.json，不再依赖 Local Storage。
      });
      if (!r.restarting) {
        msg = '已复制完成，但自动重启失败，请手动重启 Pawch 后生效。';
        return;
      }
      msg = '已复制，正在重启后端…';
      const ok2 = await waitForRestart(started0);
      if (!ok2) {
        err = '后端 60 秒内没有恢复，请手动重启 Pawch。';
        return;
      }
      msg = '';
      if (r.old_install || r.old_data) {
        cleanup = { install: r.old_install, data: r.old_data, kind: 'migrate' };
        return;
      }
      location.reload();
    } catch (e) {
      err = e.message || String(e);
    } finally {
      busy = '';
    }
  }

  async function finishCleanup(deleteNow) {
    const c = cleanup;
    cleanup = null;
    if (deleteNow) {
      try {
        const r = await api('/api/data/cleanup_old', {});
        if ((r.scheduled || []).length) {
          // 旧目录里还有正在运行的壳/缓存：重启整个应用后才能删
          msg = '旧目录里有正在运行的程序，正在重启应用，退出后会自动删除…';
          const started0 = (info && info.started_at) || 0;
          await api('/api/data/restart_app', {});
          if (await waitForRestart(started0)) {
            location.reload();
            return;
          }
          return;
        }
      } catch (e) {
        err = e.message || String(e);
      }
    } else {
      try {
        await api('/api/data/forget_old', {});
      } catch {
        // 没有记录也无所谓
      }
    }
    location.reload();
  }

  async function pollProgress() {
    try {
      const p = await api('/api/data/import/progress');
      progress = p;
      // 按文件数算进度：体积统计会滞后，出现“100% 但只解压了 106/148 个文件”
      const total = p.total_files > 0 ? p.total_files : p.total_bytes;
      const done = p.total_files > 0 ? p.files : p.bytes;
      pct = total > 0 ? Math.min(99, Math.round((done / total) * 100)) : 0;
    } catch {
      // 后端正在重启时轮询会失败，忽略
    }
  }
  function startProgressPoll() {
    stopProgressPoll();
    progress = { running: true, bytes: 0, total_bytes: 0, files: 0, total_files: 0 };
    pct = 0;
    progTimer = setInterval(pollProgress, 400);
  }
  function stopProgressPoll() {
    if (progTimer) {
      clearInterval(progTimer);
      progTimer = null;
    }
  }

  async function doExport() {
    msg = '';
    err = '';
    try {
      busy = 'export';
      // 导出维持不带缓存（原勾选框默认态）：备份 zip 装 85MB 可再生的缓存只会虚胖
      const r = await api('/api/data/export', { include_cache: false });
      if (r.cancelled) return;
      msg = `已导出 ${r.files} 个文件到 ${r.path}（${fmtBytes(r.zip_bytes)}）。`;
    } catch (e) {
      err = e.message || String(e);
    } finally {
      busy = '';
    }
  }

  async function doImport() {
    msg = '';
    err = '';
    const started0 = (info && info.started_at) || 0;
    try {
      busy = 'import';
      startProgressPoll();
      const r = await api('/api/data/import', {});
      if (r.cancelled) return;
      stopProgressPoll();
      // 最后一轮轮询可能停在 106/148：用总量收尾，别让「100%」配一行没走完的数字
      if (progress && progress.total_files > 0) {
        progress = { ...progress, bytes: progress.total_bytes || progress.bytes, files: progress.total_files, running: false };
      }
      pct = 100;
      if (!r.restarting) {
        msg = '已导入，但自动重启失败，请手动重启 Pawch 后生效。';
        return;
      }
      msg = '已替换数据，正在重启后端…';
      if (!(await waitForRestart(started0))) {
        err = '后端 60 秒内没有恢复，请手动重启 Pawch。';
        return;
      }
      msg = '';
      // 旧数据已备份到 backup 目录，问用户删不删
      if (r.backup) {
        cleanup = { install: null, data: r.backup, kind: 'import' };
        return;
      }
      location.reload();
    } catch (e) {
      err = e.message || String(e);
    } finally {
      stopProgressPoll();
      busy = '';
    }
  }
</script>

{#if tab === 'data'}
  <div class="group-label">数据目录</div>
  <div class="list-box">
    <div class="data-row">
      <label class="data-k" for="install-dir">安装目录</label>
      <div class="path-ctl">
        <input id="install-dir" bind:value={installInput} spellcheck="false" placeholder="D:\Pawch Agent" />
        <button class="icon-btn" title="选择目录" aria-label="选择目录" on:click={() => pick('install')}>
          <svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.6l2 2h8.4A1.5 1.5 0 0 1 21 9.5v8A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5v-10z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" /></svg>
        </button>
        <button class="icon-btn" title="打开目录" aria-label="打开目录" on:click={() => openDir('install')}>
          <svg class="ic" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4 10 14"/><path d="M20 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h5"/></svg>
        </button>
      </div>
    </div>

    <div class="data-row">
      <label class="data-k" for="data-dir">数据目录</label>
      <div class="path-ctl">
        <input id="data-dir" bind:value={dataInput} spellcheck="false" placeholder="D:\pawch-data" />
        <button class="icon-btn" title="选择目录" aria-label="选择目录" on:click={() => pick('data')}>
          <svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.6l2 2h8.4A1.5 1.5 0 0 1 21 9.5v8A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5v-10z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" /></svg>
        </button>
        <button class="icon-btn" title="打开目录" aria-label="打开目录" on:click={() => openDir('data')}>
          <svg class="ic" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4 10 14"/><path d="M20 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h5"/></svg>
        </button>
      </div>
    </div>

    <div class="data-row">
      <span class="size-note">
        {#if info}数据 {fmtBytes(info.data_bytes)} · 缓存 {fmtBytes(info.cache_bytes)}{:else}正在读取目录信息…{/if}
      </span>
      <button class="btn" disabled={!canMigrate} on:click={doMigrate}>
        {busy === 'migrate' ? '迁移中…' : '迁移'}
      </button>
    </div>
  </div>

  {#if busy === 'migrate'}
    <div class="param-hint">正在复制目录，完成后会自动重启后端…</div>
  {/if}

  <div class="group-label">数据备份</div>
  <div class="list-box">
    <div class="data-row">
      <span class="data-k">备份操作</span>
      <div class="data-actions">
        <button class="btn" disabled={!!busy} on:click={doExport}>
          {busy === 'export' ? '导出中…' : '导出数据 zip'}
        </button>
        <button class="btn" disabled={!!busy} on:click={doImport}>
          {busy === 'import' ? `导入中… ${pct}%` : '从 zip 导入'}
        </button>
      </div>
    </div>
    {#if busy === 'import'}
      <div class="data-progress">
        <div class="prog"><div class="prog-fill" style={`width:${pct}%`}></div></div>
        <div class="param-hint">
          已解压 {fmtBytes(progress?.bytes || 0)} / {fmtBytes(progress?.total_bytes || 0)}（{progress?.files || 0} / {progress?.total_files || 0} 个文件）
        </div>
      </div>
    {/if}
  </div>
  <div class="param-hint">跨版本备份：先导入备份再升级；先升级再导出备份。</div>

  {#if msg}<div class="data-msg">{msg}</div>{/if}
  {#if err}<div class="data-err">{err}</div>{/if}

  {#if migrateAsk}
    <div class="modal-backdrop" on:click|self={() => (migrateAsk = null)}>
      <div class="modal cleanup-modal" on:click|stopPropagation>
        <div class="modal-head">
          <b>迁移目录</b>
          <span class="flex-sp"></span>
          <button class="btn ghost cleanup-x" title="关闭" aria-label="关闭" on:click={() => (migrateAsk = null)}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
          </button>
        </div>
        <div class="cleanup-list">
          <div class="cleanup-row">
            <span class="cleanup-k">安装目录</span>
            <div class="mig-paths">
              <span class="mig-old">{migrateAsk.installFrom}</span>
              {#if migrateAsk.changedInstall}
                <span class="mig-new">→ {migrateAsk.installTo}</span>
              {:else}
                <span class="mig-same">不变</span>
              {/if}
            </div>
          </div>
          <div class="cleanup-row">
            <span class="cleanup-k">数据目录</span>
            <div class="mig-paths">
              <span class="mig-old">{migrateAsk.dataFrom}</span>
              {#if migrateAsk.changedData}
                <span class="mig-new">→ {migrateAsk.dataTo}</span>
              {:else}
                <span class="mig-same">不变</span>
              {/if}
            </div>
          </div>
        </div>
        <div class="cleanup-note">目标目录不存在会自动创建；缓存不复制（可再生）；只复制、不删旧目录；完成后会自动重启后端。</div>
        <div class="cleanup-actions">
          <button class="btn" on:click={() => (migrateAsk = null)}>取消</button>
          <button class="btn primary strong" on:click={runMigrate}>确定</button>
        </div>
      </div>
    </div>
  {/if}

  {#if cleanup}
    <div class="modal-backdrop" on:click|self={() => finishCleanup(false)}>
      <div class="modal cleanup-modal" on:click|stopPropagation>
        <div class="modal-head">
          <b>{cleanup.kind === 'import' ? '导入完成' : '迁移完成'}</b>
          <span class="flex-sp"></span>
          <button class="btn ghost cleanup-x" title="关闭" aria-label="关闭" on:click={() => finishCleanup(false)}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
          </button>
        </div>
        <div class="cleanup-text">
          {cleanup.kind === 'import' ? '旧数据已备份到以下位置。' : '旧目录已不再使用。'}
        </div>
        <div class="cleanup-list">
          {#if cleanup.install}
            <div class="cleanup-row">
              <span class="cleanup-k">旧安装目录</span>
              <span class="cleanup-v">{cleanup.install}</span>
            </div>
          {/if}
          {#if cleanup.data}
            <div class="cleanup-row">
              <span class="cleanup-k">{cleanup.kind === 'import' ? '旧数据备份' : '旧数据目录'}</span>
              <span class="cleanup-v">{cleanup.data}</span>
            </div>
          {/if}
        </div>
        <div class="cleanup-note">点「删除」会立刻删；正被程序占用的文件会在应用自动重启后删掉。</div>
        <div class="cleanup-actions">
          <button class="btn" on:click={() => finishCleanup(false)}>保留</button>
          <button class="btn danger" on:click={() => finishCleanup(true)}>删除</button>
        </div>
      </div>
    </div>
  {/if}
{/if}

<style>
  .data-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    min-width: 0;
  }
  .data-k {
    flex: none;
    width: 64px;
    font-size: 13px;
    color: var(--g7);
  }
  .path-ctl {
    flex: 1;
    min-width: 0;
    height: 34px;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 3px 0 10px;
    border: 1.5px solid var(--g3);
    border-radius: 7px;
  }
  /* 浅色下 --g3 几乎和白底融在一起；但也不能用纯黑（2026-12-06 用户：描边不能太深）。
     用设置页分隔线那档灰，和旁边的分隔线同色。 */
  :global([data-theme='light']) .path-ctl {
    border-color: var(--settings-nav-line);
  }
  .path-ctl input {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding: 0;
    font-size: 12.5px;
    color: var(--g6);
    background: transparent;
    border: none;
    outline: none;
  }
  .icon-btn {
    width: 28px;
    height: 28px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--g5);
    background: transparent;
    border: none;
    border-radius: 6px;
    cursor: pointer;
  }
  .icon-btn .ic {
    display: block;
    width: 15px;
    height: 15px;
  }
  .icon-btn:hover {
    color: var(--g7);
  }
  .data-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .size-note {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    color: var(--g4);
  }
  .data-progress {
    padding: 10px 12px;
  }
  .prog {
    margin: 0;
    height: 6px;
    border-radius: 4px;
    background: var(--g2);
    overflow: hidden;
  }
  .prog-fill {
    height: 100%;
    background: linear-gradient(90deg, var(--brand), var(--brand-deep));
    transition: width 0.3s ease;
  }
  .data-msg {
    margin-top: 6px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--g5);
    overflow-wrap: anywhere;
  }
  .data-err {
    margin-top: 6px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--danger, #d9534f);
    overflow-wrap: anywhere;
  }
  /* 导入/迁移完成弹窗（2026-12-06）：与确认弹窗同款头部（标题 + 描边叉号），
     路径用大框列表 + 行间分隔线，动作 = 保留 / 红「删除旧数据」。 */
  .cleanup-modal {
    width: min(560px, 92vw);
  }
  .cleanup-modal .modal-head {
    padding-bottom: 10px;
    border-bottom: 1px solid var(--settings-nav-line);
  }
  .cleanup-x {
    width: 30px;
    height: 30px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
  }
  .cleanup-x svg {
    width: 14px;
    height: 14px;
  }
  .cleanup-text {
    font-size: 13px;
    line-height: 1.7;
    color: var(--g7);
  }
  .cleanup-list {
    border: 1px solid var(--settings-nav-line);
    border-radius: 10px;
  }
  .cleanup-row {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding: 9px 12px;
    position: relative;
  }
  .cleanup-row + .cleanup-row::before {
    content: "";
    position: absolute;
    top: 0;
    left: 12px;
    right: 12px;
    height: 1px;
    background: var(--settings-nav-line);
  }
  .cleanup-k {
    flex: none;
    width: 76px;
    font-size: 13px;
    color: var(--g7);
  }
  .cleanup-v {
    flex: 1;
    min-width: 0;
    font-family: Consolas, monospace;
    font-size: 12.5px;
    color: var(--g7);
    overflow-wrap: anywhere;
  }
  /* 迁移确认：一行两项，旧路径灰、换到的新路径亮，长路径自动换行 */
  .mig-paths {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-family: Consolas, monospace;
    font-size: 12.5px;
    overflow-wrap: anywhere;
  }
  .mig-old {
    color: var(--g5);
  }
  .mig-new {
    color: var(--g7);
  }
  .mig-same {
    color: var(--g5);
  }
  .cleanup-note {
    font-size: 12px;
    line-height: 1.6;
    color: var(--g5);
  }
  .cleanup-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  .pointer-warn {
    margin-top: 10px;
    color: var(--brand-text);
    line-height: 1.6;
  }
  .link-btn {
    padding: 0;
    border: none;
    background: none;
    color: var(--brand-text);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
    font: inherit;
  }
</style>
