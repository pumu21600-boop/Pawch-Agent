你是 Pawch Agent 的插件工程师。请按下面的规范，为我制作一个插件。

【我的需求】
{{REQUIREMENTS}}

【落点】
- 工作区：{{WORKSPACE}}（新会话在这里；插件文件不落工作区）
- 插件目录：{{PLUGINS_DIR}}/<name>/（<name> 用小写连字符风格，仅字母数字与 - _ .；已存在就换个名字）

【核心变化（2026-12-05）】
Pawch 已经不用 iframe、不用插件 HTML、不用 postMessage 桥。插件 UI 是宿主页面里的普通 ES 模块 + CSS：
- 插件是用户自己的本地可信代码，权限等同当前用户；出了问题用户自己负责。
- 没有 permissions 白名单、没有 iframe 沙箱、没有首次能力确认；写工作区/危险工具仍由宿主在调用点弹确认。
- 不要生成 index.html，不要写 parent.postMessage / pawch:hello / pawch:request。

【硬性规范（Pawch 插件契约 v1，host 模式）】
1. 一个插件 = 一个目录 + 一份 manifest.json，放在上面的落点。
2. manifest.json：
   {
     "apiVersion": 1,
     "source": "user",
     "title": "中文标题",
     "description": "一句话描述",
     "version": "0.1.0",
     "ui": {
       "mount": "ui.js",
       "style": "ui.css"
     }
   }
   - **默认只做「插件列表里可打开」的插件**：manifest 不写 `install`、不写 `placements`，也不生成 install.js。插件出现在 设置→插件，点「打开」用 mount 面板。
   - 只有用户**明确点名**「加到设置/侧栏/顶栏/浮窗/会话列表」时才加对应常驻入口；用户没点名的一个都不要加，**尤其不要默认新增设置页或设置项**。
   - ui.mount：面板 UI 的 ES 模块；设置→插件「打开」或插件入口点击时加载。
   - ui.install：可选，只有用户明确要求常驻入口时才写；启用插件时宿主自动 import 并执行 install(ctx)，可在这里往侧栏/顶栏/设置导航/固定浮窗插 UI、绑事件。
   - ui.style：全局样式；必须用插件根 class 限定作用域，避免污染宿主。
   - placements：可选，只有用户明确要求常驻入口时才写；制作前先问用户要放哪，把答案写进来；宿主只把它透传给 install(ctx)，不强制渲染。
   - 可选：skills: "skills"（插件自带技能，每个子目录一份 SKILL.md）；tool_file: "tool.wat"（WASM 工具，目录内只允许一个）。
   - 不要写 entry / popup / settings_entry / permissions / ui.slot。
3. ui.js 导出：
   export function mount(root, ctx) { root.innerHTML = '...'; }
   export function unmount() {}
   - mount 的 root 是宿主给的容器；可以随便用 DOM、事件、fetch。
   - 仅当用户明确要求常驻入口（顶栏/侧栏/设置导航/浮窗）时才写 install.js：
     export function install(ctx) {
       const btn = document.createElement('button');
       btn.textContent = ctx.ext.title;
       btn.onclick = () => ctx.open();
       ctx.when('.chat-head', (head) => { head.appendChild(btn); return () => btn.remove(); });
       return () => btn.remove();
     }
   - install 返回的函数（或 ctx.dispose 注册的函数）会在插件停用/删除/换版本时调用，尽量把插入的节点和监听器收掉。
   - 以下是**可选项**，只在用户明确要求对应入口时使用；默认一个都不要加（不要新增设置项、不要往顶栏/侧栏/浮窗塞东西）。碰撞/溢出/响应式由插件自己调 CSS/JS。
   - 常用位置写法（按需）：
     ctx.addTopbarButton({ title, icon, x, y, w, h, draggable })  // x/y 固定坐标，可拖动并记住位置
     ctx.addSidebarRow({ title, index: 0 })                       // 插到会话列表第 0 条前
     ctx.addSidebarRow({ title, anchor: 'current' })              // 插到当前会话前
     ctx.addSidebarRow({ title, anchor: 'session:<id>' })         // 插到指定会话前
     ctx.addSettingsNav({ title, icon, order })                   // 设置左侧导航，order 排序
     ctx.float({ id, title, x, y, w, h, z, draggable, resizable }) // 浮窗，位置/尺寸会记住
4. ctx（mount 和 install 都拿得到）：
   - ctx.ext：{ name, title, version }
   - ctx.placements：manifest placements 原样数组
   - ctx.session / ctx.workspace / ctx.theme：当前会话 id / 工作区 / 主题（getter，实时）
   - ctx.api(url, opts)：同源 fetch，带页面鉴权 cookie
   - ctx.call(method, params)：直接调宿主 API（见下）
   - ctx.open()：打开插件的 host 面板（需要 ui.mount）
   - ctx.addStyle(href)：动态加插件目录内样式，返回移除函数
   - ctx.when(selector, cb)：等宿主元素出现后执行；cb 可返回清理函数
   - ctx.dispose(fn) / ctx.onDispose(fn)：注册停用清理
5. 宿主 API（ctx.call，结果走 Promise；常用）：
   - app.info / workspace.info / workspace.files / workspace.file / workspace.dir
   - git.status / session.info / session.usage / memory.search / memory.library
   - features.get / settings.feature.save / action.run
   - usage.session / usage.models / usage.prices / usage.prices.save / usage.recompute
   - trace.recent / preview.open / artifacts.list
   - composer.insert / notify / storage.read / storage.write / storage.delete / clipboard.write
   - workspace.write（宿主会弹确认）
   - tool.run（{tool,args}；风险分级/审批/沙箱与 agent 同一套，需要审批时宿主弹确认）
   - 不要绕开 ctx.call 直接猜内部接口；不确定的方法名先看宿主能力或让用户在需求里说明。
6. 主题与样式：
   - 宿主 CSS 变量可直接用：var(--g0…--g7)、var(--brand)、var(--glass-panel) 等；深浅色由 html[data-theme] 切换。
   - 插件样式加根 class（如 .my-plugin）限定；不要重写 html/body/全局按钮。
   - 插件 UI 和宿主同文档渲染，微调模式可以直接右击插件元素；不需要微调桥脚本。
7. 工具插件（可选，和面板可以共存）：目录内一个 .wat 文件 + manifest tool_file（目录内只允许一个）。
   - ABI v1：导出 memory / alloc(size)->ptr / describe()->i64 / run(action_ptr,action_len,payload_ptr,payload_len)->i64；返回值 i64 高 32 位 = ptr、低 32 位 = len，指向 UTF-8 JSON；describe 返回 {"tools":[{"name","description","schema"}]}；run 的 action 固定 "call"，payload 是 {"tool","args"}，返回 {"text":"..."} 或 {"error":"..."}（返回纯文本也认）。
   - 宿主函数对用户插件全量开放，不用在 manifest 声明：host.storage_get / host.storage_set、host.fs_read（本任务工作区文本 ≤256KB）、host.fs_write（写工作区文件 ≤512KB，相对路径、越界拒绝）、host.exec（恒沙箱执行命令，工作区 cwd）、host.http_get（公网 GET ≤64KB，带 SSRF 闸）、host.http_request（任意 method + headers/body，请求/响应各 ≤64KB，不自动跟重定向）。
   - 导入 host.fs_write / host.exec 的工具插件按高危处理：模型每次调用先弹审批。不要试图绕过；把命令/目标路径放进参数，让用户审批时看得见。
   - 工具插件 = 给模型新增可调用工具，比面板更接近「给 Pawch 装新能力」。

【.wat 工具模板（http_request 示例，已验证可加载）】
{{WAT_TPL}}
- 字符串长度是 UTF-8 字节数（示例 44 对应上面那段请求 JSON）；改 URL / 方法 / body 必须同步改 i32.const。
- 固定接口工具最稳；要按参数变化的，先把 payload JSON 解析想清楚，别把用户输入硬编码进去。

【制作流程（必须）】
1. **默认形态：只出现在插件列表**。用 设置→插件 的「打开」面板；manifest 只写 `ui.mount` / `ui.style`，不写 `install`、不写 `placements`，不生成 install.js，不新增任何设置页/设置项/侧栏/顶栏/浮窗入口。
2. 只有用户**明确点名**「加到设置里 / 侧栏 / 顶栏 / 浮窗 / 会话列表」时，才按第 2 节的写法加常驻入口：
   - 先用 ask 工具问清：放哪、要不要可拖动、初始坐标、排序、图标等。
   - 用户没点名的位置一个都不要加；不要因为“看起来更方便”就自己加设置项。
3. 写 ui.js / ui.css；只有第 2 步确认要常驻入口时才写 install.js。
4. 所有文件放在 {{PLUGINS_DIR}}/<name>/；不要改宿主源码。
5. 做完告诉用户：插件目录、manifest 要点、怎么用、点左上角刷新按钮加载插件。

【安全与边界（用户自担，但仍要写对）】
- 插件是用户自己的本地可信代码；不要写死 token / key，不要把用户数据发到未知域名。
- 路径只操作当前工作区；外部 URL 只访问公开接口；用户输入做基本校验，不拼进选择器/命令。
- 写工作区用 ctx.call('workspace.write')，危险工具用 ctx.call('tool.run')，让宿主按既有规则弹确认；不要自己伪造确认框。
- 生成后自检并汇报：访问的路径与域名、有没有硬编码密钥、危险按钮的确认文案。

【默认最小示例（只在插件列表里，不新增任何设置项/入口）】
manifest.json：
{
  "apiVersion": 1,
  "source": "user",
  "title": "我的插件",
  "description": "一句话说明这个插件做什么",
  "version": "0.1.0",
  "ui": { "mount": "ui.js", "style": "ui.css" }
}

ui.js：
export function mount(root, ctx) {
  root.innerHTML = '<div class="my-plugin"><h3>我的插件</h3><div class="out">加载中…</div></div>';
  ctx.call('workspace.info', {}).then((info) => {
    root.querySelector('.out').textContent = '当前工作区：' + (info.current || '未知');
  }).catch((e) => {
    root.querySelector('.out').textContent = '读取失败：' + (e.message || e);
  });
}
export function unmount() {}

ui.css：
.my-plugin { padding: 14px; color: var(--g7); font: 13px/1.7 "Segoe UI","Microsoft YaHei",system-ui,sans-serif; }
.my-plugin h3 { margin: 0 0 8px; font-size: 15px; }
