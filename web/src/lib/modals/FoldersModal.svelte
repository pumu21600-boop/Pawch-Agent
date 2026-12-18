<script>
  import { backdropClose } from '../dom.js';
  export let foldersModal = false;
  export let foldersMsg = '';
  export let workspace = '';
  export let workspaceFolders = [];
  export let foldersBusy = false;
  export let addWorkspaceFolder = () => {};
  export let removeWorkspaceFolder = () => {};
</script>

{#if foldersModal}
  <!-- 多文件夹项目管理（2026-11-04，对齐 ZCode）：主目录固定，额外根可增删 -->
  <div class="modal-backdrop" use:backdropClose={() => (foldersModal = false)}>
    <div class="modal folders-modal" on:click|stopPropagation>
      {#if foldersMsg}<div class="hint">{foldersMsg}</div>{/if}
      <div class="folders-body">
        <div class="folders-row">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4l1.9 2.2h8.2c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7Z"/></svg>
          <div class="folders-info">
            <b>主目录</b>
            <div class="folders-path">{workspace || '（未设置工作区）'}</div>
          </div>
        </div>
        {#each workspaceFolders as f (f)}
          <div class="folders-row">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4l1.9 2.2h8.2c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7Z"/><path d="M3.5 10.5h17"/></svg>
            <div class="folders-info">
              <!-- 统一叫「副目录」：不加编号不加盘符；具体路径在下一行 -->
              <b>副目录</b>
              <div class="folders-path">{f}</div>
            </div>
            <button class="row-btn" title="从项目移除此文件夹（不删磁盘文件）" on:click={() => removeWorkspaceFolder(f)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M5 5l14 14M19 5 5 19"/></svg>
            </button>
          </div>
        {/each}
      </div>
      <div class="folders-foot">
        <button class="btn" on:click={addWorkspaceFolder} disabled={foldersBusy}>{foldersBusy ? '选择中…' : '添加文件夹…'}</button>
        <!-- 关闭挪到卡片右下角（2026-11-24 用户要求）：和左侧「添加文件夹…」分居两端 -->
        <button class="btn ghost" on:click={() => (foldersModal = false)}>关闭</button>
      </div>
    </div>
  </div>
{/if}

<style>
  /* —— 多文件夹项目管理弹窗 —— */
  .folders-modal {
    width: 560px;
  }
  .folders-body {
    margin-top: 6px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .folders-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    /* 2026-12-03 用户要求：文件夹框去背景、只留边框 */
    border: 1px solid var(--g4);
    border-radius: 8px;
    background: transparent;
  }
  .folders-row > svg {
    width: 17px;
    height: 17px;
    color: var(--g5);
    flex-shrink: 0;
  }
  .folders-info {
    flex: 1;
    min-width: 0;
  }
  .folders-info b {
    font-size: 13px;
    color: var(--g7);
  }
  .folders-path {
    font-size: 11px;
    color: var(--g5);
    font-family: Consolas, monospace;
    word-break: break-all;
    line-height: 1.5;
  }
  .folders-tag {
    font-size: 11px;
    color: var(--g5);
    flex-shrink: 0;
  }
  /* 「项目文件夹」弹窗里的移除钮（.row-btn 的宿主之一；侧栏行的同名样式在
     lib/session/Sidebar.svelte——scoped CSS 不跨组件，各自要带一份） */
  .row-btn {
    width: 28px;
    height: 28px;
    border-radius: 8px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    color: var(--g6);
    cursor: pointer;
    flex: none;
  }
  .row-btn:hover {
    background: transparent;
    color: var(--g7);
  }
  .row-btn svg {
    width: 17px;
    height: 17px;
  }
  .folders-foot {
    margin-top: 10px;
    display: flex;
    align-items: center;
    justify-content: space-between; /* 添加文件夹在左、关闭在右下角（2026-11-24） */
    gap: 10px;
  }
  .folders-foot .hint {
    flex: 1;
    text-align: right;
  }
</style>
