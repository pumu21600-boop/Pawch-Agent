<script>
  // 通用确认弹窗：桌面壳（Tauri WebView2）不实现 window.confirm/alert——
  // 原生调用静默无操作（wry 0.55 无 ScriptDialogOpening 处理，WebView2 默认
  // AreDefaultDialogDialogsEnabled=false），浏览器里又各有各的样式。全部确认/提示
  // 统一走应用内弹窗：壳内外行为一致，样式随设计系统。
  // modal 由宿主持有：{ text, okOnly, resolve }；resolve 由宿主在 answer 事件里调。
  export let modal = null;
  import { createEventDispatcher } from 'svelte';
  const dispatch = createEventDispatcher();
  function answer(ok) {
    dispatch('answer', ok);
  }
  function onKey(e) {
    if (e.key === 'Enter') answer(true);
    else if (e.key === 'Escape') answer(modal && modal.okOnly ? true : false);
  }
  // 不新增调用方字段：从文案推导标题/危险按钮，老调用点不用改
  $: title = !modal ? '' : modal.okOnly ? '提示'
    : /完全访问/.test(modal.text) ? '切换到完全访问'
    : /(撤销|回滚)/.test(modal.text) ? '确认回滚'
    : /(删除|清空|移除|丢弃)/.test(modal.text) ? '确认删除'
    : '确认';
  $: danger = !!modal && !modal.okOnly && /(完全访问|撤销|回滚|删除|清空|移除|丢弃)/.test(modal.text);
  $: okLabel = !modal ? '' : modal.okOnly ? '知道了'
    : /完全访问/.test(modal.text) ? '切换'
    : /(撤销|回滚)/.test(modal.text) ? '回滚'
    : /(删除|清空|移除|丢弃)/.test(modal.text) ? '删除'
    : '确定';
</script>

<svelte:window on:keydown={onKey} />

{#if modal}
  <div class="modal-backdrop" on:click={() => answer(modal.okOnly ? true : false)}>
    <div class="modal confirm-modal" on:click|stopPropagation>
      <div class="modal-head">
        <b>{title}</b>
        <span class="flex-sp"></span>
        <button class="btn ghost confirm-x" title="关闭" aria-label="关闭" on:click={() => answer(modal.okOnly ? true : false)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6 6 18"/></svg>
        </button>
      </div>
      <div class="confirm-text">{modal.text}</div>
      <div class="confirm-actions">
        {#if !modal.okOnly}
          <button class="btn" on:click={() => answer(false)}>取消</button>
        {/if}
        <button class={danger ? 'btn strong danger' : 'btn primary strong'} on:click={() => answer(true)}>{okLabel}</button>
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
</style>
