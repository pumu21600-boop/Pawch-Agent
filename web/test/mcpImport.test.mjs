import test from 'node:test';
import assert from 'node:assert/strict';
import { parseMcpImportJson } from '../src/lib/mcpImport.js';

test('parseMcpImportJson parses standard mcpServers stdio + http/sse', () => {
  const json = JSON.stringify({
    mcpServers: {
      memory: {
        command: 'npx',
        args: ['-y', '@modelcontextprotocol/server-memory'],
        env: { MEMORY_PATH: 'D:\\mem.json' },
      },
      docs: {
        type: 'sse',
        url: 'https://example.com/sse',
        headers: { Authorization: 'Bearer abc' },
      },
    },
  });
  const res = parseMcpImportJson(json, ['memory']);
  assert.equal(res.errors.length, 0);
  assert.equal(res.servers.length, 2);

  const mem = res.servers[0];
  assert.equal(mem.exists, true);
  assert.equal(mem.server.name, 'memory');
  assert.equal(mem.server.transport, 'stdio');
  assert.deepEqual(mem.server.args, ['-y', '@modelcontextprotocol/server-memory']);
  assert.deepEqual(mem.server.env, { MEMORY_PATH: 'D:\\mem.json' });

  const docs = res.servers[1];
  assert.equal(docs.exists, false);
  assert.equal(docs.server.transport, 'sse');
  assert.equal(docs.server.url, 'https://example.com/sse');
  assert.deepEqual(docs.server.headers, { Authorization: 'Bearer abc' });
});

test('parseMcpImportJson supports bare map and single named object', () => {
  const bare = parseMcpImportJson('{"fs":{"command":"npx","args":["-y","fs-mcp"]}}');
  assert.equal(bare.errors.length, 0);
  assert.equal(bare.servers.length, 1);
  assert.equal(bare.servers[0].server.name, 'fs');

  const single = parseMcpImportJson('{"name":"remote-api","url":"https://mcp.example.com"}');
  assert.equal(single.errors.length, 0);
  assert.equal(single.servers.length, 1);
  assert.equal(single.servers[0].server.transport, 'http');
});

test('parseMcpImportJson reports invalid json and missing command/url', () => {
  const bad = parseMcpImportJson('{broken');
  assert.equal(bad.servers.length, 0);
  assert.equal(bad.errors.length, 1);

  const missing = parseMcpImportJson('{"mcpServers":{"bad":{}}}');
  assert.equal(missing.servers.length, 0);
  assert.match(missing.errors[0], /缺少 command 或 url/);
});

test('parseMcpImportJson supports single httpUrl object and JSONC comments/trailing commas', () => {
  const singleHttp = parseMcpImportJson('{"name":"ctx","httpUrl":"https://mcp.example.com/mcp"}');
  assert.equal(singleHttp.errors.length, 0);
  assert.equal(singleHttp.servers.length, 1);
  assert.equal(singleHttp.servers[0].server.url, 'https://mcp.example.com/mcp');

  const jsonc = `{
    // 注释不应影响 URL 里的 //
    "mcpServers": {
      "demo": {
        "url": "https://demo.example.com/mcp", /* 块注释 */
      },
    },
  }`;
  const res = parseMcpImportJson(jsonc);
  assert.equal(res.errors.length, 0);
  assert.equal(res.servers.length, 1);
  assert.equal(res.servers[0].server.url, 'https://demo.example.com/mcp');
});
