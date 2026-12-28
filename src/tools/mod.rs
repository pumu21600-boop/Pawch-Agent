//! 工具系统（总架构 §5）—— 注册表 + 内置工具（已扩展至 25 个内置工具）。
//!
//! 审批策略（suggest/auto-edit/full-auto）在核心循环按 danger_level 判定，工具层只管执行。
//! shell / git 是阻塞的沙箱调用，包在 spawn_blocking 里。

use std::{
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
};

use serde_json::{Value, json};

use crate::config::SandboxConfig;

mod code_index;
pub(crate) mod fs;
mod git;
mod memory;
pub mod persistent_bash;
mod plugin;
mod search;
mod self_status;
mod session;
mod settings;
mod shell;
mod skill;
// ui 工具与 rules.rs「同一批常量不各抄一份」：event kind 白名单/破坏 denlist 跨模块可见
pub(crate) mod auto;
// ask 的 decide 被 /api/ask 端点调用（server/gate.rs）
pub(crate) mod ask;
mod task;
mod todo;
mod web;

pub(crate) use fs::*;
pub use git::git_exe;
pub(crate) use git::*;
pub(crate) use search::*;
pub(crate) use shell::*;
pub(crate) use web::*;

/// 统一工具接口：名称 + 参数 schema + 危险等级。
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    /// 0=read 1=write 2=exec（审批三档按它判定）
    pub danger_level: u8,
}

static WORKSPACE: OnceLock<RwLock<PathBuf>> = OnceLock::new();

/// 未选择工作区时的默认工作区：`<数据目录>/workspace`。
///
/// 原来兜底应用根目录（安装目录）：未分组会话的项目级数据（`.agent/memory`、
/// `.agent/shadow`、截图、`.attachments`）会落进安装目录——既不随数据目录
/// 导出/导入/备份，卸载时还会连锅端。落到数据目录里天然跟着数据走。
pub fn default_workspace() -> PathBuf {
    let p = crate::config::data_root().join("workspace");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn workspace_slot() -> &'static RwLock<PathBuf> {
    WORKSPACE.get_or_init(|| RwLock::new(default_workspace()))
}

tokio::task_local! {
    static TASK_WORKSPACE: PathBuf;
}

tokio::task_local! {
    static TASK_SESSION: String;
}

tokio::task_local! {
    static TASK_TOOL_ALLOWLIST: Vec<&'static str>;
}

/// 在指定工具白名单上下文中运行异步任务（用于 `pawch-headless --profile coding` 瘦身工具 schema，
/// 不影响全局注册表与桌面端）。
pub async fn with_tool_allowlist<F, T>(allow: Vec<&'static str>, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    TASK_TOOL_ALLOWLIST.scope(allow, fut).await
}

/// 当前任务若绑定了工具白名单，返回之；否则 `None`（保留全部工具）。
pub fn task_tool_allowlist() -> Option<Vec<&'static str>> {
    TASK_TOOL_ALLOWLIST.try_with(|v| v.clone()).ok()
}

/// 在指定工作区上下文中运行异步任务：当前 tokio 任务内的 `workspace_root()`
/// 一律返回该工作区（不改进程全局根，并发会话/无头任务互不干扰）。
pub async fn with_workspace<F, T>(ws: PathBuf, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    TASK_WORKSPACE.scope(ws, fut).await
}

/// 在指定会话上下文中运行异步任务：当前 tokio 任务内的 `task_session_id()`
/// 返回该会话 id（用于浏览器标签页按会话隔离等）。
pub async fn with_session<F, T>(session_id: String, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    TASK_SESSION.scope(session_id, fut).await
}

/// 当前异步任务若通过 `with_workspace` 绑定了会话工作区，返回它；否则返回 `None`。
pub fn task_workspace() -> Option<PathBuf> {
    TASK_WORKSPACE.try_with(|p| p.clone()).ok()
}

/// 当前异步任务若通过 `with_session` 绑定了会话 id，返回它；否则返回 `None`。
pub fn task_session_id() -> Option<String> {
    TASK_SESSION
        .try_with(|s| s.clone())
        .ok()
        .filter(|s| !s.is_empty())
}

/// 拆分构建 `browser` 工具 JSON Schema，避免单个 `json!` 宏触发 Rust 默认递归深度上限。
fn browser_tool_parameters() -> Value {
    let mut props = serde_json::Map::new();
    let part1 = json!({
        "method": {
            "type": "string",
            "enum": crate::browser::ALL_METHODS.to_vec(),
            "description": "命令方法（见工具说明）"
        },
        "url": { "type": "string", "description": "navigate / new_tab：目标 URL（new_tab 传 url 可一步建页直达）" },
        "path": { "type": "string", "description": "preview_file：工作区相对路径" },
        "ref": { "type": "string", "description": "快照元素编号，如 e12" },
        "text": { "type": "string", "description": "click：可见文本；wait_for：要出现的文本" },
        "label": { "type": "string", "description": "type：输入框名/占位符" },
        "value": { "type": "string", "description": "fill：填入文本" },
        "key": { "type": "string", "description": "press：按键名（Enter/Tab/Escape…）" },
        "x": { "type": "number", "description": "视口横坐标" },
        "y": { "type": "number", "description": "视口纵坐标" },
        "delta_x": { "type": "number", "description": "scroll：水平增量（配 ref 时滚动其内部容器）" },
        "delta_y": { "type": "number", "description": "scroll：垂直增量（正数向下；配 ref 时滚动其内部容器）" },
        "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "click：按键（默认 left）" },
        "double_click": { "type": "boolean", "description": "click：是否双击" },
        "modifiers": {
            "type": "array",
            "items": { "type": "string", "enum": ["alt", "control", "meta", "shift"] },
            "description": "click/press：修饰键"
        }
    });
    let part2 = json!({
        "selector": { "type": "string", "description": "wait_for：CSS selector" },
        "text_gone": { "type": "string", "description": "wait_for：要消失的文本" },
        "timeout_ms": { "type": "integer", "description": "wait_for：超时 ms（默认 5000，上限 30000）" },
        "full_page": { "type": "boolean", "description": "screenshot / navigate / preview_file / reload / new_tab：整页截图" },
        "screenshot": { "type": "boolean", "description": "navigate / preview_file / reload / new_tab：true=加载完成后同一步自动截图（2~3 步变 1 步，并自动回显新增页面报错）" },
        "wait_ms": { "type": "integer", "description": "navigate / preview_file / reload / new_tab：加载后额外等待渲染毫秒数（0–15000，配合 screenshot 实用）" },
        "annotate": { "type": "boolean", "description": "screenshot（含一步带图）：Set-of-Marks 视觉标注（叠加 [eN] 编号框并返回紧凑图例，截完立即清除）" },
        "silent": { "type": "boolean", "description": "screenshot（含一步带图）：内部截图——只内联给模型看，不在对话里展示（自检用；交付给用户时不要传）" },
        "preset": { "type": "string", "enum": ["auto", "desktop", "tablet", "mobile"], "description": "set_viewport：四态视口预设（auto 自适应 / desktop 1280px / tablet 820px / mobile 390px）" },
        "width": { "type": "integer", "description": "set_viewport：自定义逻辑视口宽度（240–2560）" },
        "height": { "type": "integer", "description": "set_viewport：自定义逻辑视口高度（240–2400）" },
        "actions": {
            "type": "array",
            "items": { "type": "object" },
            "description": "batch：连续执行的子命令列表（最多 12 步，支持 click/fill/type/press/scroll/hover/select/check/wait_for/set_viewport/screenshot）"
        },
        "files": {
            "type": "array",
            "items": { "type": "string" },
            "description": "upload_file：工作区内文件路径列表"
        },
        "clear": { "type": "boolean", "description": "get_errors：读取后是否清空错误缓存" },
        "expression": { "type": "string", "description": "evaluate：页面 JS 表达式" },
        "values": { "type": "array", "items": { "type": "string" }, "description": "select：option 的 value/文本" },
        "checked": { "type": "boolean", "description": "check：勾选态（默认 true）" },
        "from_ref": { "type": "string", "description": "drag：起点 ref" },
        "to_ref": { "type": "string", "description": "drag：终点 ref" },
        "from": { "type": "object", "properties": { "x": { "type": "number" }, "y": { "type": "number" } }, "description": "drag：起点坐标" },
        "to": { "type": "object", "properties": { "x": { "type": "number" }, "y": { "type": "number" } }, "description": "drag：终点坐标" },
        "accept": { "type": "boolean", "description": "handle_dialog：接受/取消" },
        "prompt_text": { "type": "string", "description": "handle_dialog：prompt 输入内容" },
        "tab_id": { "type": "string", "description": "指定标签页（缺省 agent 专用页）" },
        "tab_ids": {
            "type": "array",
            "items": { "type": "string" },
            "description": "close：批量关闭指定的多个标签页 id"
        },
        "others": { "type": "boolean", "description": "close：true=直接保留用户当前可见页（或指定 tab_id），一步关闭其余全部标签页；用户说「关闭其他标签页」时直接调它即可，无需先 auto/screenshot 扫标签栏" }
    });
    for part in [part1, part2] {
        if let Value::Object(map) = part {
            props.extend(map);
        }
    }
    json!({
        "type": "object",
        "properties": Value::Object(props),
        "required": ["method"]
    })
}

/// 进程全局 UI 工作区根（不受 `with_workspace` 任务作用域覆盖；用于比对额外根等全局视图）。
pub fn global_workspace_root() -> PathBuf {
    workspace_slot()
        .read()
        .map(|p| p.clone())
        .unwrap_or_else(|_| default_workspace())
}

/// 工作目录根（起运行时可切换：/api/workspace 设置，默认数据目录下的 workspace）。
/// 若当前异步任务通过 `with_workspace` 绑定了会话工作区，优先返回它。
pub fn workspace_root() -> PathBuf {
    if let Ok(ws) = TASK_WORKSPACE.try_with(|p| p.clone()) {
        return ws;
    }
    global_workspace_root()
}

/// 切换工作目录（调用方已校验路径存在）；返回旧值供日志。
pub fn set_workspace_root(path: &Path) -> PathBuf {
    let mut slot = workspace_slot().write().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *slot, path.to_path_buf())
}

static WORKSPACE_EXTRA: OnceLock<RwLock<Vec<PathBuf>>> = OnceLock::new();
fn workspace_extra_slot() -> &'static RwLock<Vec<PathBuf>> {
    WORKSPACE_EXTRA.get_or_init(|| RwLock::new(Vec::new()))
}

/// 当前项目的额外根文件夹（多文件夹项目，2026-11-04 对齐 ZCode）。
/// 与主目录同权限参与文件工具/@ 引用/文件面板（绝对路径寻址）；
/// git/产物/记忆/终端 cwd 仍只在主目录。存注册时 canonicalize 过的绝对路径。
pub fn workspace_extra_roots() -> Vec<PathBuf> {
    workspace_extra_slot()
        .read()
        .map(|v| v.clone())
        .unwrap_or_default()
}

/// 整体替换额外根列表（切换工作区/增删文件夹/外部改 settings 时调用）。
pub fn set_workspace_extra_roots(roots: Vec<PathBuf>) {
    let mut slot = workspace_extra_slot()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *slot = roots;
}

/// 路径是否落在主目录或任一额外根内（两侧都应是 canonicalize 后的真实路径；
/// Windows 大小写由 canonicalize 统一成磁盘真实大小写，无需再特判）。
fn path_in_allowed_roots(canon: &Path, root: &Path) -> bool {
    if canon.starts_with(root) {
        return true;
    }
    workspace_extra_roots()
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|r| canon.starts_with(&r))
}

/// 从 settings 同步「当前工作区的额外根」进工具层（启动/切换工作区/增删文件夹/
/// 外部直改 settings 后调用）。比较口径与 workspace::same_workspace 一致：
/// 斜杠方向、尾分隔符、大小写都归一。
pub fn sync_workspace_extra_from_settings(s: &crate::config::settings::Settings) {
    let cur = workspace_root().display().to_string();
    let norm = |x: &str| x.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let cur_n = norm(&cur);
    let roots: Vec<PathBuf> = s
        .workspace_folders
        .iter()
        .find(|(k, _)| norm(k) == cur_n)
        .map(|(_, v)| v.iter().map(PathBuf::from).collect())
        .unwrap_or_default();
    set_workspace_extra_roots(roots);
}

/// 工具执行所需的配置快照。
#[derive(Clone)]
pub struct ExecConfig {
    pub sandbox: SandboxConfig,
    pub max_chars: usize,
    /// 本机直跑（脱沙箱）：shell/git 用完整用户 token + 继承父环境
    /// （AppContainer / 网络出向不在此重复存——run_in_sandbox 按 sandbox.mode 现算）
    pub unsandboxed: bool,
    /// 整树 CPU 硬上限百分比（0 = 不限；2026-10-06 起由调用方传固定值 SANDBOX_CPU_PERCENT）
    pub cpu_percent: u32,
    /// 文件工具是否允许越出工作区（auto / full-access 档=true；read-only / sandbox 档锁死工作区）。
    /// 相对路径永远以工作区为基准；放行的只是绝对路径与 `..` 出界。
    pub fs_unconfined: bool,
    /// 本轮任务自己的工作区（审计 05）：后台任务（定时/无头/子代理）按触发时的
    /// 工作区执行，前台用户中途切换工作区不会把在跑的任务拽到新工作区去
    pub workspace: PathBuf,
    /// 停止信号（可选）：沙箱 wait 轮询它，置位立即整树击杀正在跑的子进程。
    /// 没传（HTTP 面板/测试）= 只靠超时（2026-11-02 审计：停止后旧命令还在跑）。
    pub cancel: Option<std::sync::Arc<crate::core::cancel::CancelFlag>>,
    /// 阻塞式提问（ask 工具）的前向通道：前台会话由 ChatGate 提供（往本轮 SSE 流
    /// 发 ask_request + 断流探测）；无头/子代理/组件总线 = None，ask 工具据此禁用
    /// （ZCode 同款：没人在场不许挂起等答案）。见 core::agent::AskSink。
    pub ask: Option<std::sync::Arc<crate::core::agent::AskSink>>,
}

fn builtin_tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "read_file",
            description: "读取工作目录内一个 UTF-8 文本文件（默认带行号 `行号| 内容`，支持可选 start_line/end_line 局部切片）或图片文件（PNG/JPEG/WebP/GIF，模型支持视觉时直接看图）。路径相对于工作目录根；自动/完全访问档下也接受绝对路径（可读整台电脑）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "要读取的文件路径（相对工作目录，如 README.md 或 src/main.rs；自动/完全访问档可为绝对路径）" },
                    "start_line": { "type": "integer", "description": "可选：起始行号（从 1 开始，闭区间）" },
                    "end_line": { "type": "integer", "description": "可选：结束行号（从 1 开始，闭区间）" }
                },
                "required": ["path"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "search",
            description: "在工作目录内按正则/关键字搜索文件内容（ripgrep 优先，缺失时纯 Rust 兜底并自动跳过二进制文件）。支持自由把握上下文行范围（context_lines / before_lines / after_lines，0–100 行，按需一次看清几行到几十行代码，省去反复 read_file）与 glob 过滤。自动/完全访问档下 path 也接受绝对路径。按文件名/符号找文件请用 code_index。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键字或正则" },
                    "path": { "type": "string", "description": "可选：限定搜索的子目录或文件（相对工作目录；自动/完全访问档可为绝对路径）" },
                    "context_lines": { "type": "integer", "description": "可选：每条命中前后各附带多少行上下文（0–100，模型可按需自由取 2~50+ 行）" },
                    "before_lines": { "type": "integer", "description": "可选：命中前附带行数（0–100）" },
                    "after_lines": { "type": "integer", "description": "可选：命中后附带行数（0–100）" },
                    "glob": { "type": "string", "description": "可选：文件通配符过滤（如 *.rs / src/**/*.svelte）" },
                    "max_matches": { "type": "integer", "description": "可选：单文件最多返回命中数（默认 50，上限 200）" }
                },
                "required": ["query"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "code_index",
            description: "工作区代码索引（<workspace>/.agent/index.db，SQLite + FTS5 + 多语言轻量符号表，自动按文件修改时间增量同步）。面向大仓库快速摸底与定位：action=stats 看文件数/语言分布/符号数；action=files 按路径/后缀/语言找文件；action=symbols 按名称搜函数/结构体/类/接口定义及行号；action=search 走 FTS5 按相关度全文检索；action=sync 手动刷新（force=true 全量重建）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["stats", "files", "symbols", "search", "sync"], "description": "操作类型：stats=仓库概览；files=按路径/后缀/语言找文件；symbols=查符号定义；search=FTS5 全文检索；sync=增量/强制同步索引" },
                    "query": { "type": "string", "description": "检索词：files 为路径关键字（可空）；symbols 为符号名；search 为全文检索词" },
                    "ext": { "type": "string", "description": "可选（files）：文件后缀过滤，如 rs / ts / py" },
                    "lang": { "type": "string", "description": "可选（files）：语言过滤，如 rust / typescript / python / go" },
                    "kind": { "type": "string", "description": "可选（symbols）：符号类别，如 fn / struct / enum / trait / class / interface / type / mod / const / method" },
                    "path": { "type": "string", "description": "可选（symbols / search）：限定子目录前缀，如 src/server" },
                    "limit": { "type": "integer", "description": "可选：最多返回条数（默认 30）" },
                    "force": { "type": "boolean", "description": "可选（sync）：是否强制全量重建（默认 false 增量同步）" }
                },
                "required": ["action"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "web_fetch",
            description: "抓取一个 http/https 网页并返回正文文本。默认 auto 档：先静态抓取（快），取不到正文（空/极少，JS 渲染的 SPA 骨架页）时自动回落浏览器渲染后再取。已知是 JS 渲染页可传 render=always 直接走浏览器；浏览器插件被停用时传 render=never 只要静态结果。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "完整 URL，必须以 http:// 或 https:// 开头" },
                    "render": { "type": "string", "enum": ["auto", "always", "never"], "description": "JS 渲染策略：auto（默认）=静态优先、空骨架回落浏览器；always=直接浏览器渲染；never=只要静态抓取" }
                },
                "required": ["url"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "web_search",
            description: "联网搜索：按关键词搜网页，返回前几条结果的标题/网址/摘要（不需要 key）。需要直接读网页内容时，传 fetch_top=1..3 可同一步并发抓回前几条正文（省掉多次 web_fetch 往返）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键词（尽量具体）" },
                    "count": { "type": "integer", "description": "可选：返回条数（默认 6，上限 10）" },
                    "fetch_top": { "type": "integer", "description": "可选：同一步并发抓取前 N 条结果的正文内容（0–3，默认 0 只返回摘要列表）" }
                },
                "required": ["query"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "read_page",
            description: "按页读取工作目录内的大文本文件（默认 200 行/页，输出带真实文件行号 `行号| 内容`）。大文件优先用本工具翻页，不要一次读全。自动/完全访问档下也接受绝对路径。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "文件路径（相对工作目录；自动/完全访问档可为绝对路径）" },
                    "page": { "type": "integer", "description": "页码，从 1 开始" },
                    "page_size": { "type": "integer", "description": "可选：每页行数（默认 200，上限 1000）" }
                },
                "required": ["path", "page"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "read_skill",
            // 2026-10-27 去产品指纹：SKILL.md/references/ 是别家 agent 技能规范的字面，
            // 模型在 agent 形态下拿工具描述当「我是哪个产品」的指纹匹配——带这组字面
            // 实测 3/3 自称 Claude（本端点自我认知本就漂移：还观测到 Kiro/Kimi）。
            // 改中性措辞后 3 采样 2/3 回 Step。语义不变：磁盘布局照样是那个文件名。
            description: "读取一个技能的完整正文文件；带 ref 参数时读该技能目录下的单篇参考资料（大技能的细节文档按需拉，不必一次全读）。自建技能见系统提示「可用技能」索引，「可用插件」节标「自带技能」的插件包文档同样按名读取；用户消息中出现 /技能名 或任务与某技能描述相关时，先调用本工具读全文再按其步骤执行。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "技能名（见系统提示「可用技能」索引，如 deploy）" },
                    "ref": { "type": "string", "description": "可选：该技能参考资料目录下的文件名（见技能正文里的引用说明或索引篇数提示）" }
                },
                "required": ["name"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "write_file",
            description: "在工作目录内创建/覆盖一个 UTF-8 文本文件（自动创建父目录）。写入前无需确认与否决，按当前审批档位执行。自动/完全访问档下也接受绝对路径写工作区外（完全访问静默，自动档按高危先询问）；只读档对写操作逐次询问。【大文件必须分块】content 单次控制在 6KB 以内：先写第一块（文件末尾留一个占位标记如 <!--PART2-->），再用 edit_file 把占位标记替换成「下一块内容 + 新占位标记」，逐块续写。一次吐整篇大文件会打满输出长度、参数被截断成非法 JSON 而直接失败。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标文件路径（相对工作目录；自动/完全访问档可为绝对路径）" },
                    "content": { "type": "string", "description": "要写入的完整内容（覆盖式）" }
                },
                "required": ["path", "content"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "edit_file",
            description: "在工作目录内一个文本文件里做局部替换（改大文件、改几行时优先用它，不要用 write_file 重写全文）。支持单处替换（old_string + new_string）或原子批量替换（edits 数组，全部校验通过后一次性落盘）。匹配三级容错：精确匹配（含纯 CRLF 容错）→ 忽略行尾空白匹配 → 多行唯一缩进归一化匹配（自动对齐目标缩进）。成功后会返回改动点附近带行号预览。自动/完全访问档下也接受绝对路径。【续写大文件的标准用法】把上一块末尾留的占位标记（如 <!--PART2-->）替换成「下一块内容 + 新的占位标记」，逐块追加，单块 6KB 以内。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标文件路径（相对工作目录；自动/完全访问档可为绝对路径）" },
                    "old_string": { "type": "string", "description": "单处替换：要被替换的原文本（多带几行上下文保证唯一）" },
                    "new_string": { "type": "string", "description": "单处替换：替换后的新文本（删除内容时给空串）" },
                    "replace_all": { "type": "boolean", "description": "可选（单处替换）：old_string 出现多次时全部替换（默认 false，要求唯一匹配）" },
                    "edits": {
                        "type": "array",
                        "description": "原子批量替换列表：全部校验通过后再一次性写入（任意一条失败则整批取消、磁盘不变）",
                        "items": {
                            "type": "object",
                            "properties": {
                                "old_string": { "type": "string" },
                                "new_string": { "type": "string" },
                                "replace_all": { "type": "boolean" }
                            },
                            "required": ["old_string", "new_string"]
                        }
                    }
                },
                "required": ["path"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "shell",
            description: if cfg!(windows) {
                "在沙箱中执行一条 Windows 命令（工作目录=当前工作区根，见系统提示「工作区」）。默认走 cmd /C；遇到多行脚本、管道筛选、中文路径或嵌套引号时优先传 shell=\"powershell\"（底层已自动走 -EncodedCommand 并内置 UTF-8 编码与 $ProgressPreference='SilentlyContinue'，直接写核心命令即可，无需再手写 chcp / OutputEncoding / ProgressPreference 前缀）。长耗时命令（编译/打包/全量测试/下载）可传 background=true 转后台运行，完成后系统会自动唤醒你，无需轮询；起常驻服务（如 npm run dev）传 is_daemon=true。按路径/后缀找工作区文件优先用 code_index(action=\"files\")。注意：非后台命令结束时拉起的全部进程会被清理——开 GUI 应用用 computer 的 launch。"
            } else {
                "在当前工作区根目录下执行一条 Unix shell 命令（默认 bash -c，缺失时回退 sh -c）。支持管道、多行脚本、环境变量与标准 POSIX 工具；长耗时命令可传 background=true 转后台运行并在完成后自动唤醒，常驻服务传 is_daemon=true。"
            },
            parameters: if cfg!(windows) {
                json!({
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "要执行的命令，如 git status 或 cargo build" },
                        "shell": { "type": "string", "enum": ["cmd", "powershell"], "description": "可选：执行器（默认 cmd；多行/管道/中文/复杂引号推荐 powershell）" },
                        "timeout_ms": { "type": "integer", "description": "可选：同步命令超时毫秒（上限 300000，默认取配置）" },
                        "background": { "type": "boolean", "description": "可选：true=先等 wait_ms，未完则转后台运行，结束后自动唤醒（适合编译/打包/全量测试）" },
                        "is_daemon": { "type": "boolean", "description": "可选：true=常驻后台服务（如 dev server），不限时且退出不自动唤醒" },
                        "wait_ms": { "type": "integer", "description": "可选：background=true 时的同步等待毫秒数（200~10000，默认 1500）" },
                        "label": { "type": "string", "description": "可选：后台任务简短标签（展示在状态条与唤醒消息里）" }
                    },
                    "required": ["command"]
                })
            } else {
                json!({
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "要执行的 shell 命令，如 git status 或 pytest" },
                        "shell": { "type": "string", "enum": ["bash", "sh"], "description": "可选：执行器（默认 bash）" },
                        "timeout_ms": { "type": "integer", "description": "可选：同步命令超时毫秒（上限 300000，默认取配置）" },
                        "background": { "type": "boolean", "description": "可选：true=先等 wait_ms，未完则转后台运行，结束后自动唤醒" },
                        "is_daemon": { "type": "boolean", "description": "可选：true=常驻后台服务（如 dev server），退出不自动唤醒" },
                        "wait_ms": { "type": "integer", "description": "可选：background=true 时的同步等待毫秒数（200~10000，默认 1500）" },
                        "label": { "type": "string", "description": "可选：后台任务简短标签" }
                    },
                    "required": ["command"]
                })
            },
            danger_level: 2,
        },
        ToolSpec {
            name: "task",
            description: "管理当前会话由 shell(background=true / is_daemon=true) 启动的异步后台任务：list 列出任务、status/logs 查看状态与最新输出、kill 终止任务整棵进程树。非 daemon 任务结束后系统会自动唤醒你，不要循环调用 logs 轮询。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "status", "logs", "kill"], "description": "操作类型（默认 list）" },
                    "task_id": { "type": "string", "description": "目标任务 id（如 bg-1；status/logs/kill 必填）" },
                    "tail_lines": { "type": "integer", "description": "可选：logs/status 返回最后多少行输出（默认 60）" }
                },
                "required": ["action"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "git",
            description: "在沙箱中对工作目录仓库执行 git 命令（如 status / log --oneline -5 / diff）。等价 shell 跑 git，但语义更明确。写操作与破坏性操作（push/clean/reset --hard/tag -d 等）按风险分级走审批，绝不静默执行。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "args": { "type": "string", "description": "git 子命令及参数，如 status 或 log --oneline -5" }
                },
                "required": ["args"]
            }),
            danger_level: 2,
        },
        ToolSpec {
            name: "subagent_spawn",
            description: "派发一个子代理：在一条独立会话里跑完你给的子任务，把它的最终回答作为工具结果返回给你（你看不到它的中间过程，成本记在你这条任务上）。适用：可并行的独立调研/多方案对比/批量同类小任务（一轮里发多个 subagent_spawn 会并行跑）。注意：子代理的审批档位跟随你当前会话的档位（不能自选/升降）；它无人值守、没有用户来回答审批——命中审批的操作一律按拒绝处理并回给它自己调整。子代理失败/超时会以错误文本返回，你可重派或换路。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "task": { "type": "string", "description": "子任务：要它做什么、产出什么（说清边界，它看不到你的对话历史）" },
                    "model": { "type": "string", "description": "覆盖模型（留空=功能桥接子代理席位，未配跟主渠道）" },
                    "timeout_secs": { "type": "integer", "description": "整轮超时秒数（0=默认 1800）" },
                    "label": { "type": "string", "description": "一句话标签，方便在结果里识别" }
                },
                "required": ["task"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "subagent_stop",
            description: "停止本任务派出去、还在排队或执行中的子代理（按 dispatch id / label / 全部；不填选择器=停本任务全部）。只取消派发，不会影响父任务已完成的结果；已经跑完的子代理无法撤销。注意：subagent_spawn 会阻塞到子代理结束，想让子代理『跑一会儿就掐掉』，就在同一条 assistant 消息里同时发 subagent_spawn 和 subagent_stop（并行执行），并用 after_ms 指定先跑多久；stop 会等最多 3 秒让刚派发的子代理登记。单独在 spawn 返回后再调通常已经没有可停的子代理。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "dispatch": { "type": "string", "description": "精确的派发 id（从子代理面板/事件里拿；可选）" },
                    "label": { "type": "string", "description": "按派发时给的 label 匹配（包含匹配；可选）" },
                    "all": { "type": "boolean", "description": "true=停本任务派出的全部子代理；不填 dispatch/label 时默认就是全部" },
                    "after_ms": { "type": "integer", "description": "先等这么多毫秒再停（0–300000）；配合同批 subagent_spawn 做定时掐断" }
                }
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "browser",
            description: "内置浏览器（桌面壳真 WebView2 / 无头 Edge/Chrome，本进程直连 CDP 控制）——一个工具按 method 覆盖全部动作：navigate/preview_file/back/forward/reload/snapshot/click/fill/type/press/scroll/hover/select/check/drag/screenshot/set_viewport/batch/upload_file/get_errors/get_state/element_info/evaluate/page_text/wait_for/get_dialog/handle_dialog/new_tab/close/close_browser/list/activate_tab/capabilities。定位优先级：ref（快照编号，已穿透 Open Shadow DOM 与多层同源 iframe）→ text/label（语义）→ x/y（坐标），并自动带遮挡检测。工作流：navigate 后直接读返回的快照；**直接在用户当前可见页操作**——`snapshot` 与 `wait_for` 均已穿透同源 iframe，遇到异步加载的子 iframe 先 `wait_for` 再 `snapshot`，不要把 `iframe.src` 拆去后台新标签页操作（隐藏后台标签页的视频/动画会被 WebView2 节流卡住）；播放视频/触发交互必须用真实 `click`（JS `video.play()` 会被自动播放策略拦截），**禁止拿 `evaluate` 写 `setTimeout` 循环轮询或反复扒 DOM 替代 `snapshot`/`wait_for`/`get_errors`**。填多字段表单可用 batch{actions:[...]}（最多 12 步）；视觉复杂页面可用 screenshot{annotate:true,silent:true} 开启 Set-of-Marks 编号框；响应式调试用 set_viewport{preset:\"desktop\"|\"tablet\"|\"mobile\"|\"auto\"}；上传工作区文件用 upload_file{ref,files}；查报错用 get_errors；读整页正文用 page_text。用户可在右侧「网页」面板实时看到操作，不要频繁 new_tab 堆叠标签页；list 查全部标签页，tab_id 可操作指定页。**网页验证优先用本工具**：看画面用 method=screenshot（默认交付到对话，silent=true 仅内部自检），不要用 computer 截整个桌面。**验证工作区 HTML 一律 preview_file{path}**。完整纪律：read_skill(\"browser-use\")。",
            parameters: browser_tool_parameters(),
            danger_level: 1,
        },
        ToolSpec {
            name: "computer",
            description: "操作电脑（仅桌面应用/系统界面；页面在内置浏览器里时，看页面用 browser 的 screenshot，别截整个桌面）。**配置类动作（接 MCP、建技能、改渠道/定时任务）先走 settings/skill/配置文件，不要用本工具去设置页点 UI；本工具只做只有 GUI 才能做的桌面操作。** 截屏看屏幕 + 键鼠控制（SendInput）+ 窗口聚焦 + 启动应用。一个工具按 method 覆盖：screenshot 截虚拟屏 PNG（结果里内联图片，你直接能看见屏幕；全尺寸存工作区 screenshots/ 供用户看），配 region={x,y,w,h}（屏幕坐标）只截局部、可加 scale 放大——小控件（开关/圆点/小按钮）一律先截局部，别在整屏缩略图上估坐标；cursor/screen_size/windows 坐标与窗口清单（只读）；**find 按名字找控件（UI Automation）：给个名字片段（如 \"系统代理\"），直接返回控件及其同一行按钮/开关的精确中心坐标——找按钮/开关先用它，别在截图上估**；focus 按标题或句柄把窗口带到前台（能破解前台锁；被拒时看返回诊断）；click/move/scroll/drag 鼠标——**click 点完会回一张 2 倍放大的局部图：红色十字就是你的点击点，并告诉你这块区域点完有没有变化**；十字没压住目标，就量「十字→目标」的图上距离 ÷2 改坐标再点一次（别原地微调，也别整屏重截），verify=false 可关回执；type 灌文本（Unicode 直输，中文没问题）；key 组合键（\"ctrl+c\"、\"alt+f4\"、\"enter\"）；launch 打开应用/文档：**给应用名就行**（如 \"记事本\"、\"Chrome\"，自己会去桌面和开始菜单找），也会等窗口出现、直接带到前台并回 hwnd——一次调用就够，别再 dir/where 找路径、也别启动后先 windows 再 screenshot 摸底；进程独立存活，不受 shell 命令结束清理——**开应用用它，别用 shell 的 start/Start-Process**。坐标用屏幕绝对坐标（截图上的像素位置即坐标，内联图有缩放时按结果里的比例换算）。键盘没反应时先看返回里的焦点窗口诊断。键鼠动作按会话审批档走闸（只读档每次问）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "method": {
                        "type": "string",
                        "enum": crate::computer::ALL_METHODS.to_vec(),
                        "description": "命令方法（见工具说明）"
                    },
                    "x": { "type": "number", "description": "click/move/scroll：屏幕 x 坐标" },
                    "y": { "type": "number", "description": "click/move/scroll：屏幕 y 坐标" },
                    "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "click/drag：鼠标键（缺省 left）" },
                    "clicks": { "type": "integer", "description": "click：连击次数（1-3，缺省 1）" },
                    "dx": { "type": "number", "description": "scroll：横向滚动格数（正=右）" },
                    "dy": { "type": "number", "description": "scroll：纵向滚动格数（正=上）" },
                    "from": { "type": "object", "properties": { "x": { "type": "number" }, "y": { "type": "number" } }, "description": "drag：起点" },
                    "to": { "type": "object", "properties": { "x": { "type": "number" }, "y": { "type": "number" } }, "description": "drag：终点" },
                    "text": { "type": "string", "description": "type：要输入的文本；find：要找的控件名字片段（如 \"系统代理\"、\"发送\"）" },
                    "combo": { "type": "string", "description": "key：组合键，如 \"ctrl+c\"、\"ctrl+shift+t\"、\"enter\"" },
                    "title": { "type": "string", "description": "focus/find：窗口标题子串（大小写不敏感）" },
                    "hwnd": { "type": "integer", "description": "focus/find：窗口句柄（windows 方法清单里给）" },
                    "path": { "type": "string", "description": "launch：应用名（如 \"记事本\"、\"Chrome\"）或 .lnk/.exe 完整路径；名字会去桌面和开始菜单找" },
                    "args": { "type": "string", "description": "launch：可选命令行参数" },
                    "workdir": { "type": "string", "description": "launch：可选工作目录（缺省 .exe 用自身目录）" },
                    "region": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "w": { "type": "number" },
                            "h": { "type": "number" }
                        },
                        "description": "screenshot：只截这块屏幕区域（屏幕坐标，缺省整屏）"
                    },
                    "scale": { "type": "integer", "description": "screenshot：局部放大倍数 1-4（缺省 1）" },
                    "verify": { "type": "boolean", "description": "click：点完回一张 2× 局部图并报这块有没有变化（缺省 true；连点/拖选可设 false 省 token）" }
                },
                "required": ["method"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "android",
            description: "安卓模拟器（「安卓模拟器」插件面板实时可见你操作的同一台设备）。一个工具按 method 覆盖：env 看环境（SDK 路径/AVD 清单/配置，先调它确认环境齐不齐）；state 看运行状态；list_avds 列模拟器；start 启动（可配 avd 名，首次冷启动约 40s，等待 boot 完成）；stop 关机；screenshot 截当前画面 PNG（结果内联图片你能直接看见，全图存工作区 screenshots/）；touch 点击/滑动（x,y 必填；给 x2,y2 = 从起点滑到终点，duration_ms 缺省 240）；key 发 Android keycode（4=返回 3=HOME 187=最近任务）；text 直送 ASCII 文本（中文不支持，走 clip）；clip 设/读模拟器剪贴板（中文输入路径：clip 设好后让用户在面板里长按粘贴，或 tap_text 到输入框再用粘贴键）；ui 拉界面控件树（中心坐标+可点标记+文本，找控件先调它，别在截图上估坐标）；tap_text 按控件文本直接点（如 \"设置\"）；install 装 APK（path 相对工作区或绝对路径）；launch 启动应用（package 包名，不带 activity 时自动找 launcher）；logcat 拉最近日志（查崩溃先看它，grep FATAL/AndroidRuntime）；shell 在设备上跑任意 adb shell 命令（高危，按档位审批）。工作流：start → install → launch → ui/tap_text/screenshot 自测；改了代码重装 APK 前先 force-stop。模拟器是隔离设备，shell 可以放开手脚，但 install/launch 之外别动宿主机。插件面板和你看的是同一台设备：你截图/点击时用户实时看得见。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "method": {
                        "type": "string",
                        "enum": crate::android::ALL_METHODS.to_vec(),
                        "description": "命令方法（见工具说明）"
                    },
                    "avd": { "type": "string", "description": "start：AVD 名（缺省用设置 android.avd 或列表最后一个）" },
                    "x": { "type": "integer", "description": "touch：设备屏幕 x（像素，screenshot/ui 返回的坐标系）" },
                    "y": { "type": "integer", "description": "touch：设备屏幕 y" },
                    "x2": { "type": "integer", "description": "touch：滑动终点 x（给了就当滑动）" },
                    "y2": { "type": "integer", "description": "touch：滑动终点 y" },
                    "duration_ms": { "type": "integer", "description": "touch：滑动时长（缺省 240）" },
                    "keycode": { "type": "integer", "description": "key：Android keycode（4=返回 3=HOME 187=最近任务）" },
                    "text": { "type": "string", "description": "text：ASCII 文本；clip：剪贴板内容；tap_text：要点的控件文本" },
                    "path": { "type": "string", "description": "install：APK 路径（相对工作区或绝对路径）" },
                    "package": { "type": "string", "description": "launch：应用包名（如 com.sgu.timetable）" },
                    "activity": { "type": "string", "description": "launch：可选 activity（缺省自动找 launcher）" },
                    "lines": { "type": "integer", "description": "logcat：行数（缺省 200）" },
                    "cmd": { "type": "string", "description": "shell：adb shell 命令（如 \"pm list packages\"）" }
                },
                "required": ["method"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "settings",
            description: "读取或修改本应用自身的运行时设置（settings.json）与 config.toml。get：全部设置快照（key 只给尾号）。schema（只读不受闸）：全部可改路径的自描述（路径/类型/可选值/默认/风险档）——set 之前先读它，别瞎猜键名。set 配 patch（顶层键或点号子路径，如 features.cancel_on_disconnect=true、roles.summary=主力配置名）：普通键静默生效；渠道指向键（base_url/model/provider_id/active_config_id，即请求往哪个端点、用哪个模型名发出去的路由参数）同档按审批走。set_config 配 key+value 改 config.toml（保注释，重启生效）；default_approval 必问。config 配 op：new=新建渠道配置并激活；delete+id=删配置（删密钥，按档位问）。mcp op=refresh+name 重连 MCP；加/改 MCP server 用 set patch={\"mcp_servers\":[...]}（整表替换，先 get 拿现状；字段看 schema）再 mcp op=refresh name=… 验证，不要开设置页用 computer 点；workspace path 切换工作区（按档位问）；alias name 给工作区改显示名（细则见系统提示【工作区】节）；schedule_run id 立即跑定时任务（真花钱，按档位问）；memory op=reindex 重建记忆索引。范围外直接报错：api_key/clear_key（key 永不经模型之手，换 key 请用户到设置页）。审批档位 agent 没有任何通道可改，用户要切档请他去输入框上方的档位菜单手动切。第三方插件信任走 plugin 工具。除 get/schema/set_config 外受「允许Pawch调整自身界面和设置」开关闸（见系统提示「自我管理与探索纪律」）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["schema", "get", "set", "set_config", "config", "mcp", "workspace", "alias", "schedule_run", "memory"], "description": "设置动作（每个 action 配什么参数见工具说明）" },
                    "patch": { "type": "object", "description": "set 时必填：要改的键与新值。顶层键 + 点号子路径均可（点号如 features.cancel_on_disconnect / roles.summary；合法路径全集见 action=schema）；整表替换的键（mcp_servers/schedules/roles/features）先 get 拿现状" },
                    "key": { "type": "string", "description": "set_config：config.toml 的键路径（形如 agent.max_steps，section.field）" },
                    "value": { "description": "set_config：新值（字符串/数字/布尔/一维数组）" },
                    "op": { "type": "string", "enum": ["new", "delete", "refresh", "reindex"], "description": "config：new/delete；mcp：refresh；memory：reindex" },
                    "id": { "type": "string", "description": "config=配置 id；schedule_run=任务 id；mcp=server 名" },
                    "name": { "type": "string", "description": "mcp refresh：server 名；alias：工作区显示名（留空=恢复文件夹名）" },
                    "path": { "type": "string", "description": "workspace：目标目录绝对路径；alias：要改别名的项目路径（省略=当前工作区）" }
                },
                "required": ["action"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "self_status",
            description: "读本应用自身的状态（只读）：版本、安装/数据/配置/设置路径、当前任务工作区、端口、功能开关、压缩设置、技能/插件/MCP/定时任务数量、沙箱参数、系统与 Git 环境、当前时间。用户问「数据在哪 / 装在哪 / 什么版本 / 开了哪些功能 / 环境怎样 / 现在几点」时**先调它一次拿全**，不要翻目录、读源码或反复扫盘。",
            parameters: json!({ "type": "object", "properties": {} }),
            danger_level: 0,
        },
        ToolSpec {
            name: "auto",
            description: "操作本应用自己的界面。语义铁律：「打开/展开」=让目标显示，「收起/关闭/隐藏」=让目标隐藏——是状态设置不是切换语义；指令含糊（没说哪个/没说方向）先问用户，猜错方向比多问一句严重。各 method 的参数配套见参数 schema。补充：面板插件停用着打不开（指路 settings 开插件）；终端与右侧面板互斥；inject_css 与设置页 CSS 注入框同路、不依赖「界面微调」开关、重开也在（clear=true 清空、append=true 追加、默认覆盖，保留原规则先 state 读 custom_css）；open_memory 入口常驻；state/list_panels 读界面状态、面板启用态与界面自报 ops 清单（kind/title/risk/args），state 里的 context={projected,window,percent} 就是当前上下文占用——回答上下文/用量问题直接读它，不要开使用统计面板；fire_event（event.kind 必填）准入=白名单∪ops 清单 safe/normal 项，投前先 state 读 ops，破坏类永远不收必须走具名方法，未登记 kind 被拒并回带可用清单——能用具名方法就用具名方法；undo_checkpoint 回滚任务改动，不可逆、任何档位必问。除 list_panels/state 外受「允许Pawch调整自身界面和设置」开关闸（见系统提示「自我管理与探索纪律」）。会话管理用 session 工具。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": ["open_panel", "close_panel", "list_panels", "open_file", "open_memory", "open_sidebar", "close_sidebar", "open_terminal", "close_terminal", "open_settings", "close_settings", "set_theme", "open_tab", "close_tab", "state", "inject_css", "fire_event", "undo_checkpoint"], "description": "open_panel/close_panel/open_sidebar/close_sidebar 配 name/side；open_tab 配 name；close_tab 配 key；open_settings 可配 tab；set_theme 配 mode；inject_css 配 css；fire_event 配 event；undo_checkpoint 配 id；open_file 配 path；list_panels/state/open_memory 不需要额外参数" },
                    "name": { "type": "string", "enum": ["trace", "board", "usage", "artifacts", "git", "web"], "description": "面板插件 id（trace=时间线/board=项目文件/usage=使用统计）或内置标签（artifacts=产物/git/web），按 method 区分" },
                    "side": { "type": "string", "enum": ["left", "right"], "description": "open_sidebar/close_sidebar：left=左侧会话列表边栏，right=右侧面板边栏" },
                    "tab": { "type": "string", "enum": ["appearance", "model", "roles", "memory", "skills", "mcp", "ext", "schedule"], "description": "open_settings：跳哪个设置页签（appearance=外观/model=模型/roles=功能桥接/memory=记忆/skills=技能/mcp/ext=插件/schedule=定时）" },
                    "mode": { "type": "string", "enum": ["dark", "light", "system"], "description": "set_theme：dark=深色、light=浅色、system=跟随系统" },
                    "key": { "type": "string", "description": "close_tab：标签 key（artifacts/git/web/ext:usage/file:<路径>）" },
                    "path": { "type": "string", "description": "open_file：要预览的文件路径（工作区相对或绝对）" },
                    "event": { "type": "object", "description": "fire_event：事件对象（kind 必填，其余字段按事件类型带，如 {\"kind\":\"theme\",\"mode\":\"light\"}）；准入规则见工具说明，投递前先 method=state 读 ops 清单" },
                    "id": { "type": "string", "description": "undo_checkpoint：检查点 id（/api/checkpoints 可列）" }
                },
                "required": ["method"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "session",
            description: "会话管理：method=list 列出全部会话（id/标题/工作区/置顶归档态，只读不受闸）；new=新建会话并切过去；open+id=切换到某条会话；rename+id+title=改标题；fork+id=分叉；delete+id=删除（不可逆，必问）；pin/archive+id(+on)=置顶/归档。除 list 外受「允许Pawch调整自身界面和设置」开关闸（见系统提示「自我管理与探索纪律」）。注意：切换/新建后 agent 自己的回复仍落在原会话，结果里要向用户交代这一点。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": ["list", "new", "open", "rename", "fork", "delete", "pin", "archive"], "description": "list/new 不需要 id；open/rename/fork/delete/pin/archive 配 id；rename 再配 title；pin/archive 可配 on（默认 true）" },
                    "id": { "type": "string", "description": "会话 id（method=list 查）" },
                    "title": { "type": "string", "description": "rename：新标题" },
                    "on": { "type": "boolean", "description": "pin/archive：true=执行，false=取消（默认 true）" }
                },
                "required": ["method"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "plugin",
            description: "模型自产插件安装与删除（受「允许Pawch调整自身界面和设置」开关闸，见系统提示「自我管理与探索纪律」）。action=install 配 name + manifest + files（files 是 {相对路径: 文本内容} 映射，至少要有 UI 文件或工具文件；manifest 按 manifest schema v1：apiVersion=1、title、ui.mount/style/install、placements、tool_file/skills——不要写 entry/permissions/popup；模型生成的插件同样直接落位生效）：落位到插件目录即加载生效。action=remove 配 name 删除插件（连目录带文件一起删，不可恢复，判 Dangerous 必弹审批卡；只删 user 来源，内置拒删并说人话——想停用内置插件就引导用户关它的开关，别删）。删除前把插件名念给用户确认。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["install", "remove"], "description": "install 配 name/manifest/files；remove 配 name" },
                    "name": { "type": "string", "description": "install/remove：插件名（仅字母数字与 - _ .）" },
                    "manifest": { "type": "object", "description": "install：manifest.json 内容（apiVersion=1 + title + ui/tools 声明）" },
                    "files": { "type": "object", "description": "install：{相对路径: 文本内容}，如 {\"ui.js\": \"export function mount(){}\", \"ui.css\": \"...\"}" }
                },
                "required": ["action"]
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "skill",
            description: "技能管理正门：action=list 列出全部技能（含插件自带的，标注 source/plugin）；action=save 新建或覆盖一个技能（name + description 一句话 + content 正文：触发时机与步骤，markdown；落全局技能根，下一轮对话进系统提示索引）；action=delete 删除自建技能（插件自带技能拒删，想覆盖用 save 写同名自建版）。要创建技能就用本工具——不用也不要去文件系统里翻找，更不要开设置页用 computer 点。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "delete"], "description": "list 不需要其他参数；save/delete 配 name，save 再配 description/content" },
                    "name": { "type": "string", "description": "技能名（save 用它做目录名与 frontmatter name；中文可用）" },
                    "description": { "type": "string", "description": "save：一句话描述（索引里给模型看的触发依据）" },
                    "content": { "type": "string", "description": "save：技能正文（markdown 步骤；已有 frontmatter 的话会被保留，description 行自动同步）" }
                },
                "required": ["action"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "memory",
            description: "记忆两用：检索以前聊过什么 + 往自动记忆 profile.md 写条目。检索：search 配 query（语义+关键词混合，跨全部工作区）→ 标题/工作区/时间/命中片段/id；recent 配 limit（默认 10）+可选 workspace（项目名或路径片段）；similar 配 id 找相近会话；read 配 id 读原文。别翻 logs/、别解析 library.json、别读源码考古。写入：write 配 op+section——何时记/记什么/怎么提炼看系统提示「边聊边记（自动记忆）」节；op=add(text)/replace(match+text)/remove(match)/merge(match，confirm=true 表二次踩坑)；section=prefs/lessons；match 必须一字不差，不上会回带该区条目重试；含敏感信息（密钥/手机号/身份证/邮箱等）或到字符硬顶会被拒，别原样重试。只读档下每次记记忆先问用户。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["search", "recent", "similar", "read", "write"], "description": "search 配 query；recent 可配 limit/workspace；similar/read 配 id；write 配 op+section" },
                    "query": { "type": "string", "description": "search：关键词或自然语言描述" },
                    "workspace": { "type": "string", "description": "recent 可选：只搜某个项目（项目名或路径片段）" },
                    "limit": { "type": "integer", "description": "recent：返回条数（默认 10，上限 50）" },
                    "id": { "type": "string", "description": "similar/read：会话 id（从 search/recent 结果里拿，别自己编）" },
                    "op": { "type": "string", "enum": ["add", "replace", "remove", "merge"], "description": "write：add 加一条；replace 换一条；remove 删一条；merge 合并重复条目" },
                    "section": { "type": "string", "enum": ["prefs", "lessons"], "description": "write：prefs=偏好区；lessons=教训区" },
                    "text": { "type": "string", "description": "write：add/replace 的条目正文（一句话 ≤40 字，别原句照搬）" },
                    "match": { "type": "string", "description": "write：replace/remove/merge 的目标条目原文，一字不差" },
                    "confirm": { "type": "boolean", "description": "write：merge 可选，true=第二次踩坑（观察中→已确认）" }
                },
                "required": ["action"]
            }),
            danger_level: 0,
        },
        // 任务清单（ZCode TodoWrite 同款，2026-11-03）：整表替换，渲染进对话流当工作计划。
        ToolSpec {
            name: "todo",
            description: "创建/更新当前会话的任务清单，清单会实时渲染给用户当工作计划。触发：任务需要 3 个以上动作、用户一次给了多个事项（含 1) 2) 3) 编号清单）、或要跨多轮执行/验证时，开工第一件事就建单。**每完成一个小目标就立刻调用一次更新**，把对应项标 completed、并把下一步设为 in_progress（同一时间尽量只有一项进行中，并行子代理除外）；**不要等到所有任务都做完才一次性打勾**；**全部完成后保留清单**（让用户看到完成情况），只有计划作废/换新任务时才发空清单清零。每次调用发**完整清单**（整表替换，不是增量）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string", "description": "任务一句话描述" },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "completed"], "description": "当前状态" },
                                "priority": { "type": "string", "enum": ["high", "medium", "low"], "description": "优先级" }
                            },
                            "required": ["content", "status", "priority"]
                        },
                        "description": "完整更新后的清单（整表替换）"
                    }
                },
                "required": ["todos"]
            }),
            danger_level: 0,
        },
        // 阻塞式提问（ZCode AskUserQuestion 同款，2026-11-03；2026-11-25 补齐 1~4 题）：
        // 挂起等用户决策。与审批门并存不混淆：审批是权限闸（这里不涉及），提问是方案决策。
        ToolSpec {
            name: "ask",
            description: "需要用户决策或意图不明确时使用：一次提出 1~4 个问题（每题 2~4 个选项）并挂起等待回答，用户也可以选 Other 自由输入、或跳过不答。只要用户的目标/产出形式不明确（如只给了文件或技能名、存在多种截然不同的做法），就不要瞎猜，先用它问清再动手；有惯例默认值或能自己查证的小细节别问，选明显合理的做法并在回答里说明。相关的几件事一次问完（1~4 题），别拆成多次调用；题目文本必须互不相同。推荐选项放第一个并在 label 末尾加「（推荐）」。仅当某题选项不互斥时才给该题开 multiSelect。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "questions": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 4,
                        "description": "1~4 个要问用户的问题（一次问完，别分多次调用；题目文本互不相同）",
                        "items": {
                            "type": "object",
                            "properties": {
                                "question": { "type": "string", "description": "完整问题，具体、以问号结尾" },
                                "header": { "type": "string", "description": "问题的超短标签（≤12 字），显示为小徽标，如「认证方式」" },
                                "options": {
                                    "type": "array",
                                    "minItems": 2,
                                    "maxItems": 4,
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "label": { "type": "string", "description": "选项显示文字（简洁 1~5 个词）" },
                                            "description": { "type": "string", "description": "选项含义/后果的一句话说明" }
                                        },
                                        "required": ["label", "description"]
                                    },
                                    "description": "该题的 2~4 个互斥选项（该题 multiSelect 时可多选）；不要自带 Other，界面自动提供"
                                },
                                "multiSelect": { "type": "boolean", "description": "true=该题允许多选；默认单选" }
                            },
                            "required": ["question", "options"]
                        }
                    }
                },
                "required": ["questions"]
            }),
            danger_level: 0,
        },
    ]
}

pub fn all() -> &'static [ToolSpec] {
    static TOOLS: OnceLock<Vec<ToolSpec>> = OnceLock::new();
    TOOLS.get_or_init(builtin_tools)
}

pub fn find(name: &str) -> Option<&'static ToolSpec> {
    all().iter().find(|t| t.name == name)
}

/// 发给 OpenAI 兼容请求的 tools 数组（：含已启用+已确认的 MCP 动态工具）。
pub fn definitions() -> Vec<Value> {
    let mut out: Vec<Value> = all()
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters.clone(),
                }
            })
        })
        .collect();
    // 电脑操作总闸：关着时不下发 computer 工具（模型看不到就不会去点用户的电脑）
    if !computer_enabled() {
        out.retain(|v| v["function"]["name"].as_str() != Some("computer"));
    }
    // 安卓总闸：同款（模拟器没环境时工具在，调了会给人话报错引导装环境）
    if !crate::android::android_enabled() {
        out.retain(|v| v["function"]["name"].as_str() != Some("android"));
    }
    if let Some(allow) = task_tool_allowlist() {
        out.retain(|v| {
            v["function"]["name"]
                .as_str()
                .is_some_and(|n| allow.contains(&n))
        });
        // 无头 coding 档瘦身工具描述，直接降低每轮固定 input token 税（不影响桌面端）。
        for v in &mut out {
            let Some(name) = v["function"]["name"].as_str().map(str::to_string) else {
                continue;
            };
            let short = match name.as_str() {
                "read_file" => Some(
                    "Read a UTF-8 text file with line numbers (optional start_line/end_line) or an image file (PNG/JPEG/WebP/GIF) directly for visual inspection.",
                ),
                "search" => Some(
                    "Search file contents by regex/keyword (ripgrep), returning matching lines.",
                ),
                "code_index" => {
                    Some("SQLite FTS5 code index: action=stats|files|symbols|search|sync.")
                }
                "write_file" => {
                    Some("Create or overwrite a UTF-8 text file (creates parent dirs).")
                }
                "edit_file" => {
                    Some("Edit a file by replacing target text (supports atomic batch edits).")
                }
                "shell" => Some(if cfg!(windows) {
                    "Run a Windows command in workspace (cmd or powershell)."
                } else {
                    "Run a bash/sh command in workspace with timeout and process-group kill."
                }),
                "git" => Some("Run a git command in workspace (e.g. status, diff, log)."),
                "todo" => Some("Track task checklist items (optional)."),
                _ => None,
            };
            if let Some(desc) = short {
                v["function"]["description"] = json!(desc);
            }
        }
        return out;
    }
    out.extend(crate::mcp::tool_definitions());
    out.extend(crate::plugin::wasm::tool_definitions());
    out
}

/// 电脑操作总闸（2026-12-05 回到 features.computer）：关 = 工具清单不下发 +
/// 执行拒绝；开关在 设置→通用。共享设置没安装（测试/极早调用）按开处理。
pub(crate) fn computer_enabled() -> bool {
    crate::config::settings::shared_settings()
        .map(|h| h.read().map(|s| s.features.computer).unwrap_or(true))
        .unwrap_or(true)
}

/// 执行工具，返回文本结果；Err 的内容会作为 tool 消息回填给模型（不中断循环）。
pub async fn execute(cfg: &ExecConfig, name: &str, args: &str) -> Result<String, String> {
    execute_one(cfg, name, args).await
}

/// 单个工具的分发。
pub(crate) async fn execute_one(
    cfg: &ExecConfig,
    name: &str,
    args: &str,
) -> Result<String, String> {
    // MCP 动态工具分发（进程隔离自带边界，不走本地沙箱/工作区约束）
    if name.starts_with(crate::mcp::PREFIX) {
        return crate::mcp::call_tool(name, args).await;
    }
    // 017：WASM 插件工具分发（沙箱自带边界；fs_read 宿主函数按本任务钉住的
    // 工作区判界，不走全局根——后台任务运行中切工作区不串界）
    if name.starts_with(crate::plugin::wasm::PREFIX) {
        return crate::plugin::wasm::call_tool(name, args, &cfg.workspace).await;
    }
    match name {
        "read_file" => read_file(&cfg.workspace, args, cfg.max_chars, cfg.fs_unconfined),
        "read_page" => read_page(&cfg.workspace, args, cfg.max_chars, cfg.fs_unconfined),
        "read_skill" => {
            let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
            let name = v
                .get("name")
                .and_then(|x| x.as_str())
                .ok_or("缺少 name 参数")?;
            // 带 ref 读 references/ 单篇；不带读 SKILL.md 全文（生态轮：头部带技能
            // 目录——插件技能的脚本资产要用绝对路径跑）
            match v.get("ref").and_then(|x| x.as_str()) {
                Some(r) => crate::skills::read_ref(name, r),
                None => crate::skills::read_for_agent(name),
            }
        }
        "write_file" => {
            let r = write_file(&cfg.workspace, args, cfg.fs_unconfined);
            if r.is_ok() {
                crate::db::code_index::mark_dirty(&cfg.workspace);
            }
            r
        }
        "edit_file" => {
            let r = edit_file(&cfg.workspace, args, cfg.fs_unconfined);
            if r.is_ok() {
                crate::db::code_index::mark_dirty(&cfg.workspace);
            }
            r
        }
        "search" => search(&cfg.workspace, args, cfg.max_chars, cfg.fs_unconfined),
        "code_index" => code_index::run(cfg.workspace.clone(), args, cfg.max_chars).await,
        "web_fetch" => web_fetch(args, cfg.max_chars).await,
        "web_search" => web_search(args, cfg.max_chars).await,
        "shell" => {
            let r = shell(args, cfg).await;
            if r.is_ok() {
                crate::db::code_index::mark_dirty(&cfg.workspace);
            }
            r
        }
        "git" => {
            let r = git(args, cfg).await;
            if r.is_ok() {
                crate::db::code_index::mark_dirty(&cfg.workspace);
            }
            r
        }
        // 浏览器内核：统一 browser 工具（method 判别，统一命令协议）。
        // Chromium 自带站点隔离即边界，不进 Windows 沙箱；审批门按 method 分级
        // （只读 Safe / 页面操作 Normal，见 core/rules.rs）。
        "browser" => crate::browser::command(args, cfg.max_chars).await,
        // 安卓模拟器（截图/点击/装 APK；2026-11-22 轮）。同 browser：method 判别，
        // 审批门按 method 分级（core/rules.rs），插件停用时 definitions 已下架+此处拒绝。
        "android" => {
            if !crate::android::android_enabled() {
                return Err(crate::android::ANDROID_OFF_MSG.to_string());
            }
            crate::android::execute(args, cfg.max_chars, &cfg.workspace).await
        }
        // 操作电脑（截图/键鼠/窗口；2026-10-20 第 4 轮）
        "computer" => {
            // 电脑操作总闸（2026-12-05 回到 设置→通用 的功能开关）：关着时工具清单里也没有它，
            // 这里再拦一次——模型从历史上下文/批量步骤里硬调也拒绝。
            if !computer_enabled() {
                return Err(
                    "电脑操作当前是关闭状态（请到 设置 → 通用 打开「允许Pawch操控电脑」）。需要的话请用户先打开再试。".into(),
                );
            }
            crate::computer::execute(args, cfg.max_chars).await
        }
        // 本应用自身状态（只读）：路径/版本/功能开关/数量/环境，一次拿全
        "self_status" => self_status::run(cfg),
        // 2026-10-03 agent 自改设置：读/改 settings.json（分级与红线见 core/rules.rs）
        "settings" => settings::run(args).await,
        // 2026-10-04 放开权限轮：第三方插件信任交给 agent（先审后装，force 必问）
        "plugin" => plugin::run(args).await,
        // 2026-10-03：操作本应用界面（开/关侧栏面板标签，走 /api/ui/events 事件流）
        "auto" => auto::run(args).await,
        // 2026-10-03：技能建/改/删正门（复用 skills::save/delete，模型不用找文件）
        "skill" => skill::run(args).await,
        // 2026-10-03：会话管理（new/open/rename/fork/delete/pin/archive，事件驱动前端）
        "session" => session::run(args).await,
        // 2026-10-08：记忆库检索（search/recent/similar/read，全部只读）
        "memory" => memory::run(args).await,
        // 2026-11-03：任务清单（ZCode TodoWrite 同款，整表替换，渲染进对话流）
        "todo" => todo::run(args).await,
        // 异步后台任务管理（list / status / logs / kill）
        "task" => task::run(args).await,
        // 2026-11-03：阻塞式提问（ZCode AskUserQuestion 同款，挂起等用户决策）
        "ask" => ask::run(args, cfg).await,
        other => Err(format!("未知工具: {other}")),
    }
}

/// 供服务层复用（组件总线写操作）：在工作区内写一个相对路径的文件。
/// 边界与 write_file 工具一致——越界硬拦、512KB 上限、原子写。
pub fn write_workspace_relative(rel: &str, content: &str) -> Result<usize, String> {
    if content.len() > MAX_FILE_BYTES {
        return Err(format!("内容过大（{} 字节，上限 512KB）", content.len()));
    }
    let full = resolve_in_workspace(&workspace_root(), rel, false, false)?;
    crate::fsx::write_atomic_str(&full, content).map_err(|e| format!("写文件失败: {e}"))?;
    Ok(content.len())
}

/// 供服务层复用（文件预览/图片直出/目录列举）：把工作区相对路径解析成绝对路径，
/// 工作区边界与沙箱档照旧硬拦（rel 为空 = 工作区根，目录列举用）。
/// 绝对路径在主目录或任一额外根内也放行（多文件夹项目：额外根里的文件用绝对路径寻址）。
pub fn resolve_workspace_path(rel: &str) -> Result<PathBuf, String> {
    if rel.trim().is_empty() {
        return Ok(workspace_root());
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        let canon = p
            .canonicalize()
            .map_err(|e| format!("路径不存在或不可访问: {e}"))?;
        let root = workspace_root()
            .canonicalize()
            .map_err(|e| format!("工作目录解析失败: {e}"))?;
        if !path_in_allowed_roots(&canon, &root) {
            return Err(format!("拒绝访问工作目录外的路径: {rel}"));
        }
        return Ok(canon);
    }
    resolve_in_workspace(&workspace_root(), rel, true, false)
}

fn cap(s: &str, max: usize) -> String {
    cap_named("out", s, max)
}

pub(crate) fn cap_named(tool: &str, s: &str, max: usize) -> String {
    // 工具结果统一走头尾压缩；达到正常工具结果阈值（>= 1000 字符）且发生截断（字符或行数超限）时，
    // 把完整原文按内容寻址落盘到 tool-outputs/{tool}-{hash}.txt 并在省略标记中附上路径与行号区间。
    if max >= 1000 {
        crate::context::compress_tool_output(tool, s, max, &crate::storage::tool_outputs_dir())
    } else {
        crate::context::compress(s, max)
    }
}

/// 自改闸（2026-10-03 定为 B/A/A/A；2026-12-05 插件瘦身后改为通用页开关）：
/// 所有「改自身」动作要求 设置→通用 里的「允许Pawch调整自身界面和设置」开关打开；读（settings get / skill list /
/// ui list_panels / session list）不闸。关着时给人话指路（Q4=A 口头引导，
/// agent 不能自己开自己的闸）。放行后的审批仍走原档位规则（Q2=A 跟随档位），红线照旧必问（Q3=A）。
pub(crate) fn selfmod_gate() -> Result<(), String> {
    let on = crate::config::settings::shared_settings()
        .map(|h| h.read().map(|s| s.features.self_mod).unwrap_or(false))
        .unwrap_or(false);
    if on {
        return Ok(());
    }
    Err(
        "「允许Pawch调整自身界面和设置」没开，我做不了这件事。请到 设置→通用 把「允许Pawch调整自身界面和设置」开关打开，然后再叫我重做即可。"
            .to_string(),
    )
}

/// 解析路径并做工作目录穿越校验，返回 canonicalize 后的绝对路径。
/// `must_exist=false` 时对不存在的路径校验其父目录（写文件用）。
/// `unconfined=true`（auto/full-access 档）允许绝对路径越出工作区——整台电脑可读写；
/// 只读工具路径解析（read_file / read_page / search）：
/// 在常规工作区边界检查之外，额外放行 Pawch 自己的工具超长输出落盘目录
/// (`storage::tool_outputs_dir()`)，保证即便在只读/沙箱档位下模型也能回查被截断的原文；
/// 写类工具（write_file / edit_file）仍只走 `resolve_in_workspace`，永不放行。
pub(crate) fn resolve_readable_path(
    root: &Path,
    rel: &str,
    unconfined: bool,
) -> Result<PathBuf, String> {
    if !unconfined
        && Path::new(rel).is_absolute()
        && let (Ok(canon), Ok(spill_root)) = (
            Path::new(rel).canonicalize(),
            crate::storage::tool_outputs_dir().canonicalize(),
        )
        && canon.starts_with(&spill_root)
    {
        return Ok(canon);
    }
    resolve_in_workspace(root, rel, true, unconfined)
}

/// read-only / sandbox 档传 false，工作区边界照旧硬拦。
fn resolve_in_workspace(
    root: &Path,
    rel: &str,
    must_exist: bool,
    unconfined: bool,
) -> Result<PathBuf, String> {
    if rel.trim().is_empty() {
        return Err("path 为空".to_string());
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("工作目录解析失败: {e}"))?;
    // 放行档的绝对路径：原样使用，不做工作区归属检查（相对路径仍以工作区为基准）
    if unconfined && Path::new(rel).is_absolute() {
        if must_exist {
            return Path::new(rel)
                .canonicalize()
                .map_err(|e| format!("路径不存在或不可访问: {e}"));
        }
        let parent = Path::new(rel).parent().ok_or("路径无父目录")?.to_path_buf();
        std::fs::create_dir_all(&parent).map_err(|e| format!("创建父目录失败: {e}"))?;
        return Ok(Path::new(rel).to_path_buf());
    }
    let full = root.join(rel);
    if must_exist {
        let canon = full
            .canonicalize()
            .map_err(|e| format!("路径不存在或不可访问: {e}"))?;
        if !unconfined && !path_in_allowed_roots(&canon, &root) {
            return Err(format!("拒绝访问工作目录外的路径: {rel}"));
        }
        Ok(canon)
    } else {
        // 校验先行、副作用殿后（审计 06）：先把 rel 词汇规范化、完成工作区归属检查，
        // 通过了才允许 create_dir_all——旧实现「先建父目录再校验」，越界路径会在工作区
        // 外残留空目录。canonicalize 不认不存在的段，所以向上找最深的已存在祖先做真实
        // 解析（junction 只可能存在于已存在段，不存在的尾段词汇拼接即真实路径）。
        let absolute = Path::new(rel).is_absolute();
        let mut parts: Vec<std::ffi::OsString> = Vec::new();
        let mut escapes: usize = 0;
        let base: PathBuf = if absolute {
            // confined 绝对路径：多文件夹项目（2026-11-04）写额外根要用绝对路径，
            // 放行与否交给下面真实解析后的 in_allowed_roots 硬拦；`..` 词汇归一，
            // 越过盘根直接拒绝（unconfined 的绝对路径已在上面提前返回）
            let mut stem = PathBuf::new();
            for seg in Path::new(rel).components() {
                match seg {
                    std::path::Component::Prefix(p) => stem.push(p.as_os_str()),
                    std::path::Component::RootDir => stem.push(std::path::MAIN_SEPARATOR_STR),
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        if parts.pop().is_none() {
                            return Err(format!("路径越出文件系统根: {rel}"));
                        }
                    }
                    std::path::Component::Normal(n) => parts.push(n.to_os_string()),
                }
            }
            stem
        } else {
            for seg in Path::new(rel).components() {
                match seg {
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        if parts.pop().is_none() {
                            escapes += 1;
                        }
                    }
                    std::path::Component::Normal(n) => parts.push(n.to_os_string()),
                    // 带前缀等怪组件在 confined 相对路径里一律拒绝
                    _ => return Err(format!("路径含非法组件: {rel}")),
                }
            }
            if escapes > 0 && !unconfined {
                return Err(format!("拒绝访问工作目录外的路径: {rel}"));
            }
            root.ancestors()
                .nth(escapes)
                .ok_or_else(|| format!("路径越出文件系统根: {rel}"))?
                .to_path_buf()
        };
        let target = parts.iter().fold(base, |acc, seg| acc.join(seg));
        // 向上找最深的已存在祖先：已存在前缀里可能藏 junction，必须 canonicalize 真实解析
        let mut anc = target;
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        while !anc.exists() {
            match (anc.file_name(), anc.parent()) {
                (Some(name), Some(p)) if !name.is_empty() => {
                    tail.push(name.to_os_string());
                    anc = p.to_path_buf();
                }
                _ => return Err(format!("路径无法解析: {rel}")),
            }
        }
        let canon_anc = anc
            .canonicalize()
            .map_err(|e| format!("父目录解析失败: {e}"))?;
        let canon = tail.iter().rev().fold(canon_anc, |acc, seg| acc.join(seg));
        if !unconfined && !path_in_allowed_roots(&canon, &root) {
            return Err(format!("拒绝访问工作目录外的路径: {rel}"));
        }
        if let Some(parent) = canon.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败: {e}"))?;
        }
        Ok(canon)
    }
}

/// 一条搜索结果。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SearchHit {
    title: String,
    url: String,
    snippet: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SandboxConfig;

    fn init_logger() {
        static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        ONCE.get_or_init(|| {
            let dir = std::env::temp_dir().join("agent-test-logs");
            let _ = crate::observability::init(
                &dir,
                "tools.jsonl",
                format!("tools-{}", uuid::Uuid::new_v4()),
            );
        });
    }

    fn cfg() -> ExecConfig {
        ExecConfig {
            sandbox: SandboxConfig::default(),
            max_chars: 8000,
            unsandboxed: false,
            fs_unconfined: false,
            cpu_percent: 0,
            workspace: workspace_root(),
            cancel: None,
            ask: None,
        }
    }

    /// 审计 05：ExecConfig.workspace 钉住的工作区优先于全局——后台任务跑到一半
    /// 用户切换工作区，任务的文件操作仍落在自己触发时的那个工作区，不被拽走
    #[tokio::test]
    async fn tools_use_pinned_workspace_not_global() {
        init_logger();
        let pinned = std::env::temp_dir().join(format!("agent-ws-pinned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pinned);
        std::fs::create_dir_all(&pinned).unwrap();
        // 2026-10-04：原实现会 set_workspace_root 切全局再还原——并发跑时把别的测试
        // 的工作区根拽走/提前还原，是全量偶发 FAILED 的源头。钉住语义本身只依赖
        // ExecConfig.workspace，不碰全局同样能证：写读全落 pinned、与全局根无关。
        let mut c = cfg();
        c.workspace = pinned.clone();
        let r = execute(
            &c,
            "write_file",
            r#"{"path":"pinned.txt","content":"钉住"}"#,
        )
        .await;
        assert!(r.is_ok(), "{r:?}");
        assert!(
            pinned.join("pinned.txt").is_file(),
            "文件必须落在钉住的工作区"
        );
        assert!(
            !workspace_root().join("pinned.txt").exists(),
            "不许落到全局工作区"
        );
        let r = execute(&c, "read_file", r#"{"path":"pinned.txt"}"#).await;
        assert_eq!(r.unwrap(), "1| 钉住");
        let _ = std::fs::remove_dir_all(&pinned);
    }

    #[tokio::test]
    async fn write_read_roundtrip_and_traversal() {
        init_logger();
        // 正常写入（含自动建父目录）+ 读回
        let r = execute(
            &cfg(),
            "write_file",
            r#"{"path":".p4-test/sub/x.txt","content":"hello-p4"}"#,
        )
        .await;
        assert!(
            r.as_deref().unwrap_or("").contains("hello-p4") || r.is_ok(),
            "{r:?}"
        );
        let r = execute(&cfg(), "read_file", r#"{"path":".p4-test/sub/x.txt"}"#).await;
        assert_eq!(r.unwrap(), "1| hello-p4");
        // 越界拒绝
        let r = execute(
            &cfg(),
            "write_file",
            r#"{"path":"../outside.txt","content":"x"}"#,
        )
        .await;
        assert!(
            r.is_err() && r.unwrap_err().contains("拒绝"),
            "越界应被拒绝"
        );
        let r = execute(&cfg(), "read_file", r#"{"path":"C:\\Windows\\win.ini"}"#).await;
        assert!(r.is_err(), "绝对路径越界应被拒绝");
        std::fs::remove_dir_all(workspace_root().join(".p4-test")).ok();
    }

    /// 多文件夹项目（2026-11-04）：额外根与主目录同权限——额外根内绝对路径读/写放行
    ///（写走 must_exist=false 的新绝对路径分支），根外照拒。这是所有文件工具共用的唯一闸。
    #[tokio::test]
    async fn extra_workspace_roots_allow_absolute_paths() {
        init_logger();
        let ws = std::env::temp_dir().join(format!("agent-ws-extra-{}", std::process::id()));
        let extra =
            std::env::temp_dir().join(format!("agent-ws-extra-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ws);
        let _ = std::fs::remove_dir_all(&extra);
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("note.txt"), "hello extra").unwrap();
        let old_root = set_workspace_root(&ws);
        let old_extra = workspace_extra_roots();
        set_workspace_extra_roots(vec![extra.clone()]);
        // 读：额外根内绝对路径放行
        let got = resolve_workspace_path(&extra.join("note.txt").display().to_string())
            .expect("额外根内读取应放行");
        assert_eq!(std::fs::read_to_string(&got).unwrap(), "hello extra");
        // 写：额外根内不存在的新路径放行（自动建父目录）
        let target = extra.join("made").join("out.txt");
        let r = execute(
            &cfg(),
            "write_file",
            &json!({ "path": target.display().to_string(), "content": "x" }).to_string(),
        )
        .await;
        assert!(r.is_ok(), "额外根内写入应放行: {r:?}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "x");
        // 根外照拒（temp 根下的无关文件）
        let outside = std::env::temp_dir().join(format!(
            "agent-ws-definitely-outside-{}.txt",
            std::process::id()
        ));
        assert!(
            resolve_workspace_path(&outside.display().to_string()).is_err(),
            "额外根之外照拒"
        );
        set_workspace_root(&old_root);
        set_workspace_extra_roots(old_extra);
        let _ = std::fs::remove_dir_all(&ws);
        let _ = std::fs::remove_dir_all(&extra);
    }

    #[tokio::test]
    async fn traversal_rejection_leaves_no_dirs_outside() {
        init_logger();
        // 审计 06：越界路径必须在任何 create_dir_all 之前被拒——旧实现先建父目录再校验，
        // 拒绝后工作区外残留空目录。默认工作区 = 工程根，../ 落在其父目录。
        let residue = workspace_root().parent().unwrap().join("audit06-residue");
        std::fs::remove_dir_all(&residue).ok();
        let r = execute(
            &cfg(),
            "write_file",
            r#"{"path":"../audit06-residue/deep/x.txt","content":"x"}"#,
        )
        .await;
        assert!(
            r.is_err() && r.unwrap_err().contains("拒绝"),
            "越界应被拒绝"
        );
        assert!(
            !residue.exists(),
            "越界拒绝后不得在工作区外残留目录: {}",
            residue.display()
        );
        // 工作区内不存在的多级路径照常自动建父目录（正常路径行为不回归）
        let r = execute(
            &cfg(),
            "write_file",
            r#"{"path":".audit06/inner/x.txt","content":"ok"}"#,
        )
        .await;
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(
            std::fs::read_to_string(
                workspace_root()
                    .join(".audit06")
                    .join("inner")
                    .join("x.txt")
            )
            .unwrap(),
            "ok"
        );
        std::fs::remove_dir_all(workspace_root().join(".audit06")).ok();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn junction_escape_rejected() {
        init_logger();
        // 审计 06 的存在段变体：已存在的 junction 把路径真实引到工作区外，
        // 校验必须 canonicalize 已存在前缀才能抓到（词汇 starts_with 抓不到）
        let link = workspace_root().join(".audit06-link");
        let outside = workspace_root()
            .parent()
            .unwrap()
            .join("audit06-junction-target");
        std::fs::remove_dir_all(&link).ok();
        std::fs::create_dir_all(&outside).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .status()
            .unwrap();
        assert!(st.success(), "mklink /J 应成功（无需特权）");
        let r = execute(
            &cfg(),
            "write_file",
            r#"{"path":".audit06-link/x.txt","content":"x"}"#,
        )
        .await;
        assert!(
            r.is_err() && r.unwrap_err().contains("拒绝"),
            "经 junction 越界必须被拒绝"
        );
        assert!(!outside.join("x.txt").exists(), "junction 外不得写入文件");
        std::fs::remove_dir_all(&link).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    // —— fs_unconfined（auto / full-access 档）放行绝对路径读写整台电脑 ——
    #[tokio::test]
    async fn fs_unconfined_reaches_outside_workspace() {
        init_logger();
        let outside = std::env::temp_dir().join("p19-unconfined-probe.txt");
        std::fs::write(&outside, "outside-ok").ok();
        let path = outside.to_string_lossy().replace('\\', "/");
        let args = format!(r#"{{"path":"{path}"}}"#);
        let wargs = format!(r#"{{"path":"{path}","content":"p19-write"}}"#);

        // 放行档：工作区外绝对路径可读可写
        let mut c = cfg();
        c.fs_unconfined = true;
        let r = execute(&c, "read_file", &args).await;
        assert_eq!(r.unwrap(), "1| outside-ok", "放行档应可读工作区外文件");
        let r = execute(&c, "write_file", &wargs).await;
        assert!(r.is_ok(), "放行档应可写工作区外文件: {r:?}");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "p19-write");

        // 收紧回 read-only / sandbox 档：同一绝对路径被硬拦
        let r = execute(&cfg(), "read_file", &args).await;
        assert!(
            r.is_err() && r.unwrap_err().contains("拒绝"),
            "收紧行后越界应被拒绝"
        );
        std::fs::remove_file(&outside).ok();
    }

    #[tokio::test]
    async fn edit_file_unique_replace_and_failure_hints() {
        init_logger();
        // 全局工作区会被别的用例（http_tests 切工作区）并发改掉：本条自己钉住临时根，
        // 不用全局 workspace_root()，否则并行跑时文件会建到别人目录里（2026-11-05 实测偶发红）。
        let root = std::env::temp_dir().join(format!("pawch-edit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).ok();
        let dir = root.join(".p16-test-edit");
        let cfg = ExecConfig {
            workspace: root.clone(),
            ..cfg()
        };
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(dir.join("a.txt"), "alpha_one\nbeta_two\ngamma_three\n").ok();

        // 唯一替换：内容正确落盘，结果带处数与行号
        let r = execute(
            &cfg,
            "edit_file",
            r#"{"path":".p16-test-edit/a.txt","old_string":"beta_two","new_string":"BETA_TWO"}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("1 处替换") && r.contains("第 2 行"), "{r}");
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "alpha_one\nBETA_TWO\ngamma_three\n"
        );

        // 未命中：拒绝并带定位提示（首行「gamma_three」在文件第 3 行）
        let e = execute(&cfg, "edit_file", r#"{"path":".p16-test-edit/a.txt","old_string":"gamma_three\nnope_tail","new_string":"x"}"#).await.unwrap_err();
        assert!(e.contains("未命中") && e.contains("第 3 行附近"), "{e}");

        // 不唯一：要求加长上下文；replace_all 放行
        std::fs::write(dir.join("b.txt"), "dup\ndup\n").ok();
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":".p16-test-edit/b.txt","old_string":"dup","new_string":"D"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("不唯一") && e.contains("2 次"), "{e}");
        let r = execute(&cfg, "edit_file", r#"{"path":".p16-test-edit/b.txt","old_string":"dup","new_string":"D","replace_all":true}"#).await.unwrap();
        assert!(r.contains("2 处替换"), "{r}");
        assert_eq!(
            std::fs::read_to_string(dir.join("b.txt")).unwrap(),
            "D\nD\n"
        );

        // 空 old_string / 新旧相同：直接拒绝（不做猜测）
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":".p16-test-edit/a.txt","old_string":"","new_string":"x"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("为空"), "{e}");
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":".p16-test-edit/a.txt","old_string":"alpha","new_string":"alpha"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("无需修改"), "{e}");

        // 越界与目录：拒绝（不存在的外界路径先被「路径不存在」拦下；真实存在的外部文件走「拒绝」分支）
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":"../outside.txt","old_string":"a","new_string":"b"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("路径不存在") || e.contains("拒绝"), "{e}");
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":"C:\\Windows\\win.ini","old_string":"a","new_string":"b"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("拒绝"), "{e}");
        let e = execute(
            &cfg,
            "edit_file",
            r#"{"path":".p16-test-edit","old_string":"a","new_string":"b"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("目录"), "{e}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn edit_file_tolerates_lf_old_string_on_crlf_file() {
        init_logger();
        let dir = workspace_root().join(".p16-test-edit-crlf");
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(dir.join("c.txt"), "one\r\ntwo\r\nthree\r\n").ok();
        // 文件纯 CRLF、old_string 按 LF 写：规范化匹配，结果整体保持 CRLF
        let r = execute(&cfg(), "edit_file", r#"{"path":".p16-test-edit-crlf/c.txt","old_string":"two\nthree","new_string":"TWO\nTHREE"}"#).await.unwrap();
        assert!(r.contains("第 2 行"), "{r}");
        assert_eq!(
            std::fs::read_to_string(dir.join("c.txt")).unwrap(),
            "one\r\nTWO\r\nTHREE\r\n"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn edit_file_rejects_oversized_file_and_result() {
        init_logger();
        let dir = workspace_root().join(".p16-test-edit-big");
        std::fs::create_dir_all(&dir).ok();

        // 目标文件超上限：拒绝整文件读入（N2），原文件一字节不动
        let big = "a".repeat(512 * 1024 + 1);
        std::fs::write(dir.join("big.txt"), &big).ok();
        let e = execute(
            &cfg(),
            "edit_file",
            r#"{"path":".p16-test-edit-big/big.txt","old_string":"a","new_string":"b"}"#,
        )
        .await
        .unwrap_err();
        assert!(e.contains("文件过大") && e.contains("512KB"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("big.txt")).unwrap(), big);

        // 编辑结果超上限：拒绝落盘（与 write_file 同一上限）
        std::fs::write(dir.join("grow.txt"), format!("x{}", "z".repeat(200))).ok();
        let payload = format!(
            r#"{{"path":".p16-test-edit-big/grow.txt","old_string":"x","new_string":"{}"}}"#,
            "y".repeat(512 * 1024)
        );
        let e = execute(&cfg(), "edit_file", &payload).await.unwrap_err();
        assert!(e.contains("编辑后") && e.contains("512KB"), "{e}");
        assert_eq!(
            std::fs::read_to_string(dir.join("grow.txt")).unwrap().len(),
            201
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn search_hits_created_file() {
        init_logger();
        // 用独立目录，避免与 write 测试并行时互删素材
        let dir = workspace_root().join(".p4-test-search");
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(dir.join("hay.txt"), "needle_marker_p4 here\nnope\n").ok();
        let r = execute(
            &cfg(),
            "search",
            r#"{"query":"needle_marker_p4","path":".p4-test-search"}"#,
        )
        .await;
        assert!(r.unwrap().contains("needle_marker_p4"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 搜索页解析（离线夹具）：Bing 的 b_algo 块、DDG 的 result__a/跳转链接还原、实体解码。
    #[test]
    fn web_search_parsers_extract_hits() {
        // Bing：块内 <h2> 拿标题与链接，b_lineclamp 拿摘要（含 &ensp; 与 &#0183; 这类实体）
        let bing = r#"
        <li class="b_algo" data-id iid=SERP.1><h2><a href="https://rust-lang.org/">Rust Programming &amp; Language</a></h2>
        <p class="b_lineclamp2">Rust is <b>fast</b>: no runtime.&ensp;&#0183;&ensp;Memory safe.</p></li>
        <li class="b_algo" data-id iid=SERP.2><h2><a href="https://example.com/b">Second</a></h2>
        <p class="b_lineclamp3">Snippet two</p></li>
        "#;
        let hits = parse_bing(bing, 5);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].url, "https://rust-lang.org/");
        assert_eq!(hits[0].title, "Rust Programming & Language");
        assert_eq!(hits[0].snippet, "Rust is fast: no runtime. · Memory safe.");
        assert_eq!(hits[1].url, "https://example.com/b");
        // 上限生效
        assert_eq!(parse_bing(bing, 1).len(), 1);

        // Bing 结果链接是 ck/a 跳转（u=a1<base64url>），要还原成真 URL
        let ck = "https://www.bing.com/ck/a?!&amp;&amp;p=xx&amp;u=a1aHR0cHM6Ly9ydXN0LWxhbmcub3JnL3poLUNOLw&amp;ntb=1";
        assert_eq!(bing_real_url(ck), "https://rust-lang.org/zh-CN/");
        assert_eq!(
            bing_real_url("https://example.com/plain"),
            "https://example.com/plain"
        );

        // DuckDuckGo：result__a 的 href 是 /l/?uddg= 跳转，要还原成真 URL
        let ddg = r#"
        <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&amp;rut=xx">Example &hellip; Title</a>
        <a class="result__snippet" href="https://example.com/a?b=1">Snippet <b>here</b>.</a>
        "#;
        let hits = parse_ddg(ddg, 5);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].url, "https://example.com/a?b=1");
        assert_eq!(hits[0].title, "Example … Title");
        assert_eq!(hits[0].snippet, "Snippet here.");
    }

    /// Bing RSS 解析：真 URL、实体解码、条数上限。
    #[test]
    fn web_search_parses_bing_rss() {
        let xml = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>必应：rust</title>
        <item><title>Rust Programming Language</title><link>https://rust-lang.org/</link><description>Rust is &lt;fast&gt; &amp; safe.</description></item>
        <item><title>Rust 教程 | 菜鸟教程</title><link>https://www.runoob.com/rust/rust-tutorial.html?x=1&amp;y=2</link><description>中文摘要</description></item>
        <item><title>Bad</title><description>没有 link，应被跳过</description></item>
        </channel></rss>"#;
        let hits = parse_bing_rss(xml, 6);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].title, "Rust Programming Language");
        assert_eq!(hits[0].url, "https://rust-lang.org/");
        // 描述里是转义过的 HTML：先解实体再剥标签（和 HTML 版一致）
        assert_eq!(hits[0].snippet, "Rust is & safe.");
        assert_eq!(
            hits[1].url,
            "https://www.runoob.com/rust/rust-tutorial.html?x=1&y=2"
        );
        assert_eq!(parse_bing_rss(xml, 1).len(), 1);
    }

    #[test]
    fn urlencode_and_percent_decode_roundtrip() {
        let raw = "rust 语言 & 中文/符号";
        assert_eq!(urlencode("a b"), "a%20b");
        assert_eq!(urlencode("中文"), "%E4%B8%AD%E6%96%87");
        assert_eq!(percent_decode(&urlencode(raw)), raw);
        // 不完整/非法的百分号序列原样保留，不 panic
        assert_eq!(percent_decode("%zz%"), "%zz%");
    }

    #[tokio::test]
    async fn web_fetch_rejects_non_http() {
        init_logger();
        let r = execute(&cfg(), "web_fetch", r#"{"url":"ftp://example.com"}"#).await;
        assert!(r.is_err() && r.unwrap_err().contains("http"));
    }

    #[tokio::test]
    async fn shell_runs_in_sandbox() {
        init_logger();
        // 宿主起不了受限 token 子进程（托管 runner）时自检跳过，本机照常全量断言
        if let Some(reason) = crate::sandbox::probes::restricted_host_limitation() {
            eprintln!("[skip] shell_runs_in_sandbox：{reason}");
            return;
        }
        let r = execute(&cfg(), "shell", r#"{"command":"echo p4-sandbox-ok"}"#).await;
        let out = r.unwrap();
        assert!(
            out.contains("p4-sandbox-ok") && out.contains("exit=0"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn git_version_runs() {
        init_logger();
        if let Some(reason) = crate::sandbox::probes::restricted_host_limitation() {
            eprintln!("[skip] git_version_runs：{reason}");
            return;
        }
        let r = execute(&cfg(), "git", r#"{"args":"--version"}"#).await;
        assert!(r.unwrap().contains("git version"));
        // push 的拦截归属：工具层不再硬禁（否则 shell 里跑 git push 能绕过，形成两套标准），
        // 统一由 core::rules 判高危 + 逐次审批 —— 判定见 rules::tests::test_git_push_uniform_risk。
    }

    #[tokio::test]
    async fn read_page_paging_and_bounds() {
        init_logger();
        let dir = workspace_root().join(".p5-test-page");
        std::fs::create_dir_all(&dir).ok();
        let body: String = (1..=250).map(|i| format!("line-{i}\n")).collect();
        std::fs::write(dir.join("big.txt"), &body).ok();
        // 第 1 页：200 行
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p5-test-page/big.txt","page":1}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("1/2 页") && r.contains("line-1") && r.contains("line-200"));
        // 第 2 页：50 行
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p5-test-page/big.txt","page":2}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("2/2 页") && r.contains("line-201") && r.contains("line-250"));
        // 页码越界钳到最后页
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p5-test-page/big.txt","page":99}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("2/2 页"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 2026-10-08 修：read_file 无脑整读，GB 级日志/构建产物把进程撑爆。
    /// 现在 >2MB 明确拒（指路 read_page/shell），read_page 流式分页照旧能读。
    #[tokio::test]
    async fn read_file_rejects_huge_file_and_read_page_still_pages() {
        init_logger();
        let dir = workspace_root().join(".p8-test-readbig");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok();
        // 2MB 出头，行数少而单行长——整读该拒、分页该过
        let big_line = "x".repeat(4096);
        let mut body = String::new();
        while body.len() < 2 * 1024 * 1024 + 4096 {
            body.push_str(&big_line);
            body.push('\n');
        }
        std::fs::write(dir.join("huge.log"), &body).ok();
        let e = execute(
            &cfg(),
            "read_file",
            r#"{"path":".p8-test-readbig/huge.log"}"#,
        )
        .await
        .unwrap_err();
        assert!(
            e.contains("文件过大") && e.contains("read_page"),
            "应拒并指路: {e}"
        );
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p8-test-readbig/huge.log","page":1,"page_size":10}"#,
        )
        .await
        .unwrap();
        assert!(
            r.contains("第 1/") && r.contains("本页 1-10 行"),
            "分页头应正确: {}",
            &r[..r.len().min(120)]
        );
        // 空文件与无尾换行文件的语义不变
        std::fs::write(dir.join("empty.txt"), "").ok();
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p8-test-readbig/empty.txt","page":1}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("空文件"));
        std::fs::write(dir.join("notrail.txt"), "a\nb").ok();
        let r = execute(
            &cfg(),
            "read_page",
            r#"{"path":".p8-test-readbig/notrail.txt","page":1}"#,
        )
        .await
        .unwrap();
        assert!(
            r.contains("共 2 行") && r.contains("本页 1-2 行"),
            "无尾换行应算 2 行: {r}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn unsandboxed_inherits_full_env() {
        init_logger();
        // 差分断言：父进程环境里的变量，本机直跑子进程能看到（沙箱白名单看不到）
        unsafe { std::env::set_var("PAWCH_AGENT_P4_UNSAFE_MARKER", "local-run-ok") };
        let mut c = cfg();
        c.unsandboxed = true;
        let r = execute(
            &c,
            "shell",
            r#"{"command":"echo %PAWCH_AGENT_P4_UNSAFE_MARKER%"}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("local-run-ok"), "本机直跑应继承完整环境: {r}");

        let r2 = execute(
            &cfg(),
            "shell",
            r#"{"command":"echo %PAWCH_AGENT_P4_UNSAFE_MARKER%"}"#,
        )
        .await;
        let out2 = r2.unwrap();
        assert!(
            !out2.contains("local-run-ok"),
            "沙箱模式不得泄漏父环境变量: {out2}"
        );
    }

    #[test]
    fn bundled_zip_candidates_cover_known_layouts() {
        let cands = bundled_zip_candidates();
        assert!(!cands.is_empty(), "至少应有 exe 相对布局候选");
        let norm: Vec<String> = cands
            .iter()
            .map(|p| p.to_string_lossy().replace('/', "\\"))
            .collect();
        assert!(
            norm.iter().any(|p| p.ends_with("tools\\git-runtime.zip")),
            "打包布局（exe 同级 tools\\git-runtime.zip）应在候选里: {norm:?}"
        );
        assert!(
            norm.iter().any(|p| p.ends_with("runtime\\git-runtime.zip")),
            "开发布局（上两级 runtime\\git-runtime.zip）应在候选里: {norm:?}"
        );
    }

    #[test]
    fn bundled_runtime_dir_is_under_localappdata() {
        if std::env::var("LOCALAPPDATA")
            .map(|s| s.is_empty())
            .unwrap_or(true)
        {
            return; // 无 LOCALAPPDATA 的环境跳过
        }
        let d = bundled_runtime_dir().expect("有 LOCALAPPDATA 就应有运行时目录");
        // 缓存归数据目录（2026-11-02）：<data>/cache/git；旧位置（改名前后）兼容复用
        let ok = d.ends_with(Path::new("cache").join("git"))
            || d.ends_with(Path::new("pawch-agent").join("runtime").join("git"))
            || d.ends_with(Path::new("agent").join("runtime").join("git"));
        assert!(ok, "{d:?}");
    }

    #[test]
    fn extract_zip_roundtrip_with_system_tar() {
        let dir = std::env::temp_dir().join(format!("agent-zip-{}", uuid::Uuid::new_v4()));
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("hello.txt"), b"hi").unwrap();
        let zip = dir.join("t.zip");
        // 用系统 tar 造一个 zip（造不出来=环境无 bsdtar，直接跳过，不算失败）
        let tar = std::env::var("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32").join("tar.exe"))
            .unwrap_or_else(|_| PathBuf::from("tar.exe"));
        let made = std::process::Command::new(&tar)
            .arg("-a")
            .arg("-cf")
            .arg(&zip)
            .arg("-C")
            .arg(&src)
            .arg(".")
            .output();
        match made {
            Ok(o) if o.status.success() && zip.is_file() => {}
            _ => {
                let _ = std::fs::remove_dir_all(&dir);
                return; // 环境不支持则跳过
            }
        }
        let dest = dir.join("out");
        extract_zip(&zip, &dest).expect("解压应成功");
        assert!(dest.join("hello.txt").is_file(), "解压后应能看到文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_git_lazy_extract_end_to_end() {
        // 用随包携带的真实 MinGit zip（开发机上有；干净克隆里没有就跳过）
        let zip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("runtime")
            .join("git-runtime.zip");
        if !zip.is_file() {
            return;
        }
        let rt = std::env::temp_dir().join(format!("agent-git-rt-{}", uuid::Uuid::new_v4()));
        // 第一次：应解压并找到 git.exe
        let found = ensure_bundled_git_at(&rt, &[zip]).expect("应能从随包 zip 解压出 git.exe");
        assert!(found.is_file(), "{found:?}");
        // 第二次：运行时目录已有，应直接复用（zips 传空也能命中）
        let again = ensure_bundled_git_at(&rt, &[]).expect("第二次应复用已解压目录");
        assert!(again.is_file(), "{again:?}");
        let _ = std::fs::remove_dir_all(&rt);
    }

    // —— 2026-10-03 自改插件闸（Phase 0 口径补测试）：关着全拒+人话指路，开着放行 ——
    #[test]
    fn selfmod_gate_blocks_when_plugin_off_and_passes_when_on() {
        use crate::config::settings::{install_shared_settings, shared_settings};
        use std::sync::{Arc, RwLock};
        // shared_settings 是进程级 OnceLock：已被别的测试装过就不抢（未来并行装载时静默跳过）
        if shared_settings().is_some() {
            return;
        }
        let h = Arc::new(RwLock::new(crate::config::settings::Settings::default()));
        install_shared_settings(h.clone());
        // 关：拒，且指路「设置→通用」开「允许Pawch调整自身界面和设置」（Q4=A 口头引导，不许 agent 自开闸）
        h.write().unwrap().features.self_mod = false;
        let e = selfmod_gate().unwrap_err();
        assert!(
            e.contains("允许Pawch调整自身界面和设置") && e.contains("设置→通用"),
            "{e}"
        );
        // 开：放行（放行后的审批仍走档位规则，这里只验闸本身）
        h.write().unwrap().features.self_mod = true;
        assert!(selfmod_gate().is_ok());
        // 收尾留回与 prod 默认一致（self_mod 默认 true），别给并行读者留非默认态
        h.write().unwrap().features.self_mod = true;
    }

    #[tokio::test]
    async fn with_workspace_isolates_concurrent_tasks() {
        let a = std::env::temp_dir().join("pawch-ws-iso-a");
        let b = std::env::temp_dir().join("pawch-ws-iso-b");
        let t1 = tokio::spawn(with_workspace(a.clone(), async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            workspace_root()
        }));
        let t2 = tokio::spawn(with_workspace(b.clone(), async move {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            workspace_root()
        }));
        assert_eq!(t1.await.unwrap(), a);
        assert_eq!(t2.await.unwrap(), b);
    }

    #[test]
    fn spilled_tool_output_is_readable_but_not_writable_in_confined_mode() {
        let ws = std::env::temp_dir().join(format!("agent-spill-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let spill_dir = crate::storage::tool_outputs_dir();
        std::fs::create_dir_all(&spill_dir).unwrap();
        let spill_file = spill_dir.join(format!("test-spill-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&spill_file, "line1\nline2\nline3\n").unwrap();
        let path_str = spill_file.to_string_lossy().to_string();

        // confined (unconfined=false) 下：read_file / read_page 允许回读落盘文件
        let resolved =
            resolve_readable_path(&ws, &path_str, false).expect("应允许只读回查落盘原文");
        assert_eq!(resolved, spill_file.canonicalize().unwrap());

        // confined 下：write_file 走的 resolve_in_workspace 仍必须拒绝
        let write_err = resolve_in_workspace(&ws, &path_str, false, false)
            .expect_err("写类工具绝不能修改 tool-outputs 目录");
        assert!(write_err.contains("拒绝访问工作目录外"), "{write_err}");

        let _ = std::fs::remove_file(&spill_file);
        let _ = std::fs::remove_dir_all(&ws);
    }
}
