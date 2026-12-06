<script>
  // 重命名弹窗（自 App.svelte 按视图拆出）：kind=session 会话 / project 项目。
  // modal 对象由宿主持有（{ kind, value }），输入直接改 value（对象按引用共享）。
  export let modal = null;
  import { createEventDispatcher } from 'svelte';
  const dispatch = createEventDispatcher();
  function submit() {
    // 会话标题不允许空（项目例外：留空=恢复文件夹名）。这里拦一道，
    // 免得弹窗无声关闭让用户以为改成了（2026-10-24 E2E D3）。
    if (modal && modal.kind === 'session' && !modal.value.trim()) return;
    dispatch('submit');
  }
  function close() {
    dispatch('close');
  }
</script>

{#if modal}
  <div class="modal-backdrop" on:click={close}>
    <div class="modal rename-modal" on:click|stopPropagation>
      <div class="modal-head">
        <b>{modal.kind === 'session' ? '重命名会话' : '重命名项目'}</b>
      </div>
      <div class="field">
        <input
          class="rename-input"
          bind:value={modal.value}
          placeholder={modal.kind === 'project' ? '留空恢复为文件夹名' : '会话标题'}
          on:keydown={(e) => {
            // 中文输入法组词中的 Enter 只确认候选词，不触发提交（与主输入框 handleKey 一致，F2）
            if (e.isComposing || e.keyCode === 229) return;
            if (e.key === 'Enter') submit();
          }}
        />
      </div>
      <div class="rename-actions">
        <button class="btn" on:click={close}>取消</button>
        <button
          class="btn primary"
          disabled={modal.kind === 'session' && !modal.value.trim()}
          on:click={submit}>确定</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .rename-modal {
    min-width: 380px;
  }
  .rename-input {
    width: 100%;
    box-sizing: border-box;
    /* 2026-12-03 用户要求：输入框去背景、只留边框 */
    background: transparent;
    border: 1px solid var(--g4);
    border-radius: 10px;
    color: var(--g7);
    font-size: 14px;
    padding: 9px 12px;
    outline: none;
  }
  .rename-input:focus {
    border-color: var(--g6);
  }
  .rename-actions {
    display: flex;
    justify-content: space-between; /* 取消在左、确定在右（2026-11-24 与项目文件夹弹窗对齐） */
    gap: 8px;
  }
</style>
