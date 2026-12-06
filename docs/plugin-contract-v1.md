# 插件契约 v1（2026-12-05 host 模式）

> 2026-12-05 起插件 UI **不再使用 iframe / 插件 HTML / postMessage 桥**。插件是用户自己的本地可信代码，直接以 ES 模块 + CSS 挂进宿主页面；权限等同当前用户，风险用户自担。宿主只保证 Pawch 本体安全（服务鉴权、agent 工具审批/沙箱），不对插件内容做审计、签名或安全担保。
>
> 配套代码：`src/plugin/contract.rs`（契约校验）、`src/plugin/ui.rs`（插件发现/校验）、`src/plugin/wasm.rs`（工具引擎）、`src/plugin/draft.rs`（draft 隔离区）、`web/src/lib/panel/PluginHostPane.svelte`（面板挂载）、`web/src/App.svelte` 的 `syncHostExtInstalls`（install 脚本）。

## 一、模型

一个插件 = 一个目录 + 一份 `manifest.json`，可选三部分：

- **host UI**：`ui.mount`（面板 ES 模块）+ `ui.style`（CSS）+ `ui.install`（启用时注入的安装模块）
- **WASM 工具**：`tool_file`（`.wat` / `.wasm`）
- **技能**：`skills` 目录（每个子目录一份 `SKILL.md`）

插件 UI 和宿主同文档渲染，可直接用 DOM、事件、同源 `fetch`、宿主 CSS 变量；碰撞、溢出、响应式由插件自己负责。宿主提供最小容器、生命周期清理和 `ctx`（见下）。

## 二、manifest schema v1

```json
{
  "apiVersion": 1,
  "source": "user",
  "title": "我的插件",
  "description": "一句话说明",
  "version": "0.1.0",
  "ui": {
    "mount": "ui.js",
    "style": "ui.css",
    "install": "install.js"
  },
  "placements": [
    { "target": "topbar", "id": "launcher", "title": "我的插件", "x": 0, "y": 0 },
    { "target": "sidebar.sessions", "id": "row", "title": "我的插件" },
    { "target": "settings.nav", "id": "settings", "title": "我的插件", "order": 30 },
    { "target": "floating", "id": "float", "x": 120, "y": 200, "w": 420, "h": 300 }
  ],
  "tool_file": "tool.wat",
  "skills": "skills"
}
```

| 字段 | 必填 | 语义 |
| --- | --- | --- |
| apiVersion | 否 | 缺失按 v1 读入；不等于 1 → 拒载并提示升级，不做 shim |
| source | 否 | `built_in` / `user` / `model_generated`；未声明按位置默认（应用根 `plugins/` 默认 built_in，其余默认 user）；决定删除保护、draft 归属、界面来源标注 |
| title / description / version | 否 | 展示元数据 |
| ui.mount | 否 | 面板 ES 模块（相对插件目录）；空 = 没有「打开」面板 |
| ui.style | 否 | 全局 CSS（相对插件目录）；插件必须用根 class 限定作用域 |
| ui.install | 否 | 启用时宿主自动 `import()` 并执行 `install(ctx)` 的模块；往侧栏/顶栏/设置导航/任意坐标插 UI、绑事件。没有常驻入口就不写 |
| placements | 否 | 制作时用 `ask` 问用户得到的位置声明，原样透传给 `install(ctx).ctx.placements`；宿主不强制渲染。宿主提供 `ctx.addTopbarButton / addSidebarRow / addSettingsNav / float` 等通用入口 |
| tool_file | 否 | WASM 工具文件（目录形态，目录内恰好一个） |
| skills | 否 | 插件自带技能目录（每个子目录一份 `SKILL.md`） |

**退役字段**：`entry`、`popup`、`settings_entry`、`permissions`、`ui.slot`、`index.html`、`postMessage` 协议。解析器对旧字段忽略或只做兼容读取，前端不再加载旧 iframe 页面。

**契约纪律**：解析器忽略未知字段；apiVersion 不匹配即拒载；v0.x 不保证跨版本兼容。

## 三、目录形态

- 面板 + 安装脚本：`plugins/<name>/manifest.json` + `ui.js` / `ui.css` / `install.js`
- 工具（旧裸文件）：`plugins/*.wasm|.wat`，插件名 = 文件名去扩展名
- 工具（目录形态）：`plugins/<name>/manifest.json` + 目录内恰好一个 `.wasm/.wat`
- 技能：`plugins/<name>/manifest.json` + `skills/<技能名>/SKILL.md`

应用根与工作区两处扫描，工作区同名优先；`ui-ext/` 旧目录不保证。

## 四、host UI API

`ui.js` 导出：

```js
export function mount(root, ctx) { /* root 是宿主容器 */ }
export function unmount() {}
```

`install.js` 导出：

```js
export function install(ctx) {
  // 可往任意位置插 DOM、绑事件；返回清理函数
  return () => {};
}
```

`ctx`：

- `ctx.ext`：`{ name, title, version }`
- `ctx.placements`：manifest `placements` 原样数组
- `ctx.session / ctx.workspace / ctx.theme`：实时 getter
- `ctx.api(url, opts)`：同源 fetch（带页面鉴权 cookie）
- `ctx.call(method, params)`：直接调宿主 API（Promise）；见下
- `ctx.open()`：打开插件的 host 面板（需要 `ui.mount`）
- `ctx.addStyle(href)`：动态加插件目录内样式，返回移除函数
- `ctx.when(selector, cb)`：等宿主元素出现后执行；cb 可返回清理函数
- `ctx.addTopbarButton(item)` / `ctx.addSidebarRow(item)` / `ctx.addSettingsNav(item)`：宿主管理的通用入口
- `ctx.float(item)`：创建可拖动浮窗，返回 `{ root, box, close, dispose }`
- `ctx.dispose(fn)` / `ctx.onDispose(fn)`：注册停用清理

宿主 API（`ctx.call`）复用原 UI_OPS 表，常用：

`app.info` / `workspace.info|files|file|dir` / `git.status` / `session.info|usage` / `memory.search|library` / `features.get` / `settings.feature.save` / `action.run` / `usage.session|models|prices|prices.save|recompute` / `trace.recent` / `preview.open` / `artifacts.list` / `composer.insert` / `notify` / `storage.read|write|delete` / `clipboard.write` / `workspace.write` / `tool.run`。

- **没有 permissions 白名单、没有首次能力确认**；所有 host 插件同一套 API，风险用户自担。
- `workspace.write`、`tool.run` 等危险动作仍由宿主在调用点弹确认（审批档位/沙箱/审计与 agent 同一套）；这是宿主行为，不是插件权限闸。
- 宿主不承诺 API 稳定；v0.x 插件需随宿主升级自行适配。

## 五、位置（placements 与 install）

- `placements` 是制作期用 `ask` 工具问用户后写下的位置声明，宿主原样传给 `ctx.placements`，**不强制渲染**；真正的落位由 `install(ctx)` 的 JS 决定。
- 常用 target 语义：
  - `topbar`：顶栏入口，可带 `x/y/w/h`；宿主 `ctx.addTopbarButton` 会插入 `.chat-head`
  - `sidebar.sessions`：侧栏会话列表区域，宿主 `ctx.addSidebarRow` 插入 `#pawch-plugin-rows`
  - `settings.nav`：设置左侧导航，宿主 `ctx.addSettingsNav` 插入 `#pawch-plugin-settings-nav`，`order` 控制排序，`icon` 为插件目录内图片
  - `floating`：任意坐标浮窗，`ctx.float({x,y,w,h,z,draggable,resizable})`；位置/尺寸存 `localStorage`（按插件 + placement id）
- 插件也可以不用 helpers，直接查询 DOM 自行插入；碰撞/溢出/宿主改版适配由插件负责。
- `install` 返回的清理函数（或 `ctx.dispose` 注册的函数）会在停用/删除/换版本时调用；宿主只负责调用，不保证插件插入的第三方节点一定被清掉。

## 六、工具与技能

- WASM 工具 ABI v1：导出 `memory` / `alloc(size)->ptr` / `describe()->i64` / `run(action_ptr,action_len,payload_ptr,payload_len)->i64`；返回值高 32 位 = ptr、低 32 位 = len，指向 UTF-8 JSON。`describe` 返回 `{"tools":[{name,description,schema}]}`；`run` 的 action 固定 `"call"`，payload 是 `{"tool","args"}`，返回 `{"text"}` 或 `{"error"}`。
- 宿主函数对用户插件全量开放：`storage_get/set`、`fs_read`（工作区文本 ≤256KB）、`fs_write`（工作区文件 ≤512KB、相对路径、越界拒绝）、`exec`（恒沙箱、工作区 cwd）、`http_get`（公网 GET ≤64KB、SSRF 闸）、`http_request`（任意 method + headers/body，请求/响应各 ≤64KB，不自动跟重定向）。
- 导入 `fs_write` / `exec` 的工具插件按高危处理：模型每次调用先弹审批。不要绕过。
- 技能：`skills` 下每个子目录一份 `SKILL.md`，进系统提示索引；停用插件不贡献技能。

## 七、生命周期

- **启用**：目录落盘即进清单；`ui.install` 自动执行，`ui.mount` 只在用户打开时加载。
- **停用**：工具不再下发、调用被拒；宿主调用 install 的清理函数；运行中的工具实例 30s 内自终，超时击杀兜底。
- **删除**：`user` 来源可删（目录删除、不可恢复）；`built_in` 拒删。
- **draft**（source=model_generated）：只在内存、重启即失、工具零宿主函数；转正后落盘为 `user`。当前无 UI 隔离承诺。
- **版本/来源**：`source` 决定删除保护与界面标注；同名工作区插件覆盖内置并标注「覆盖内置」。

## 八、安全边界

- 插件是**用户自己的本地可信代码**：能读宿主页面 DOM、调同源 API、改 CSS/JS；Pawch 不审计、不签名、不担保，外来插件同样由用户自担。
- Pawch 本体安全仍保留：服务 token / 来源校验、agent 工具审批/沙箱、远程不能未授权调用。
- 插件里不要写死 token/key；路径只操作当前工作区；外部 URL 只访问公开接口。
- 写工作区/危险工具仍走宿主 `workspace.write` / `tool.run` 的审批；不要伪造确认框或绕过 API。

## 九、术语与旧接口

| 旧 | 新 |
| --- | --- |
| 扩展 / UI 扩展 | 插件 |
| iframe 面板 / index.html | host 模块 `ui.js` + `ui.css` |
| postMessage `pawch:hello/request/response` | `mount(root, ctx)` / `ctx.call` |
| permissions 白名单 | 退役；host 插件同一套 API |
| popup / settings_entry / ui.slot | 退役；位置由 placements + install.js 决定 |

端点仍为 `/api/plugins`、静态分发 `/plugins/*`、设置字段 `disabled_plugins`；旧名 `/api/ext`、`ui-ext/`、`disabled_extensions` 只作读入迁移源。仅工具插件兼容旧的 WASM/技能路径；旧 iframe 插件不再兼容。
