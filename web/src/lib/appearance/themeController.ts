// 主题外观、壁纸、自定义 CSS、UI 偏好与 CSS 规则导入/导出控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { apiDelete, apiPost, requestJson } from '../api';

export type ThemeMode = 'system' | 'dark' | 'light';
export type ResolvedTheme = 'dark' | 'light';
export type UiLanguage = 'zh' | 'en';

export interface ThemeOrigin {
  x?: number;
  y?: number;
}

export interface ThemeControllerState {
  themeMode: ThemeMode;
  theme: ResolvedTheme;
  customCss: string;
  microTweaks: Record<string, unknown>;
  wallpaper: string;
  wallpaperKind: string;
  wallpaperOpacity: number;
  floatOpacity: number;
  wallpaperEnabled: boolean;
  wallpaperMsg: string;
  uiLanguage: UiLanguage;
  uiPrefsLoaded: boolean;
}

export interface CssRulesParseResult {
  error?: string;
  css: string;
  tweaks: Record<string, unknown>;
  count: number;
  overwriteMicro: boolean;
}

export interface ThemeControllerDeps {
  sysDark: MediaQueryList;
  getState: () => ThemeControllerState;
  setThemeMode: (v: ThemeMode) => void;
  setTheme: (v: ResolvedTheme) => void;
  setCustomCss: (v: string) => void;
  setMicroTweaks: (v: Record<string, unknown>) => void;
  setWallpaper: (v: string) => void;
  setWallpaperKind: (v: string) => void;
  setWallpaperOpacity: (v: number) => void;
  setFloatOpacity: (v: number) => void;
  setWallpaperEnabledState: (v: boolean) => void;
  setWallpaperMsg: (v: string) => void;
  setUiLanguageState: (v: UiLanguage) => void;
  setUiPrefsLoaded: (v: boolean) => void;
  setUiPrefsPath: (v: string) => void;
  setSettingsMsg: (v: string) => void;
  apiJson: (url: string, init?: RequestInit, fallbackErr?: string) => Promise<Record<string, unknown>>;
  microCss: (tweaks: Record<string, unknown>) => string;
  escalateCss: (css: string) => string;
  applyFrameMicro: () => void;
  unstampAll: () => void;
  buildCssRulesPayload: (input: { customCss: string; microTweaks: Record<string, unknown> }) => unknown;
  summarizeCssRules: (input: { customCss: string; microTweaks: Record<string, unknown> }) => string;
  parseCssRulesText: (text: string) => CssRulesParseResult;
  confirmAsk: (msg: string) => Promise<boolean>;
}

export function createThemeController(deps: ThemeControllerDeps) {
  let uiPrefsTimer: ReturnType<typeof setTimeout> | undefined;

  function resolveTheme(mode: ThemeMode): ResolvedTheme {
    return mode === 'system' ? (deps.sysDark.matches ? 'dark' : 'light') : mode;
  }

  function applyThemeMode(m: ThemeMode, origin?: ThemeOrigin) {
    deps.setThemeMode(m);
    try {
      localStorage.setItem('theme', m);
    } catch {}
    const next = resolveTheme(m);
    const commit = () => {
      deps.setTheme(next);
      document.documentElement.dataset.theme = next;
    };
    if (!origin || typeof document.startViewTransition !== 'function') {
      commit();
      return;
    }
    const x = Number(origin.x) || window.innerWidth / 2;
    const y = Number(origin.y) || window.innerHeight / 2;
    const r = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
    const vt = document.startViewTransition(commit);
    vt.ready
      .then(() => {
        document.documentElement.animate(
          {
            clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${r}px at ${x}px ${y}px)`],
          },
          {
            duration: 520,
            easing: 'cubic-bezier(.22,1,.36,1)',
            pseudoElement: '::view-transition-new(root)',
          }
        );
      })
      .catch(() => {});
  }

  function toggleTheme() {
    applyThemeMode(deps.getState().theme === 'dark' ? 'light' : 'dark');
  }

  function applyUiLanguage() {
    const { uiLanguage } = deps.getState();
    document.documentElement.lang = uiLanguage === 'en' ? 'en' : 'zh-CN';
  }

  function saveUiPrefs(immediate = false) {
    const s = deps.getState();
    if (!s.uiPrefsLoaded) return;
    const send = () => {
      const cur = deps.getState();
      deps
        .apiJson(
          '/api/ui-prefs',
          {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              microTweaks: cur.microTweaks,
              customCss: cur.customCss,
              wallpaper: cur.wallpaper,
              wallpaperKind: cur.wallpaperKind,
              wallpaperOpacity: cur.wallpaperOpacity,
              floatOpacity: cur.floatOpacity,
              wallpaperEnabled: cur.wallpaperEnabled,
              uiLanguage: cur.uiLanguage,
            }),
          },
          '服务没有 UI 偏好接口（请重启服务）'
        )
        .catch(() => {});
    };
    if (uiPrefsTimer !== undefined) clearTimeout(uiPrefsTimer);
    if (immediate) send();
    else uiPrefsTimer = setTimeout(send, 500);
  }

  function setUiLanguage(lang: string) {
    const next: UiLanguage = lang === 'en' ? 'en' : 'zh';
    deps.setUiLanguageState(next);
    try {
      localStorage.setItem('pawchUiLang', next);
    } catch {}
    applyUiLanguage();
    saveUiPrefs(true);
  }

  function applyCustomCss(css?: string) {
    if (css !== undefined) deps.setCustomCss(css);
    const { customCss, microTweaks } = deps.getState();
    let el = document.getElementById('user-custom-css');
    if (!el) {
      el = document.createElement('style');
      el.id = 'user-custom-css';
      document.head.appendChild(el);
    }
    const mainTweaks = Object.fromEntries(
      Object.entries(microTweaks || {}).filter(([k]) => !k.startsWith('frame:'))
    );
    const micro = deps.microCss(mainTweaks);
    el.textContent = (micro ? `${micro}\n` : '') + deps.escalateCss(customCss);
    try {
      localStorage.setItem('customCss', customCss);
    } catch {}
    saveUiPrefs();
    deps.applyFrameMicro();
  }

  function persistMicroTweaks() {
    try {
      localStorage.setItem('microTweaks', JSON.stringify(deps.getState().microTweaks));
    } catch {}
    saveUiPrefs();
  }

  async function migrateLegacyImageWallpaper() {
    try {
      const { wallpaper } = deps.getState();
      const blob = await (await fetch(wallpaper)).blob();
      const d = await requestJson<{ url?: string }>('/api/wallpaper', {
        method: 'POST',
        headers: { 'Content-Type': blob.type || 'image/jpeg' },
        body: blob,
      });
      if (!d.url) return;
      const nextUrl = `${d.url}?v=${Date.now()}`;
      deps.setWallpaper(nextUrl);
      deps.setWallpaperKind('image');
      try {
        localStorage.setItem('wallpaper', nextUrl);
        localStorage.setItem('wallpaperKind', 'image');
      } catch {}
      saveUiPrefs(true);
    } catch {}
  }

  async function loadUiPrefs() {
    try {
      const p = await deps.apiJson('/api/ui-prefs', {}, '服务没有 UI 偏好接口（请重启服务）');
      deps.setUiPrefsPath(p && typeof p === 'object' && typeof p.path === 'string' ? p.path : '');
      const hasPrefs =
        p &&
        typeof p === 'object' &&
        (Boolean(p.microTweaks) || typeof p.customCss === 'string' || typeof p.wallpaper === 'string');
      if (hasPrefs) {
        if (p.microTweaks && typeof p.microTweaks === 'object') {
          deps.setMicroTweaks(p.microTweaks as Record<string, unknown>);
        }
        if (typeof p.customCss === 'string') deps.setCustomCss(p.customCss);
        if (typeof p.wallpaper === 'string') {
          deps.setWallpaper(p.wallpaper);
          try {
            if (p.wallpaper) localStorage.setItem('wallpaper', p.wallpaper);
            else localStorage.removeItem('wallpaper');
          } catch {}
        }
        if (typeof p.wallpaperKind === 'string') deps.setWallpaperKind(p.wallpaperKind);
        if (typeof p.wallpaperOpacity === 'number') deps.setWallpaperOpacity(p.wallpaperOpacity);
        if (typeof p.floatOpacity === 'number') {
          const fo = Math.max(0, Math.min(100, Math.round(p.floatOpacity)));
          deps.setFloatOpacity(fo);
        }
        if (typeof p.wallpaperEnabled === 'boolean') {
          deps.setWallpaperEnabledState(p.wallpaperEnabled);
          try {
            localStorage.setItem('wallpaperEnabled', p.wallpaperEnabled ? '1' : '0');
          } catch {}
        }
        if (typeof p.uiLanguage === 'string') {
          deps.setUiLanguageState(p.uiLanguage === 'en' ? 'en' : 'zh');
        }
        const cur = deps.getState();
        try {
          localStorage.setItem('microTweaks', JSON.stringify(cur.microTweaks));
        } catch {}
        try {
          localStorage.setItem('customCss', cur.customCss);
        } catch {}
        deps.setUiPrefsLoaded(true);
        applyCustomCss();
        if (cur.wallpaper.startsWith('data:')) await migrateLegacyImageWallpaper();
        if (typeof p.wallpaper !== 'string' && cur.wallpaper) saveUiPrefs(true);
        return;
      }
      deps.setUiPrefsLoaded(true);
      saveUiPrefs(true);
      if (deps.getState().wallpaper.startsWith('data:')) await migrateLegacyImageWallpaper();
    } catch {
      // 拉取失败时不置位 uiPrefsLoaded，避免后续 $:/自动保存 把本地默认值覆盖回服务端
    }
  }

  function setWallpaperEnabled(v: unknown) {
    const enabled = !!v;
    deps.setWallpaperEnabledState(enabled);
    try {
      localStorage.setItem('wallpaperEnabled', enabled ? '1' : '0');
    } catch {}
    saveUiPrefs(true);
  }

  function onWallpaperPick(e: Event) {
    const target = e.currentTarget as HTMLInputElement | null;
    const file = target?.files && target.files[0];
    if (target) target.value = '';
    if (!file) return;
    if (file.type.startsWith('video/')) {
      deps.setWallpaperMsg('保存中…');
      requestJson<{ url?: string }>('/api/wallpaper', {
        method: 'POST',
        headers: { 'Content-Type': file.type || 'video/mp4' },
        body: file,
      })
        .then((d) => {
          const nextUrl = `${d.url}?v=${Date.now()}`;
          deps.setWallpaper(nextUrl);
          deps.setWallpaperKind('video');
          try {
            localStorage.setItem('wallpaper', nextUrl);
            localStorage.setItem('wallpaperKind', 'video');
          } catch {}
          deps.setWallpaperMsg('');
          saveUiPrefs(true);
        })
        .catch((err: unknown) => {
          const msg = err instanceof Error ? err.message : String(err);
          deps.setWallpaperMsg(`视频背景保存失败：${msg}`);
        });
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const img = new Image();
      img.onload = () => {
        const max = 1920;
        const scale = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight));
        const w = Math.max(1, Math.round(img.naturalWidth * scale));
        const h = Math.max(1, Math.round(img.naturalHeight * scale));
        const cv = document.createElement('canvas');
        cv.width = w;
        cv.height = h;
        const ctx = cv.getContext('2d');
        if (!ctx) {
          deps.setWallpaperMsg('壁纸保存失败，换张小图试试');
          return;
        }
        ctx.fillStyle = '#ffffff';
        ctx.fillRect(0, 0, w, h);
        ctx.drawImage(img, 0, 0, w, h);
        cv.toBlob(
          async (blob) => {
            if (!blob) {
              deps.setWallpaperMsg('壁纸保存失败，换张小图试试');
              return;
            }
            try {
              const d = await requestJson<{ url?: string }>('/api/wallpaper', {
                method: 'POST',
                headers: { 'Content-Type': 'image/jpeg' },
                body: blob,
              });
              const nextUrl = `${d.url}?v=${Date.now()}`;
              deps.setWallpaper(nextUrl);
              deps.setWallpaperKind('image');
              try {
                localStorage.setItem('wallpaper', nextUrl);
                localStorage.setItem('wallpaperKind', 'image');
              } catch {}
              deps.setWallpaperMsg('');
              saveUiPrefs(true);
            } catch (err: unknown) {
              const msg = err instanceof Error ? err.message : String(err);
              deps.setWallpaperMsg(`壁纸保存失败：${msg}`);
            }
          },
          'image/jpeg',
          0.85
        );
      };
      img.src = String(reader.result);
    };
    reader.readAsDataURL(file);
  }

  function clearWallpaper() {
    apiDelete('/api/wallpaper').catch(() => {});
    deps.setWallpaper('');
    deps.setWallpaperKind('image');
    try {
      localStorage.removeItem('wallpaper');
      localStorage.removeItem('wallpaperKind');
    } catch {}
    deps.setWallpaperMsg('');
    saveUiPrefs(true);
  }

  function onWallpaperVideoMeta(e: Event) {
    const v = e?.currentTarget as HTMLVideoElement | null;
    if (v && v.videoWidth > 0) {
      if (deps.getState().wallpaperMsg.startsWith('该视频编码本机无法预览')) {
        deps.setWallpaperMsg('');
      }
      return;
    }
    deps.setWallpaperMsg('该视频编码本机无法预览画面（常见为 H.265/HEVC），请转为 H.264 后重试');
  }

  function onWallpaperVideoError() {
    deps.setWallpaperMsg('视频壁纸加载或解码失败，请转为 H.264 编码的 MP4 后重试');
  }

  async function exportCssRules() {
    const { customCss, microTweaks } = deps.getState();
    const payload = deps.buildCssRulesPayload({ customCss, microTweaks });
    const text = JSON.stringify(payload, null, 2);
    const summary = deps.summarizeCssRules({ customCss, microTweaks });
    try {
      const r = await apiPost<{ ok?: boolean; path?: string }>('/api/micro/export', {
        json: text,
        filename: 'ui-css-rules.json',
      });
      if (r && r.ok && r.path) {
        deps.setSettingsMsg(`已导出 CSS 规则（${summary}）→ ${r.path}`);
        return;
      }
    } catch {
      /* 旧服务没有这个端点：回落浏览器下载 */
    }
    const blob = new Blob([text], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'ui-css-rules.json';
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    deps.setSettingsMsg(`已导出 CSS 规则（${summary}）→ 浏览器默认下载目录（ui-css-rules.json）`);
  }

  function onImportCssRules(e: Event) {
    const target = e.target as HTMLInputElement | null;
    const file = target?.files && target.files[0];
    if (target) target.value = '';
    if (!file) return;
    const reader = new FileReader();
    reader.onerror = () => deps.setSettingsMsg('导入失败：文件读取错误');
    reader.onload = async (ev) => {
      const parsed = deps.parseCssRulesText(String(ev.target?.result ?? ''));
      if (parsed.error) {
        deps.setSettingsMsg(`导入失败：${parsed.error}`);
        return;
      }
      const { css, tweaks, count: n, overwriteMicro } = parsed;
      const cur = deps.getState();
      const existing = Object.keys(cur.microTweaks || {}).length;
      const scope = overwriteMicro ? `当前的 ${existing} 条微调规则和手写 CSS` : '当前的手写 CSS';
      if ((existing || cur.customCss.trim()) && !(await deps.confirmAsk(`导入将覆盖${scope}，继续？`))) return;
      deps.setCustomCss(css);
      if (overwriteMicro) {
        deps.setMicroTweaks(tweaks);
        persistMicroTweaks();
        deps.unstampAll();
      }
      applyCustomCss();
      deps.setSettingsMsg(
        overwriteMicro
          ? `已导入 CSS 规则（微调 ${n} 条${css.trim() ? ' + 手写 CSS' : ''}）`
          : '已导入手写 CSS'
      );
    };
    reader.readAsText(file);
  }

  return {
    resolveTheme,
    applyThemeMode,
    toggleTheme,
    applyUiLanguage,
    setUiLanguage,
    applyCustomCss,
    persistMicroTweaks,
    saveUiPrefs,
    loadUiPrefs,
    migrateLegacyImageWallpaper,
    setWallpaperEnabled,
    onWallpaperPick,
    clearWallpaper,
    onWallpaperVideoMeta,
    onWallpaperVideoError,
    exportCssRules,
    onImportCssRules,
  };
}
