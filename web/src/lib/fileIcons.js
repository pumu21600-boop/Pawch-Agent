/// 全量文件类型图标表（纯静态 16×16 SVG，不含任何用户输入，零外部依赖）。
/// 按特殊文件名 → 复合后缀 → 扩展名三级匹配；覆盖前端/后端/系统语言、脚本/构建、
/// 配置/数据/数据库/证书、文档/Office/电子书、图片/设计/音视频/3D/字体、压缩包/可执行文件。

function baseNameOf(filePath) {
  const s = String(filePath || '')
    .trim()
    .replace(/^(?:\/\/\?\/|\\\\\?\\)/, '')
    .replace(/[\\/]+$/, '');
  if (!s) return '';
  const parts = s.split(/[\\/]/);
  return parts[parts.length - 1] || s;
}

const wrap = (body, color = 'currentColor') =>
  `<svg viewBox="0 0 16 16" fill="none" style="color:${color}" aria-hidden="true">${body}</svg>`;

const badge = (text, color, fontSize = 6.2) =>
  wrap(
    `<rect x="1.6" y="1.8" width="12.8" height="12.4" rx="2.4" stroke="currentColor" stroke-width="1.25"/><text x="8" y="10.4" text-anchor="middle" font-size="${fontSize}" font-weight="700" font-family="system-ui,-apple-system,sans-serif" fill="currentColor">${text}</text>`,
    color
  );

// 复用几何体（按家族归类，颜色与标志区分清晰，14px 依然锐利）
const ICONS = {
  // —— 前端框架与 Web ——
  svelte: () =>
    wrap(
      '<path d="M11.6 3.2c-1-1.4-2.9-1.7-4.3-.7L4.7 4.2a3.1 3.1 0 0 0-.8 4.2l.4.5-.2.4a3.1 3.1 0 0 0 .6 3.6c1 1.4 2.9 1.7 4.3.7l2.6-1.7a3.1 3.1 0 0 0 .8-4.2l-.4-.5.2-.4a3.1 3.1 0 0 0-.6-3.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/><path d="M6.4 9.7 9.6 6.3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>',
      '#ff6a3d'
    ),
  vue: () =>
    wrap(
      '<path d="M2 3.2h2.8L8 8.7l3.2-5.5H14L8 13.5 2 3.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M5.1 3.2 8 8.2l2.9-5" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/>',
      '#42b883'
    ),
  astro: () =>
    wrap(
      '<path d="M8 2.2 12.6 12.6c-1.5-.8-3-.9-4.6-.9s-3.1.1-4.6.9L8 2.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M6.3 12.2c.3 1 .9 1.6 1.7 1.8.8-.2 1.4-.8 1.7-1.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>',
      '#ff5d01'
    ),
  reactTs: () =>
    wrap(
      '<circle cx="8" cy="8" r="1.4" fill="currentColor"/><ellipse cx="8" cy="8" rx="6" ry="2.4" stroke="currentColor" stroke-width="1.15"/><ellipse cx="8" cy="8" rx="6" ry="2.4" transform="rotate(60 8 8)" stroke="currentColor" stroke-width="1.15"/><ellipse cx="8" cy="8" rx="6" ry="2.4" transform="rotate(120 8 8)" stroke="currentColor" stroke-width="1.15"/>',
      '#4f9df5'
    ),
  reactJs: () =>
    wrap(
      '<circle cx="8" cy="8" r="1.4" fill="currentColor"/><ellipse cx="8" cy="8" rx="6" ry="2.4" stroke="currentColor" stroke-width="1.15"/><ellipse cx="8" cy="8" rx="6" ry="2.4" transform="rotate(60 8 8)" stroke="currentColor" stroke-width="1.15"/><ellipse cx="8" cy="8" rx="6" ry="2.4" transform="rotate(120 8 8)" stroke="currentColor" stroke-width="1.15"/>',
      '#38bdf8'
    ),
  ts: () => badge('TS', '#4f9df5', 6.4),
  dts: () => badge('dT', '#60a5fa', 6.0),
  js: () => badge('JS', '#e5c05b', 6.4),
  html: () =>
    wrap(
      '<path d="M5.6 4.4 2.4 8l3.2 3.6M10.4 4.4 13.6 8l-3.2 3.6M8.9 3.6 7.1 12.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>',
      '#fb923c'
    ),
  xml: () =>
    wrap(
      '<path d="M5.6 4.4 2.4 8l3.2 3.6M10.4 4.4 13.6 8l-3.2 3.6M8.9 3.6 7.1 12.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>',
      '#38bdf8'
    ),
  css: () =>
    wrap(
      '<path d="M6.2 3.2 4.6 12.8M11.4 3.2 9.8 12.8M3.3 6.1h9.7M2.9 10h9.7" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>',
      '#38bdf8'
    ),
  scss: () =>
    wrap(
      '<path d="M6.2 3.2 4.6 12.8M11.4 3.2 9.8 12.8M3.3 6.1h9.7M2.9 10h9.7" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>',
      '#f472b6'
    ),
  svg: () =>
    wrap(
      '<path d="M3 13 6.2 6.2 13 3l-3.2 6.8L3 13Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.2" fill="currentColor"/><circle cx="3" cy="13" r="1" fill="currentColor"/><circle cx="13" cy="3" r="1" fill="currentColor"/>',
      '#f59e0b'
    ),
  wasm: () => badge('WA', '#a78bfa', 5.8),
  graphql: () =>
    wrap(
      '<polygon points="8,2.2 13,5.1 13,10.9 8,13.8 3,10.9 3,5.1" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><polygon points="8,2.6 12.6,10.6 3.4,10.6" stroke="currentColor" stroke-width="1.05" stroke-linejoin="round"/>',
      '#e879f9'
    ),
  prisma: () =>
    wrap(
      '<path d="M8 2.2 13 11.4 6.4 13.8 3 10.6 8 2.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M8 2.6 6.4 13.5" stroke="currentColor" stroke-width="1.15"/>',
      '#2dd4bf'
    ),

  // —— 系统与通用编程语言 ——
  rust: () =>
    wrap(
      '<circle cx="8" cy="8" r="4.8" stroke="currentColor" stroke-width="1.35" stroke-dasharray="2.1 1.4"/><circle cx="8" cy="8" r="1.9" stroke="currentColor" stroke-width="1.35"/>',
      '#e08a5d'
    ),
  python: () =>
    wrap(
      '<path d="M5 4.2a2.2 2.2 0 0 1 2.2-2h1.6a2 2 0 0 1 2 2v2a1.8 1.8 0 0 1-1.8 1.8H6.2a1.8 1.8 0 0 0-1.8 1.8v2a2 2 0 0 0 2 2h1.6a2.2 2.2 0 0 0 2.2-2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="7.2" cy="4.4" r=".75" fill="currentColor"/><circle cx="8.8" cy="11.6" r=".75" fill="currentColor"/>',
      '#60a5fa'
    ),
  jupyter: () =>
    wrap(
      '<ellipse cx="8" cy="8" rx="5.5" ry="2.7" stroke="currentColor" stroke-width="1.25"/><circle cx="4" cy="4" r="1" fill="currentColor"/><circle cx="12.2" cy="11.8" r="1.1" fill="currentColor"/><circle cx="12.4" cy="4.4" r=".75" fill="currentColor"/>',
      '#f97316'
    ),
  go: () => badge('GO', '#22d3ee', 6.1),
  c: () => badge('C', '#60a5fa', 7.4),
  cpp: () => badge('C+', '#3b82f6', 6.1),
  header: () => badge('H', '#a78bfa', 7.4),
  csharp: () => badge('C#', '#a855f7', 6.0),
  java: () =>
    wrap(
      '<path d="M3.5 6.8h7.2v3.6a3 3 0 0 1-3 3H6.5a3 3 0 0 1-3-3V6.8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M10.7 7.6h1.5a1.4 1.4 0 0 1 0 2.8h-1.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><path d="M5.6 4.6c.4-.8-.3-1.4.2-2.1M8.2 4.6c.4-.8-.3-1.4.2-2.1" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>',
      '#f97316'
    ),
  kotlin: () =>
    wrap(
      '<path d="M3.2 2.8h9.6L8 8l4.8 5.2H3.2V2.8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M3.2 8.2 8.6 2.8" stroke="currentColor" stroke-width="1.15"/>',
      '#a855f7'
    ),
  swift: () =>
    wrap(
      '<path d="M3.2 10.6c2.6 2.4 6.5 2.4 8.8.4.4.4.8.7 1.1.8-.3-1-.4-1.8-.1-2.7.7-2.2-.3-4.7-2.6-6.3 1.1 1.8.8 3.6-.3 4.8-1.4-1.1-3-2.5-4.3-4.1.7 1.6 1.7 3 2.8 4.1-1.6-.6-3.2-1.7-4.5-3.1.9 1.9 2.3 3.5 4.2 4.6-1.7.7-3.6.7-5.1 1.5Z" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/>',
      '#fb7185'
    ),
  objc: () => badge('OC', '#60a5fa', 5.9),
  dart: () =>
    wrap(
      '<path d="M4.2 4.2 8.2 2.4 13 7.2v4.6l-1.4 1.4H7L2.6 8.8V5.6l1.6-1.4Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M4.4 4.4 12.6 12.6" stroke="currentColor" stroke-width="1.15"/>',
      '#38bdf8'
    ),
  ruby: () =>
    wrap(
      '<path d="M4.6 3.2h6.8l2.2 3.1L8 13.2 2.4 6.3l2.2-3.1Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M2.6 6.3h10.8M6.2 3.2 5.4 6.3 8 13.1l2.6-6.8-.8-3.1" stroke="currentColor" stroke-width="1.05" stroke-linejoin="round"/>',
      '#f43f5e'
    ),
  php: () =>
    wrap(
      '<ellipse cx="8" cy="8" rx="6.4" ry="4.1" stroke="currentColor" stroke-width="1.2"/><text x="8" y="9.8" text-anchor="middle" font-size="5.2" font-weight="700" font-family="system-ui,sans-serif" fill="currentColor">php</text>',
      '#818cf8'
    ),
  lua: () =>
    wrap(
      '<circle cx="7.6" cy="8.4" r="4.6" stroke="currentColor" stroke-width="1.25"/><circle cx="9.2" cy="6.8" r="1.1" fill="currentColor"/><circle cx="12.6" cy="3.4" r="1.2" fill="currentColor"/>',
      '#60a5fa'
    ),
  zig: () =>
    wrap(
      '<path d="M3.2 4h9.6L4.2 12h8.6" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>',
      '#f59e0b'
    ),
  nim: () =>
    wrap(
      '<path d="M2.4 11.4 3.4 5l3 2.5L8 3.6l1.6 3.9 3-2.5 1 6.4H2.4Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>',
      '#facc15'
    ),
  elixir: () =>
    wrap(
      '<path d="M8 2.2C6 5.4 4.2 7.5 4.2 9.8a3.8 3.8 0 0 0 7.6 0C11.8 7.5 10 5.4 8 2.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/>',
      '#c084fc'
    ),
  lambda: () =>
    wrap(
      '<path d="M4.2 3.2h2.2l4.6 9.6h1.2M7.6 7.4 4 12.8" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>',
      '#a78bfa'
    ),
  julia: () =>
    wrap(
      '<circle cx="8" cy="4.6" r="1.9" stroke="currentColor" stroke-width="1.25"/><circle cx="4.8" cy="10.6" r="1.9" stroke="currentColor" stroke-width="1.25"/><circle cx="11.2" cy="10.6" r="1.9" stroke="currentColor" stroke-width="1.25"/>',
      '#c084fc'
    ),
  rLang: () => badge('R', '#38bdf8', 7.4),
  perl: () => badge('PL', '#60a5fa', 6.1),
  solidity: () =>
    wrap(
      '<path d="M8 2.2 12.2 8 8 13.8 3.8 8 8 2.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M4 8h8" stroke="currentColor" stroke-width="1.05"/>',
      '#94a3b8'
    ),
  proto: () =>
    wrap(
      '<circle cx="4.2" cy="4.4" r="1.6" stroke="currentColor" stroke-width="1.2"/><circle cx="11.8" cy="4.4" r="1.6" stroke="currentColor" stroke-width="1.2"/><circle cx="8" cy="11.8" r="1.6" stroke="currentColor" stroke-width="1.2"/><path d="M5.8 4.4h4.4M5 5.8l2.2 4.5M11 5.8l-2.2 4.5" stroke="currentColor" stroke-width="1.15"/>',
      '#2dd4bf'
    ),
  shader: () =>
    wrap(
      '<path d="M8 2.2 13 5v6l-5 2.8L3 11V5l5-2.8Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M3.2 5.2 8 8l4.8-2.8M8 8v5.6" stroke="currentColor" stroke-width="1.1"/>',
      '#c084fc'
    ),
  nix: () =>
    wrap(
      '<path d="M8 2.2v11.6M3 5.1l10 5.8M13 5.1 3 10.9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/><circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.15"/>',
      '#60a5fa'
    ),
  terraform: () =>
    wrap(
      '<path d="M2.6 3.2 6.6 5.4v4.2L2.6 7.4V3.2ZM7.4 5.8l4 2.2v4.2l-4-2.2V5.8ZM12.2 5.4l1.4-.8v4.2l-1.4.8V5.4Z" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/>',
      '#a78bfa'
    ),
  chip: () =>
    wrap(
      '<rect x="4.4" y="4.4" width="7.2" height="7.2" rx="1.2" stroke="currentColor" stroke-width="1.2"/><path d="M6.4 2.2v2.2M9.6 2.2v2.2M6.4 11.6v2.2M9.6 11.6v2.2M2.2 6.4h2.2M2.2 9.6h2.2M11.6 6.4h2.2M11.6 9.6h2.2" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>',
      '#34d399'
    ),

  // —— 终端脚本与构建系统 ——
  shell: () =>
    wrap(
      '<path d="m3.4 4.8 3.2 3.2-3.2 3.2M8.2 11.4h4.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>',
      '#4ade80'
    ),
  powershell: () =>
    wrap(
      '<path d="m3.4 4.8 3.2 3.2-3.2 3.2M8.2 11.4h4.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>',
      '#38bdf8'
    ),
  batch: () =>
    wrap(
      '<path d="m3.4 4.8 3.2 3.2-3.2 3.2M8.2 11.4h4.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>',
      '#a3e635'
    ),
  docker: () =>
    wrap(
      '<rect x="3" y="7.8" width="10" height="4.4" rx="1.6" stroke="currentColor" stroke-width="1.2"/><path d="M4.8 7.8V5.6h2.2v2.2M7.6 7.8V5.6h2.2v2.2M6.2 5.6V3.6h2.2v2" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/>',
      '#38bdf8'
    ),
  git: () =>
    wrap(
      '<circle cx="5.2" cy="4.2" r="1.5" stroke="currentColor" stroke-width="1.2"/><circle cx="5.2" cy="11.8" r="1.5" stroke="currentColor" stroke-width="1.2"/><circle cx="11" cy="7.2" r="1.5" stroke="currentColor" stroke-width="1.2"/><path d="M5.2 5.7v4.6M5.2 9.8c0-1.6 1.5-2.6 4.3-2.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>',
      '#f97316'
    ),
  build: () =>
    wrap(
      '<circle cx="8" cy="8" r="2.2" stroke="currentColor" stroke-width="1.25"/><path d="M8 2.4v1.5M8 12.1v1.5M2.4 8h1.5M12.1 8h1.5M4 4l1.1 1.1M10.9 10.9 12 12M12 4l-1.1 1.1M5.1 10.9 4 12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>',
      '#f59e0b'
    ),
  npm: () =>
    wrap(
      '<path d="M8 2.2 13.2 5v6L8 13.8 2.8 11V5L8 2.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M2.9 5.1 8 7.8l5.1-2.7M8 7.8v5.8" stroke="currentColor" stroke-width="1.15"/>',
      '#ef4444'
    ),

  // —— 配置、数据、数据库、日志、密钥 ——
  json: () =>
    wrap(
      '<path d="M5.4 3.1c-1 0-1.3.7-1.3 1.5v1.8c0 .8-.5 1.3-1.2 1.6.7.3 1.2.8 1.2 1.6v1.8c0 .8.3 1.5 1.3 1.5M10.6 3.1c1 0 1.3.7 1.3 1.5v1.8c0 .8.5 1.3 1.2 1.6-.7.3-1.2.8-1.2 1.6v1.8c0 .8-.3 1.5-1.3 1.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>',
      '#facc15'
    ),
  yaml: () =>
    wrap(
      '<path d="M3 4h3.2M8 4h5M5 8h3.2M10 8h3M5 12h3.2M10 12h3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>',
      '#fb7185'
    ),
  toml: () =>
    wrap(
      '<path d="M4.8 3H3v10h1.8M11.2 3H13v10h-1.8M5.8 5.5h4.4M8 5.5v5.3" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>',
      '#fb923c'
    ),
  config: () =>
    wrap(
      '<path d="M3 4.6h10M3 8h10M3 11.4h10" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><circle cx="5.6" cy="4.6" r="1.3" fill="currentColor"/><circle cx="10.4" cy="8" r="1.3" fill="currentColor"/><circle cx="6.8" cy="11.4" r="1.3" fill="currentColor"/>',
      '#94a3b8'
    ),
  env: () =>
    wrap(
      '<circle cx="5.8" cy="8" r="2.7" stroke="currentColor" stroke-width="1.25"/><path d="M8.5 8h5M11.6 8v2.1M13.5 8v1.6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>',
      '#eab308'
    ),
  lock: () =>
    wrap(
      '<rect x="3.5" y="7.2" width="9" height="6.2" rx="1.4" stroke="currentColor" stroke-width="1.25"/><path d="M5.5 7.2V5.4a2.5 2.5 0 0 1 5 0v1.8" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>',
      '#94a3b8'
    ),
  database: () =>
    wrap(
      '<ellipse cx="8" cy="4.2" rx="4.8" ry="1.8" stroke="currentColor" stroke-width="1.25"/><path d="M3.2 4.2v7.6c0 1 2.1 1.8 4.8 1.8s4.8-.8 4.8-1.8V4.2M3.2 8c0 1 2.1 1.8 4.8 1.8s4.8-.8 4.8-1.8" stroke="currentColor" stroke-width="1.25"/>',
      '#38bdf8'
    ),
  csv: () =>
    wrap(
      '<rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.5" stroke="currentColor" stroke-width="1.2"/><path d="M2.2 6.3h11.6M2.2 9.8h11.6M6.3 6.3v6.9M10.1 6.3v6.9" stroke="currentColor" stroke-width="1.1"/>',
      '#4ade80'
    ),
  log: () =>
    wrap(
      '<path d="M3.2 4.2h9.6M3.2 7.2h7.6M3.2 10.2h9.6M3.2 13h5.4" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>',
      '#94a3b8'
    ),
  diff: () =>
    wrap(
      '<path d="M8 3.2v5.2M5.4 5.8h5.2M5.4 11.8h5.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>',
      '#4ade80'
    ),
  cert: () =>
    wrap(
      '<path d="M8 2.2 12.6 4v3.8c0 2.8-1.9 4.9-4.6 6-2.7-1.1-4.6-3.2-4.6-6V4L8 2.2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="m6 8 1.4 1.4L10.3 6.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>',
      '#eab308'
    ),

  // —— 文档、Office、电子书 ——
  markdown: () =>
    wrap(
      '<path d="M3.2 3.5h9.6a1.1 1.1 0 0 1 1.1 1.1v6.8a1.1 1.1 0 0 1-1.1 1.1H3.2a1.1 1.1 0 0 1-1.1-1.1V4.6a1.1 1.1 0 0 1 1.1-1.1Z" stroke="currentColor" stroke-width="1.25"/><path d="M4.5 9.8V6.2L6.3 8.4l1.8-2.2v3.6M10.7 6.3v3.4m0 0-1.2-1.2m1.2 1.2 1.2-1.2" stroke="currentColor" stroke-width="1.15" stroke-linecap="round" stroke-linejoin="round"/>',
      '#60a5fa'
    ),
  readme: () =>
    wrap(
      '<circle cx="8" cy="8" r="5.6" stroke="currentColor" stroke-width="1.25"/><path d="M8 7.2v3.6" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="8" cy="5.2" r=".75" fill="currentColor"/>',
      '#38bdf8'
    ),
  text: () =>
    wrap(
      '<path d="M4.2 2.2h5.2L12.6 5.4v8.4H4.2V2.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M9.4 2.2v3.2h3.2M6 8h4.8M6 10.6h3.6" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>',
      '#94a3b8'
    ),
  pdf: () =>
    wrap(
      '<path d="M4 2.2h5.3l3.2 3.2v8.4H4V2.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M9.3 2.2v3.2h3.2" stroke="currentColor" stroke-width="1.15"/><text x="8.2" y="11.4" text-anchor="middle" font-size="4.4" font-weight="700" font-family="system-ui,sans-serif" fill="currentColor">PDF</text>',
      '#f87171'
    ),
  word: () => badge('W', '#3b82f6', 7.0),
  excel: () => badge('X', '#22c55e', 7.0),
  ppt: () => badge('P', '#f97316', 7.0),
  tex: () =>
    wrap(
      '<path d="M11.6 3.4H4.6l4 4.6-4 4.6h7" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>',
      '#2dd4bf'
    ),
  book: () =>
    wrap(
      '<path d="M2.6 3.6c1.8 0 3.8.5 5.4 1.6 1.6-1.1 3.6-1.6 5.4-1.6v8.8c-1.8 0-3.8.5-5.4 1.6-1.6-1.1-3.6-1.6-5.4-1.6V3.6Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M8 5.2v8.8" stroke="currentColor" stroke-width="1.1"/>',
      '#a78bfa'
    ),

  // —— 媒体：图片、设计、视频、音频、3D、字体 ——
  image: () =>
    wrap(
      '<rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.8" stroke="currentColor" stroke-width="1.25"/><circle cx="5.7" cy="6.1" r="1.1" fill="currentColor"/><path d="m3.1 11.4 3.2-3.1 2.2 2 1.8-1.6 2.6 2.7" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>',
      '#c084fc'
    ),
  design: () =>
    wrap(
      '<path d="M10.8 2.8 13.2 5.2 6.2 12.2l-3.2.8.8-3.2 7-7Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="m9.4 4.2 2.4 2.4" stroke="currentColor" stroke-width="1.15"/>',
      '#f472b6'
    ),
  video: () =>
    wrap(
      '<rect x="2.2" y="3.2" width="11.6" height="9.6" rx="1.8" stroke="currentColor" stroke-width="1.25"/><path d="M6.8 6.1 10.4 8l-3.6 1.9V6.1Z" fill="currentColor"/>',
      '#fb7185'
    ),
  audio: () =>
    wrap(
      '<path d="M6.4 11.4V4.2l6.2-1.4v7.2" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/><circle cx="4.8" cy="11.6" r="1.6" stroke="currentColor" stroke-width="1.2"/><circle cx="11" cy="10.2" r="1.6" stroke="currentColor" stroke-width="1.2"/>',
      '#34d399'
    ),
  model3d: () =>
    wrap(
      '<path d="M8 2.2 13.2 5v6L8 13.8 2.8 11V5L8 2.2Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M2.8 5 8 8l5.2-3M8 8v5.8" stroke="currentColor" stroke-width="1.15"/>',
      '#38bdf8'
    ),
  font: () =>
    wrap(
      '<path d="M2.6 12.2 5.6 3.8l3 8.4M3.6 9.6h4M13.4 12.2V8.4a1.9 1.9 0 0 0-3.4-1.1M13.4 9.8h-2a1.2 1.2 0 1 0 0 2.4h2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>',
      '#e879f9'
    ),

  // —— 压缩包、可执行程序、二进制库 ——
  archive: () =>
    wrap(
      '<rect x="2.4" y="2.8" width="11.2" height="10.4" rx="1.6" stroke="currentColor" stroke-width="1.2"/><path d="M8 2.8v10.4M6.8 5.2h1.2M8 7.2h1.2M6.8 9.2h1.2M8 11.2h1.2" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>',
      '#f59e0b'
    ),
  executable: () =>
    wrap(
      '<rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.8" stroke="currentColor" stroke-width="1.2"/><path d="M2.4 5.8h11.2M5.8 8.2 7.8 9.8l-2 1.6M9 11.4h2.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>',
      '#38bdf8'
    ),
  binary: () =>
    wrap(
      '<rect x="2.2" y="2.6" width="11.6" height="10.8" rx="1.8" stroke="currentColor" stroke-width="1.2"/><text x="8" y="10.1" text-anchor="middle" font-size="5.6" font-weight="700" font-family="Consolas,monospace" fill="currentColor">01</text>',
      '#94a3b8'
    ),
};

// 扩展名 → 图标键（全小写）
const EXT_MAP = {
  // 前端框架 / Web
  svelte: 'svelte',
  vue: 'vue',
  astro: 'astro',
  tsx: 'reactTs',
  jsx: 'reactJs',
  ts: 'ts',
  mts: 'ts',
  cts: 'ts',
  js: 'js',
  mjs: 'js',
  cjs: 'js',
  html: 'html',
  htm: 'html',
  xhtml: 'html',
  ejs: 'html',
  hbs: 'html',
  handlebars: 'html',
  pug: 'html',
  jade: 'html',
  twig: 'html',
  njk: 'html',
  jinja: 'html',
  jinja2: 'html',
  j2: 'html',
  liquid: 'html',
  razor: 'html',
  cshtml: 'html',
  vbhtml: 'html',
  jsp: 'html',
  asp: 'html',
  aspx: 'html',
  mustache: 'html',
  xml: 'xml',
  xaml: 'xml',
  plist: 'xml',
  xsd: 'xml',
  xsl: 'xml',
  xslt: 'xml',
  rss: 'xml',
  atom: 'xml',
  kml: 'xml',
  gpx: 'xml',
  manifest: 'xml',
  css: 'css',
  pcss: 'css',
  postcss: 'css',
  scss: 'scss',
  sass: 'scss',
  less: 'scss',
  styl: 'scss',
  stylus: 'scss',
  svg: 'svg',
  wasm: 'wasm',
  wat: 'wasm',
  graphql: 'graphql',
  gql: 'graphql',
  prisma: 'prisma',

  // 系统与后端语言
  rs: 'rust',
  py: 'python',
  pyw: 'python',
  pyi: 'python',
  pyx: 'python',
  pxd: 'python',
  ipynb: 'jupyter',
  go: 'go',
  c: 'c',
  cpp: 'cpp',
  cc: 'cpp',
  cxx: 'cpp',
  'c++': 'cpp',
  cp: 'cpp',
  cu: 'cpp',
  cuh: 'cpp',
  h: 'header',
  hh: 'header',
  hpp: 'header',
  hxx: 'header',
  'h++': 'header',
  inl: 'header',
  cs: 'csharp',
  csx: 'csharp',
  java: 'java',
  class: 'java',
  jar: 'java',
  war: 'java',
  ear: 'java',
  kt: 'kotlin',
  kts: 'kotlin',
  swift: 'swift',
  m: 'objc',
  mm: 'objc',
  dart: 'dart',
  rb: 'ruby',
  erb: 'ruby',
  rake: 'ruby',
  gemspec: 'ruby',
  ru: 'ruby',
  php: 'php',
  phtml: 'php',
  php5: 'php',
  php7: 'php',
  lua: 'lua',
  luau: 'lua',
  zig: 'zig',
  zon: 'zig',
  nim: 'nim',
  nims: 'nim',
  nimble: 'nim',
  ex: 'elixir',
  exs: 'elixir',
  eex: 'elixir',
  heex: 'elixir',
  erl: 'elixir',
  hrl: 'elixir',
  hs: 'lambda',
  lhs: 'lambda',
  ml: 'lambda',
  mli: 'lambda',
  fs: 'lambda',
  fsi: 'lambda',
  fsx: 'lambda',
  scala: 'lambda',
  sc: 'lambda',
  sbt: 'lambda',
  clj: 'lambda',
  cljs: 'lambda',
  cljc: 'lambda',
  edn: 'lambda',
  lisp: 'lambda',
  lsp: 'lambda',
  el: 'lambda',
  scm: 'lambda',
  rkt: 'lambda',
  jl: 'julia',
  r: 'rLang',
  rmd: 'rLang',
  pl: 'perl',
  pm: 'perl',
  t: 'perl',
  sol: 'solidity',
  move: 'solidity',
  cairo: 'solidity',
  proto: 'proto',
  thrift: 'proto',
  fbs: 'proto',
  avsc: 'proto',
  idl: 'proto',
  glsl: 'shader',
  vert: 'shader',
  frag: 'shader',
  geom: 'shader',
  comp: 'shader',
  wgsl: 'shader',
  hlsl: 'shader',
  fx: 'shader',
  shader: 'shader',
  nix: 'nix',
  tf: 'terraform',
  tfvars: 'terraform',
  hcl: 'terraform',
  asm: 'chip',
  s: 'chip',
  nasm: 'chip',
  v: 'chip',
  sv: 'chip',
  vhd: 'chip',
  vhdl: 'chip',
  ino: 'chip',

  // 脚本、终端与构建
  sh: 'shell',
  bash: 'shell',
  zsh: 'shell',
  fish: 'shell',
  ksh: 'shell',
  csh: 'shell',
  tcsh: 'shell',
  awk: 'shell',
  sed: 'shell',
  ps1: 'powershell',
  psm1: 'powershell',
  psd1: 'powershell',
  bat: 'batch',
  cmd: 'batch',
  vbs: 'batch',
  wsf: 'batch',
  ahk: 'batch',
  cmake: 'build',
  gradle: 'build',
  groovy: 'build',
  bzl: 'build',
  bazel: 'build',
  ninja: 'build',
  mk: 'build',
  mak: 'build',
  make: 'build',
  nsi: 'build',
  nsh: 'build',
  iss: 'build',
  wix: 'build',
  wxs: 'build',
  sln: 'build',
  csproj: 'build',
  vbproj: 'build',
  fsproj: 'build',
  vcxproj: 'build',
  props: 'build',
  targets: 'build',
  pbxproj: 'build',
  podspec: 'build',
  dockerfile: 'docker',

  // 数据、配置、数据库、日志、密钥
  json: 'json',
  jsonc: 'json',
  json5: 'json',
  jsonl: 'json',
  ndjson: 'json',
  geojson: 'json',
  har: 'json',
  webmanifest: 'json',
  arb: 'json',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'toml',
  ini: 'config',
  cfg: 'config',
  conf: 'config',
  config: 'config',
  properties: 'config',
  reg: 'config',
  inf: 'config',
  desktop: 'config',
  service: 'config',
  socket: 'config',
  timer: 'config',
  rc: 'config',
  editorconfig: 'config',
  env: 'env',
  lock: 'lock',
  lockb: 'lock',
  sum: 'lock',
  sql: 'database',
  sqlite: 'database',
  sqlite3: 'database',
  db: 'database',
  db3: 'database',
  mdb: 'database',
  accdb: 'database',
  duckdb: 'database',
  parquet: 'database',
  arrow: 'database',
  psql: 'database',
  pgsql: 'database',
  mysql: 'database',
  csv: 'csv',
  tsv: 'csv',
  log: 'log',
  out: 'log',
  err: 'log',
  trace: 'log',
  diff: 'diff',
  patch: 'diff',
  pem: 'cert',
  crt: 'cert',
  cer: 'cert',
  der: 'cert',
  key: 'cert',
  pub: 'cert',
  p12: 'cert',
  pfx: 'cert',
  jks: 'cert',
  csr: 'cert',
  gpg: 'cert',
  asc: 'cert',

  // 文档、Office、电子书
  md: 'markdown',
  mdx: 'markdown',
  markdown: 'markdown',
  mdown: 'markdown',
  mkd: 'markdown',
  rst: 'markdown',
  adoc: 'markdown',
  asciidoc: 'markdown',
  org: 'markdown',
  txt: 'text',
  text: 'text',
  rtf: 'text',
  nfo: 'text',
  srt: 'text',
  vtt: 'text',
  ass: 'text',
  ssa: 'text',
  lrc: 'text',
  pdf: 'pdf',
  doc: 'word',
  docx: 'word',
  docm: 'word',
  dotx: 'word',
  odt: 'word',
  pages: 'word',
  wps: 'word',
  xls: 'excel',
  xlsx: 'excel',
  xlsm: 'excel',
  xlsb: 'excel',
  xltx: 'excel',
  ods: 'excel',
  numbers: 'excel',
  et: 'excel',
  ppt: 'ppt',
  pptx: 'ppt',
  pptm: 'ppt',
  potx: 'ppt',
  odp: 'ppt',
  keynote: 'ppt',
  dps: 'ppt',
  tex: 'tex',
  latex: 'tex',
  sty: 'tex',
  cls: 'tex',
  bib: 'tex',
  epub: 'book',
  mobi: 'book',
  azw: 'book',
  azw3: 'book',
  djvu: 'book',
  fb2: 'book',
  chm: 'book',

  // 图片、设计、音视频、3D、字体
  png: 'image',
  jpg: 'image',
  jpeg: 'image',
  jpe: 'image',
  jfif: 'image',
  webp: 'image',
  gif: 'image',
  bmp: 'image',
  ico: 'image',
  cur: 'image',
  tif: 'image',
  tiff: 'image',
  avif: 'image',
  heic: 'image',
  heif: 'image',
  tga: 'image',
  dds: 'image',
  raw: 'image',
  cr2: 'image',
  nef: 'image',
  dng: 'image',
  arw: 'image',
  exr: 'image',
  hdr: 'image',
  psd: 'design',
  psb: 'design',
  ai: 'design',
  eps: 'design',
  xd: 'design',
  fig: 'design',
  sketch: 'design',
  cdr: 'design',
  afdesign: 'design',
  afphoto: 'design',
  kra: 'design',
  xcf: 'design',
  mp4: 'video',
  m4v: 'video',
  mkv: 'video',
  mov: 'video',
  avi: 'video',
  webm: 'video',
  flv: 'video',
  wmv: 'video',
  mpg: 'video',
  mpeg: 'video',
  '3gp': 'video',
  ogv: 'video',
  rmvb: 'video',
  rm: 'video',
  vob: 'video',
  m3u8: 'video',
  mp3: 'audio',
  wav: 'audio',
  flac: 'audio',
  aac: 'audio',
  ogg: 'audio',
  oga: 'audio',
  opus: 'audio',
  m4a: 'audio',
  wma: 'audio',
  aiff: 'audio',
  aif: 'audio',
  alac: 'audio',
  amr: 'audio',
  mid: 'audio',
  midi: 'audio',
  glb: 'model3d',
  gltf: 'model3d',
  fbx: 'model3d',
  stl: 'model3d',
  ply: 'model3d',
  dae: 'model3d',
  blend: 'model3d',
  '3ds': 'model3d',
  step: 'model3d',
  stp: 'model3d',
  iges: 'model3d',
  igs: 'model3d',
  dwg: 'model3d',
  dxf: 'model3d',
  usdz: 'model3d',
  ttf: 'font',
  otf: 'font',
  woff: 'font',
  woff2: 'font',
  eot: 'font',
  fon: 'font',

  // 压缩包与安装包
  zip: 'archive',
  rar: 'archive',
  '7z': 'archive',
  tar: 'archive',
  gz: 'archive',
  tgz: 'archive',
  bz2: 'archive',
  tbz2: 'archive',
  xz: 'archive',
  txz: 'archive',
  zst: 'archive',
  lz4: 'archive',
  lzma: 'archive',
  cab: 'archive',
  nupkg: 'archive',
  whl: 'archive',
  egg: 'archive',
  crx: 'archive',
  vsix: 'archive',
  xpi: 'archive',

  // 可执行程序与二进制库
  exe: 'executable',
  msi: 'executable',
  msix: 'executable',
  appx: 'executable',
  dmg: 'executable',
  pkg: 'executable',
  deb: 'executable',
  rpm: 'executable',
  appimage: 'executable',
  apk: 'executable',
  aab: 'executable',
  ipa: 'executable',
  com: 'executable',
  scr: 'executable',
  lnk: 'executable',
  dll: 'binary',
  so: 'binary',
  dylib: 'binary',
  sys: 'binary',
  drv: 'binary',
  lib: 'binary',
  a: 'binary',
  o: 'binary',
  obj: 'binary',
  pdb: 'binary',
  pyc: 'binary',
  pyo: 'binary',
  bin: 'binary',
  dat: 'binary',
  iso: 'binary',
  img: 'binary',
  vhd2: 'binary',
  vhdx: 'binary',
};

// 按特殊文件名优先匹配（覆盖无后缀或需要专属品牌图标的工程文件）
function specialIconKey(lowerName) {
  if (!lowerName) return null;
  // Lockfiles 优先于 json/yaml（如 package-lock.json / pnpm-lock.yaml）
  if (
    lowerName === 'package-lock.json' ||
    lowerName === 'pnpm-lock.yaml' ||
    lowerName === 'yarn.lock' ||
    lowerName === 'cargo.lock' ||
    lowerName === 'composer.lock' ||
    lowerName === 'gemfile.lock' ||
    lowerName === 'poetry.lock' ||
    lowerName === 'uv.lock' ||
    lowerName === 'flake.lock' ||
    lowerName === 'go.sum'
  ) {
    return 'lock';
  }
  // Docker / Compose
  if (
    lowerName === 'dockerfile' ||
    lowerName.startsWith('dockerfile.') ||
    lowerName === 'containerfile' ||
    lowerName.startsWith('containerfile.') ||
    lowerName === '.dockerignore' ||
    /^((docker-)?compose)(\..+)?\.ya?ml$/.test(lowerName)
  ) {
    return 'docker';
  }
  // Git 系列
  if (
    lowerName === '.gitignore' ||
    lowerName === '.gitattributes' ||
    lowerName === '.gitmodules' ||
    lowerName === '.gitkeep' ||
    lowerName === '.gitconfig' ||
    lowerName === '.git-blame-ignore-revs'
  ) {
    return 'git';
  }
  // 环境变量
  if (lowerName === '.env' || lowerName.startsWith('.env.') || lowerName === '.envrc') {
    return 'env';
  }
  // 构建与工程脚本
  if (
    lowerName === 'makefile' ||
    lowerName === 'gnumakefile' ||
    lowerName === 'cmakelists.txt' ||
    lowerName === 'justfile' ||
    lowerName === 'rakefile' ||
    lowerName === 'jenkinsfile' ||
    lowerName === 'vagrantfile' ||
    lowerName === 'procfile' ||
    lowerName === 'brewfile' ||
    lowerName === 'caddyfile' ||
    lowerName === 'gemfile' ||
    lowerName === 'podfile' ||
    lowerName === 'fastfile' ||
    lowerName === 'meson.build' ||
    lowerName === 'build' ||
    lowerName === 'build.bazel' ||
    lowerName === 'workspace' ||
    lowerName.startsWith('taskfile.')
  ) {
    return 'build';
  }
  // 常见语言专属清单
  if (lowerName === 'cargo.toml') return 'rust';
  if (lowerName === 'package.json' || lowerName === '.npmrc' || lowerName === '.npmignore') return 'npm';
  if (/^tsconfig(\..+)?\.json$/.test(lowerName)) return 'ts';
  if (/^jsconfig(\..+)?\.json$/.test(lowerName)) return 'js';
  if (lowerName === 'go.mod' || lowerName === 'go.work') return 'go';
  if (lowerName === 'pyproject.toml' || lowerName === 'requirements.txt' || lowerName === 'pipfile') {
    return 'python';
  }
  // 协议 / 说明
  if (/^(license|licence|copying|notice)(\.[a-z0-9]+)?$/.test(lowerName)) return 'cert';
  if (/^readme(\.[a-z0-9]+)?$/.test(lowerName)) return 'readme';
  // 点配置（.editorconfig / .prettierrc / .eslintrc / .babelrc / .nvmrc 等）
  if (
    lowerName === '.bashrc' ||
    lowerName === '.bash_profile' ||
    lowerName === '.zshrc' ||
    lowerName === '.zprofile' ||
    lowerName === '.profile' ||
    lowerName === '.shrc'
  ) {
    return 'shell';
  }
  if (
    lowerName === '.editorconfig' ||
    lowerName === '.nvmrc' ||
    lowerName === '.node-version' ||
    lowerName === '.python-version' ||
    lowerName === '.browserslistrc' ||
    lowerName === '.prettierrc' ||
    lowerName === '.prettierignore' ||
    lowerName === '.eslintrc' ||
    lowerName === '.eslintignore' ||
    lowerName === '.stylelintrc' ||
    lowerName === '.babelrc' ||
    lowerName === '.htaccess' ||
    lowerName === '.htpasswd'
  ) {
    return 'config';
  }
  // 复合后缀
  if (lowerName.endsWith('.d.ts') || lowerName.endsWith('.d.mts') || lowerName.endsWith('.d.cts')) {
    return 'dts';
  }
  if (lowerName.endsWith('.tar.gz') || lowerName.endsWith('.tar.bz2') || lowerName.endsWith('.tar.xz') || lowerName.endsWith('.tar.zst')) {
    return 'archive';
  }
  return null;
}

/// 按文件路径/文件名返回精致的 16×16 文件类型图标 SVG；未匹配时返回 null（由调用方回退通用文件图标）。
export function fileTypeIconSvg(filePath) {
  const name = baseNameOf(filePath).toLowerCase();
  if (!name) return null;
  const special = specialIconKey(name);
  if (special && ICONS[special]) return ICONS[special]();
  const dot = name.lastIndexOf('.');
  if (dot <= 0 || dot === name.length - 1) return null;
  const ext = name.slice(dot + 1);
  const key = EXT_MAP[ext];
  return key && ICONS[key] ? ICONS[key]() : null;
}

/// 已覆盖的扩展名清单（便于测试和检查）
export const SUPPORTED_FILE_EXTENSIONS = Object.freeze(Object.keys(EXT_MAP));
