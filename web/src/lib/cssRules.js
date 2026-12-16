// CSS 注入规则与微调规则导出/导入纯逻辑（自 App.svelte 拆出）。

export const CSS_RULES_KIND = 'agent-ui-css-rules';

export function buildCssRulesPayload({ customCss = '', microTweaks = {} } = {}) {
  return {
    type: CSS_RULES_KIND,
    version: 1,
    exportedAt: new Date().toISOString(),
    customCss,
    microTweaks,
  };
}

export function summarizeCssRules({ customCss = '', microTweaks = {} } = {}) {
  const n = Object.keys(microTweaks || {}).length;
  return `微调 ${n} 条${String(customCss || '').trim() ? ' + 手写 CSS' : ''}`;
}

/**
 * 解析导入的 CSS 规则文件内容。
 * 兼容：
 * 1) `{ type: 'agent-ui-css-rules', customCss, microTweaks }`
 * 2) 只含微调规则对象的旧版 JSON
 * 3) 纯手写 CSS 文本（`tweaks` 返回 `null`，表示不覆盖现有微调规则）
 */
export function parseCssRulesText(text) {
  const raw = String(text || '');
  let css = '';
  let tweaks = null;
  try {
    const data = JSON.parse(raw);
    if (!data || typeof data !== 'object' || Array.isArray(data)) {
      return { error: '不是有效的规则文件' };
    }
    if ('customCss' in data || 'microTweaks' in data || data.type === CSS_RULES_KIND) {
      css = typeof data.customCss === 'string' ? data.customCss : '';
      tweaks =
        data.microTweaks && typeof data.microTweaks === 'object' && !Array.isArray(data.microTweaks)
          ? data.microTweaks
          : {};
    } else {
      tweaks = data;
    }
  } catch (err) {
    if (/^[{[]/.test(raw.trim())) {
      return { error: err?.message || String(err) };
    }
    css = raw;
  }

  let count = 0;
  if (tweaks != null) {
    const clean = {};
    for (const [k, v] of Object.entries(tweaks)) {
      if (v && typeof v === 'object' && typeof v.sel === 'string' && v.sel) {
        clean[k] = v;
      }
    }
    tweaks = clean;
    count = Object.keys(tweaks).length;
  }

  return { css, tweaks, count, overwriteMicro: tweaks != null };
}
