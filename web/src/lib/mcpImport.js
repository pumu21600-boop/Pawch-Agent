// MCP JSON 一键导入解析器（兼容 Claude Desktop / Cursor / Windsurf / VS Code 常见格式）。

function toStringRecord(obj) {
  if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return {};
  const out = {};
  for (const [k, v] of Object.entries(obj)) {
    const key = String(k || '').trim();
    if (!key) continue;
    out[key] = v === null || v === undefined ? '' : String(v);
  }
  return out;
}

function normalizeServer(name, raw, existingSet) {
  const cleanName = String(name || '').trim();
  if (!cleanName) return { error: '缺少服务名称' };
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { error: `「${cleanName}」配置必须是 JSON 对象` };
  }
  const url = String(raw.url || raw.serverUrl || raw.httpUrl || '').trim();
  const command = String(raw.command || '').trim();
  const rawType = String(raw.transport || raw.type || '').trim().toLowerCase();
  const isRemote = !!url || rawType === 'http' || rawType === 'sse' || rawType === 'streamable-http' || rawType === 'streamablehttp';

  if (isRemote) {
    if (!url) return { error: `「${cleanName}」缺少连接地址 url` };
    const transport = rawType === 'sse' ? 'sse' : 'http';
    const oauth =
      raw.oauth && typeof raw.oauth === 'object' && raw.oauth.type && raw.oauth.type !== 'none'
        ? {
            type: String(raw.oauth.type),
            client_id: String(raw.oauth.client_id || ''),
            client_secret: String(raw.oauth.client_secret || ''),
            scope: String(raw.oauth.scope || ''),
          }
        : null;
    return {
      server: {
        name: cleanName,
        transport,
        url,
        headers: toStringRecord(raw.headers),
        command: '',
        args: [],
        env: {},
        oauth,
        enabled: raw.enabled !== false && raw.disabled !== true,
      },
      exists: existingSet.has(cleanName),
    };
  }

  if (!command) {
    return { error: `「${cleanName}」缺少 command 或 url` };
  }
  const args = Array.isArray(raw.args)
    ? raw.args.map((a) => String(a))
    : typeof raw.args === 'string' && raw.args.trim()
      ? raw.args.trim().split(/\s+/)
      : [];
  return {
    server: {
      name: cleanName,
      transport: 'stdio',
      command,
      args,
      env: toStringRecord(raw.env),
      url: '',
      headers: {},
      oauth: null,
      enabled: raw.enabled !== false && raw.disabled !== true,
    },
    exists: existingSet.has(cleanName),
  };
}

/**
 * 解析粘贴的 MCP JSON 配置文本。
 * 支持：
 * 1) { "mcpServers": { "<name>": { ... } } }
 * 2) { "servers": { "<name>": { ... } } }
 * 3) { "<name>": { "command": ... } }
 * 4) { "name": "<name>", "command": ... } 或 [ { "name": ... } ]
 */
// 轻量剥离 JSONC 注释（双斜杠行注释与块注释）及尾逗号，不破坏字符串字面量内部内容。
function stripJsonc(input) {
  let out = '';
  let inStr = false;
  let escaped = false;
  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    const next = input[i + 1];
    if (inStr) {
      out += ch;
      if (escaped) {
        escaped = false;
      } else if (ch === '\\') {
        escaped = true;
      } else if (ch === '"') {
        inStr = false;
      }
      continue;
    }
    if (ch === '"') {
      inStr = true;
      out += ch;
      continue;
    }
    if (ch === '/' && next === '/') {
      while (i < input.length && input[i] !== '\n') i++;
      if (i < input.length) out += '\n';
      continue;
    }
    if (ch === '/' && next === '*') {
      i += 2;
      while (i < input.length && !(input[i] === '*' && input[i + 1] === '/')) i++;
      i++;
      continue;
    }
    out += ch;
  }
  return out.replace(/,\s*([}\]])/g, '$1');
}

export function parseMcpImportJson(text, existingNames = []) {
  const trimmed = String(text || '').trim();
  if (!trimmed) {
    return { servers: [], errors: [], empty: true };
  }
  let parsed;
  try {
    parsed = JSON.parse(stripJsonc(trimmed));
  } catch (e) {
    return { servers: [], errors: [`JSON 格式有误：${e.message}`], empty: false };
  }
  if (!parsed || typeof parsed !== 'object') {
    return { servers: [], errors: ['根节点必须是 JSON 对象或数组'], empty: false };
  }

  const existingSet = new Set((existingNames || []).map((n) => String(n)));
  const entries = [];

  if (Array.isArray(parsed)) {
    for (const item of parsed) {
      entries.push([item?.name || '', item]);
    }
  } else if (parsed.mcpServers && typeof parsed.mcpServers === 'object' && !Array.isArray(parsed.mcpServers)) {
    for (const [k, v] of Object.entries(parsed.mcpServers)) {
      entries.push([k, v]);
    }
  } else if (parsed.servers && typeof parsed.servers === 'object' && !Array.isArray(parsed.servers)) {
    for (const [k, v] of Object.entries(parsed.servers)) {
      entries.push([k, v]);
    }
  } else if (
    typeof parsed.name === 'string' &&
    (typeof parsed.command === 'string' ||
      typeof parsed.url === 'string' ||
      typeof parsed.serverUrl === 'string' ||
      typeof parsed.httpUrl === 'string')
  ) {
    entries.push([parsed.name, parsed]);
  } else {
    for (const [k, v] of Object.entries(parsed)) {
      entries.push([k, v]);
    }
  }

  if (!entries.length) {
    return { servers: [], errors: ['未在 JSON 中找到任何 MCP 服务配置'], empty: false };
  }

  const servers = [];
  const errors = [];
  const seen = new Set();
  for (const [name, raw] of entries) {
    const res = normalizeServer(name, raw, existingSet);
    if (res.error) {
      errors.push(res.error);
      continue;
    }
    if (seen.has(res.server.name)) {
      errors.push(`存在重复服务名「${res.server.name}」`);
      continue;
    }
    seen.add(res.server.name);
    servers.push(res);
  }
  return { servers, errors, empty: false };
}
