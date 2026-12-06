<script>
  // host 插件 UI（2026-12-05 去 iframe）：插件是用户本地可信代码，直接以 ES 模块
  // 挂进宿主页面。没有 postMessage、没有权限白名单、没有 iframe；插件能拿到宿主 DOM
  // 和同源 API，风险由用户自担。宿主只负责给容器、加载 ui.js/ui.css、兜住挂载异常。
  import { onMount, onDestroy } from 'svelte';

  export let ext = null;
  export let session = '';
  export let workspace = '';
  export let call = async () => {
    throw new Error('host bridge 未接入');
  };
  export let close = () => {};

  let box;
  let err = '';
  let dispose = null;
  let dead = false;

  function base(name, file) {
    return `/plugins/${encodeURIComponent(name)}/${String(file).split('/').map(encodeURIComponent).join('/')}`;
  }

  async function mountPlugin() {
    if (!box || !ext || !ext.mount) return;
    err = '';
    let link = null;
    try {
      if (ext.style) {
        link = document.createElement('link');
        link.rel = 'stylesheet';
        link.href = base(ext.name, ext.style);
        document.head.appendChild(link);
      }
      const mod = await import(/* @vite-ignore */ base(ext.name, ext.mount));
      if (dead) return;
      const root = document.createElement('div');
      root.className = 'host-plugin-root';
      box.appendChild(root);
      const ctx = {
        root,
        ext: { name: ext.name, title: ext.title, version: ext.version },
        session,
        workspace,
        theme: () => document.documentElement.dataset.theme || 'dark',
        call: (method, params) => call(method, params),
        close: () => close(),
        api: (url, opts) => fetch(url, opts),
      };
      const mounted = await mod.mount?.(root, ctx);
      dispose = async () => {
        try {
          if (typeof mounted === 'function') await mounted();
          else await mod.unmount?.();
        } catch {}
        link?.remove();
        root.remove();
      };
    } catch (e) {
      link?.remove();
      err = `插件界面加载失败：${e && e.message ? e.message : e}`;
    }
  }

  onMount(() => {
    mountPlugin();
    return () => {
      dead = true;
      Promise.resolve(dispose?.()).catch(() => {});
    };
  });
  onDestroy(() => {
    dead = true;
    Promise.resolve(dispose?.()).catch(() => {});
  });
</script>

<div class="host-plugin-wrap">
  <div class="host-plugin-box" bind:this={box}></div>
  {#if err}<div class="host-plugin-err">{err}</div>{/if}
</div>

<style>
  .host-plugin-wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .host-plugin-box {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  .host-plugin-err {
    flex: none;
    padding: 10px 12px;
    color: var(--tint-red-fg);
    font-size: 12.5px;
    border-top: 1px solid var(--g3);
  }
</style>
