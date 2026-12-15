<script>
  import { createEventDispatcher } from 'svelte';
  import ChatMessages from '../chatview/ChatMessages.svelte';

  export let record = null;
  export let liveMsgs = null;
  export let nowTick = 0;
  export let buildMessages = (list) => list || [];

  const dispatch = createEventDispatcher();

  let loading = false;
  let error = '';
  let rawMessages = [];
  let loadedChild = '';
  let lastStatus = '';

  $: persistedMsgs = buildMessages(rawMessages || []);
  $: msgs = liveMsgs && liveMsgs.length ? liveMsgs : persistedMsgs;

  async function fetchChild(silent = false) {
    const child = record?.child;
    if (!child) return;
    if (!silent) loading = true;
    error = '';
    try {
      const r = await fetch('/api/sessions/open', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: child }),
      }).then((res) => res.json());
      if (r.error) {
        error = r.error;
      } else {
        rawMessages = r.messages || [];
      }
    } catch (e) {
      error = String(e?.message || e || '加载子会话失败');
    } finally {
      loading = false;
    }
  }

  $: {
    const child = record?.child || '';
    const status = record?.status || '';
    if (child && child !== loadedChild) {
      loadedChild = child;
      lastStatus = status;
      rawMessages = [];
      if (!(liveMsgs && liveMsgs.length)) {
        fetchChild(false);
      }
    } else if (child && status !== lastStatus) {
      lastStatus = status;
      if (status && status !== 'running' && status !== 'queued') {
        fetchChild(true);
      }
    }
  }
</script>

<div class="sp-wrap">
  <div class="sp-chat">
    {#if !record?.child && !msgs.length}
      <div class="sp-empty">子代理排队等待启动中…</div>
    {:else if loading && !msgs.length}
      <div class="sp-empty">加载子会话过程…</div>
    {:else if error && !msgs.length}
      <div class="sp-err">{error}</div>
    {:else}
      <ChatMessages
        messageChunks={msgs.length ? [{ key: msgs[0].id || 'sub-0', n: msgs.length, msgs }] : []}
        messages={msgs}
        {nowTick}
        on:contentclick={(e) => dispatch('contentclick', e.detail)}
        on:openpreview={(e) => dispatch('openpreview', e.detail)}
      />
    {/if}
  </div>
</div>

<style>
  .sp-wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .sp-chat {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px 6px 20px;
  }
  .sp-empty,
  .sp-err {
    padding: 24px 12px;
    text-align: center;
    font-size: 12.5px;
    color: var(--g5);
  }
  .sp-err {
    color: var(--tint-red-fg, #f87171);
  }
  /* 只读子会话：隐藏主对话操作按钮（回滚/编辑/分叉/多选/引用），保留与主对话完全一致的气泡、过程块与复制能力 */
  :global(.sp-chat .msg-actions button:not(.msg-copy-btn)) {
    display: none;
  }
</style>
