//! 工具系统（总架构 §5）—— 注册表 + 18 个内置工具。
//!
//! 审批策略（read-only/auto/full-access）在核心循环按 danger_level + rules 判定，工具层只管执行。
//! shell 是阻塞的沙箱调用，包在 spawn_blocking 里。

use std::{
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
};

use serde_json::{Value, json};

use crate::config::SandboxConfig;

mod code_index;
pub(crate) mod fs;
mod git;
mod index;
mod manage;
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
            description: "读取工作目录内一个 UTF-8 文本文件（默认带行号 `行号| 内容`，支持 start_line/end_line 切片，大文件用 page/page_size 流式分页，不要一次全读）或图片文件（PNG/JPEG/WebP/GIF，模型支持视觉时直接看图，图片会忽略行号与分页参数）。路径相对于工作目录根；自动/完全访问档下也接受绝对路径。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "要读取的文件路径（相对工作目录，如 README.md 或 src/main.rs；自动/完全访问档可为绝对路径）" },
                    "start_line": { "type": "integer", "description": "可选：起始行号（从 1 开始，闭区间；与 page 互斥）" },
                    "end_line": { "type": "integer", "description": "可选：结束行号（从 1 开始，闭区间）" },
                    "page": { "type": "integer", "description": "可选：大文件流式翻页页码（从 1 开始；大文件优先用它）" },
                    "page_size": { "type": "integer", "description": "可选：每页行数（配合 page 使用，默认 200，上限 1000）" }
                },
                "required": ["path"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "write_file",
            description: "在工作目录内创建/覆盖一个 UTF-8 文本文件（自动创建父目录）。自动/完全访问档下也接受绝对路径写工作区外（完全访问静默，自动档按高危先询问）；只读档对写操作逐次询问。【大文件必须分块】content 单次控制在 6KB 以内：先写第一块（文件末尾留占位标记如 <!--PART2-->），再用 edit_file 把占位标记替换成「下一块内容 + 新占位标记」逐块续写，避免打满输出长度导致参数截断。",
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
            description: "在工作目录内一个文本文件里做局部替换（改大文件、改几行时优先用它，不要用 write_file 重写全文）。支持单处替换（old_string + new_string）或原子批量替换（edits 数组，全部校验通过后一次性落盘）。匹配三级容错：精确匹配（含纯 CRLF 容错）→ 忽略行尾空白匹配 → 多行唯一缩进归一化匹配（自动对齐目标缩进）。成功后返回改动点附近带行号预览。自动/完全访问档下也接受绝对路径。",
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
            name: "index",
            description: "工作区代码检索与索引统一入口：action=grep（默认）按正则/关键字搜索文件内容（ripgrep 优先，支持 context_lines/before_lines/after_lines 0–100 与 glob，自动/完全访问档 path 可为绝对路径）；action=files 按路径/后缀/语言找文件；action=symbols 按名称查函数/结构体/类/接口定义及行号；action=fts 走 SQLite FTS5 按相关度全文检索；action=stats 看仓库文件数/语言分布/符号数；action=sync 刷新代码索引（force=true 全量重建）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["grep", "files", "symbols", "fts", "stats", "sync"], "description": "操作类型：grep（默认）=正文正则/关键字搜索；files=按路径/后缀/语言找文件；symbols=查符号定义；fts=FTS5 全文检索；stats=仓库概览；sync=增量/全量同步索引" },
                    "query": { "type": "string", "description": "检索词：grep 为正则或关键字；files 为路径关键字（可空）；symbols 为符号名；fts 为全文检索词" },
                    "path": { "type": "string", "description": "可选：限定子目录或文件（grep 自动/完全访问档可为绝对路径；symbols/fts 为相对子目录前缀）" },
                    "context_lines": { "type": "integer", "description": "可选（grep）：命中前后各附带多少行上下文（0–100）" },
                    "before_lines": { "type": "integer", "description": "可选（grep）：命中前附带行数（0–100）" },
                    "after_lines": { "type": "integer", "description": "可选（grep）：命中后附带行数（0–100）" },
                    "glob": { "type": "string", "description": "可选（grep）：文件通配符过滤（如 *.rs / src/**/*.svelte）" },
                    "max_matches": { "type": "integer", "description": "可选（grep）：单文件最多返回命中数（默认 50，上限 200）" },
                    "ext": { "type": "string", "description": "可选（files）：文件后缀过滤，如 rs / ts / py" },
                    "lang": { "type": "string", "description": "可选（files）：语言过滤，如 rust / typescript / python / go" },
                    "kind": { "type": "string", "description": "可选（symbols）：符号类别，如 fn / struct / enum / trait / class / interface / type / mod / const / method" },
                    "limit": { "type": "integer", "description": "可选（files/symbols/fts）：最多返回条数（默认 30）" },
                    "force": { "type": "boolean", "description": "可选（sync）：是否强制全量重建（默认 false）" }
                }
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "shell",
            description: if cfg!(windows) {
                "在沙箱中执行一条 Windows 命令（工作目录=当前任务工作区根，含 git 命令：如 git status / git diff / git log，高危 git 子命令按风险分级走审批）。默认走 cmd /C；多行脚本、管道筛选、中文路径或嵌套引号优先传 shell=\"powershell\"（底层已自动走 -EncodedCommand 并内置 UTF-8 编码与 $ProgressPreference='SilentlyContinue'，直接写核心命令即可）。【Windows 严禁把 Unix 命令当本机命令用】禁止在 shell 里写 ls / cat / head / tail / grep / wc——查目录/找文件用 index(action=\"files\")、读文件用 read_file、搜内容用 index(action=\"grep\")。长耗时命令（编译/打包/全量测试/下载）可传 background=true 转后台运行，完成后系统会自动唤醒你，无需轮询；起常驻服务（如 npm run dev）传 is_daemon=true。注意：非后台命令结束时拉起的全部进程会被清理——开 GUI 应用用 computer 的 launch。"
            } else {
                "在当前工作区根目录下执行一条 Unix shell 命令（含 git 命令，默认 bash -c，缺失时回退 sh -c）。支持管道、多行脚本、环境变量与标准 POSIX 工具；读文件与搜代码优先用 read_file 与 index。长耗时命令可传 background=true 转后台运行并在完成后自动唤醒，常驻服务传 is_daemon=true。"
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
            name: "todo",
            description: "创建/更新当前会话的任务清单，清单会实时渲染给用户当工作计划。触发：任务需要 3 个以上动作、用户一次给了多个事项（含 1) 2) 3) 编号清单）、或要跨多轮执行/验证时，开工第一件事就建单。**每完成一个小目标就立刻调用一次更新**，把对应项标 completed、并把下一步设为 in_progress（同一时间尽量只有一项进行中，并行子代理除外）；**不要等到所有任务都做完才一次性打勾**；**全部完成后保留清单**，只有计划作废/换新任务时才发空清单清零。每次调用发**完整清单**（整表替换，不是增量）。",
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
        ToolSpec {
            name: "memory",
            description: "记忆两用：检索以前聊过什么 + 往自动记忆 profile.md 写条目。检索：search 配 query（语义+关键词混合，跨全部工作区）→ 标题/工作区/时间/命中片段/id；recent 配 limit（默认 10）+可选 workspace（项目名或路径片段）；similar 配 id 找相近会话；read 配 id 读原文。历史记录可能已过时，动手前以当前文件/代码实情为准。写入：write 配 op+section——op=add(text)/replace(match+text)/remove(match)/merge(match，confirm=true 表二次踩坑)；section=prefs/lessons；match 必须一字不差，含敏感信息或超字符上限会被拒。只读档下每次记记忆先问用户。",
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
        ToolSpec {
            name: "subagent",
            description: "异步子代理管理：action=spawn（默认）立即在后台独立会话派发子任务并马上返回 dispatch id，不阻塞父轮（你可以先回复用户或继续其他工作，子代理结束后系统会发 `[系统通知 - 非用户输入]` 自动唤醒你；切勿轮询）；action=stop 按 dispatch/label/all 停止仍在运行的子代理；action=list 查看当前会话派出的子代理状态。父轮取消不会连带取消已在后台跑的子代理。并行派发多个会改代码的子代理时，**强烈建议传 isolation=\"worktree\"** 为每个子代理创建独立 git worktree 避免互相覆盖（无改动自动清理；有改动自动提交并返回分支名与 diff 摘要，不强行合并主工作区）。子代理无 ask 工具且无人值守审批，派发时把目标、边界和完整验证命令写清楚。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["spawn", "stop", "list"], "description": "操作类型：spawn（默认）=后台派发子代理；stop=停止子代理；list=列出子代理状态" },
                    "task": { "type": "string", "description": "spawn 必填：子任务说明（写清目标、范围与验证命令；它看不到父对话历史）" },
                    "label": { "type": "string", "description": "spawn：一句话短标签；stop：按标签子串匹配" },
                    "model": { "type": "string", "description": "spawn 可选：覆盖模型（留空=功能桥接子代理席位，未配跟主渠道）" },
                    "timeout_secs": { "type": "integer", "description": "spawn 可选：整轮超时秒数（0=默认 1800）" },
                    "isolation": { "type": "string", "enum": ["none", "worktree"], "description": "spawn 可选：隔离方式（默认 none；并行修改代码的多个子代理建议传 worktree 独立分支隔离）" },
                    "dispatch": { "type": "string", "description": "stop 可选：精确派发 id" },
                    "all": { "type": "boolean", "description": "stop 可选：true=停本会话派出的全部活跃子代理" },
                    "after_ms": { "type": "integer", "description": "stop 可选：先等多少毫秒再停（0–300000）" }
                }
            }),
            danger_level: 1,
        },
        ToolSpec {
            name: "browser",
            description: "内置浏览器（桌面壳真 WebView2 / 无头 Edge/Chrome，本进程直连 CDP 控制）——一个工具按 method 覆盖全部动作：navigate/preview_file/back/forward/reload/snapshot/click/fill/type/press/scroll/hover/select/check/drag/screenshot/set_viewport/batch/upload_file/get_errors/get_state/element_info/evaluate/page_text/wait_for/get_dialog/handle_dialog/new_tab/close/close_browser/list/activate_tab/capabilities。定位优先级：ref（快照编号，已穿透 Open Shadow DOM 与多层同源 iframe）→ text/label（语义）→ x/y（坐标），并自动带遮挡检测。直接在用户当前可见页操作；播放视频/触发交互必须用真实 click，禁止拿 evaluate 写 setTimeout 循环轮询替代 snapshot/wait_for/get_errors。网页验证优先用本工具：看画面用 screenshot（silent=true 仅内部自检），不要用 computer 截整个桌面；验证工作区 HTML 一律 preview_file{path}。完整纪律：manage(domain=\"skill\", action=\"read\", name=\"browser-use\")。",
            parameters: browser_tool_parameters(),
            danger_level: 1,
        },
        ToolSpec {
            name: "computer",
            description: "操作电脑（仅桌面应用/系统界面；页面在内置浏览器里时，看页面用 browser 的 screenshot，别截整个桌面）。**配置类动作（接 MCP、建技能、改渠道/定时任务）一律走 manage 工具，不要用本工具去设置页点 UI；本工具只做只有 GUI 才能做的桌面操作。** 截屏看屏幕 + 键鼠控制（SendInput）+ 窗口聚焦 + 启动应用。一个工具按 method 覆盖：screenshot 截虚拟屏 PNG（结果内联图片，全图存工作区 screenshots/），配 region={x,y,w,h} 与 scale 可局部放大；cursor/screen_size/windows 只读；**find 按名字找控件（UI Automation）**直接返回精确中心坐标；focus 聚焦窗口；click/move/scroll/drag 鼠标（click 默认返回 2× 局部回执，verify=false 可关）；type 灌文本（支持中文）；key 组合键；launch 按应用名或路径打开独立进程（不受 shell 命令结束清理——开应用用它，别用 shell 的 start/Start-Process）。键鼠动作按会话审批档走闸。",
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
                    "path": { "type": "string", "description": "launch：应用名（如 \"记事本\"、\"Chrome\"）或 .lnk/.exe 完整路径" },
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
            description: "安卓模拟器（「安卓模拟器」插件面板实时可见你操作的同一台设备）。一个工具按 method 覆盖：env 看环境；state 看运行状态；list_avds 列模拟器；start 启动；stop 关机；screenshot 截当前画面 PNG；touch 点击/滑动（x,y 必填，给 x2,y2 为滑动）；key 发 Android keycode（4=返回 3=HOME 187=最近任务）；text 直送 ASCII 文本；clip 设/读剪贴板；ui 拉控件树；tap_text 按控件文本点击；install 装 APK；launch 启动应用；logcat 拉日志；shell 跑 adb shell 命令。模拟器是隔离设备，工作流：start → install → launch → ui/tap_text/screenshot 自测。",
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
            name: "self_status",
            description: "读取 Pawch 自身状态的统一只读账本（按 topic 切片返回，绝不要翻磁盘/源码猜测）：summary（默认：版本、时间、当前工作区、功能开关含 self_mod、各模块数量与当前模型）；workspace（主工作区、额外文件夹、别名）；paths（安装/数据/配置/设置路径及 data_dir 各子目录职责）；settings（完整设置/模型/角色/压缩/工具开关快照，key 只给尾号）；skills（自建技能与插件自带技能清单及参考资料篇数）；plugins（UI 与 WASM 插件启用态/工具/技能）；mcp（已配置与在线 MCP server 及工具列表）；schedules（定时任务清单与上次运行状态）；ui（内置与扩展面板/标签清单及当前界面状态）；sessions（会话清单概览）；usage（当前会话/全局按主对话、媒体理解、上下文压缩、子代理四类拆分的输入/输出/缓存输入/费用/请求数/平均首 token 延迟/平均输出速度/缓存命中率明细）；all（汇总上述全部）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "topic": {
                        "type": "string",
                        "enum": self_status::TOPICS.to_vec(),
                        "description": "可选：查询主题（默认 summary；可选 workspace / paths / settings / skills / plugins / mcp / schedules / ui / sessions / usage / all）"
                    }
                }
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "auto",
            description: "操作本应用自己的界面（只管界面，配置/技能/会话管理走 manage）。语义铁律：「打开/展开」=显示，「收起/关闭/隐藏」=隐藏，不是切换语义；指令含糊先问用户。支持：open_panel/close_panel/list_panels、open_file、open_memory、open_sidebar/close_sidebar、open_terminal/close_terminal、open_settings/close_settings、set_theme、open_tab/close_tab、state（含当前上下文占用 context={projected,window,percent} 与前端 ops 清单）、inject_css（clear=true 清空/append=true 追加/默认覆盖）、fire_event（白名单∪ops 清单非破坏项，破坏类不收）、undo_checkpoint（不可逆，任何档位必问）。除 list_panels/state 外受「允许Pawch调整自身界面和设置」开关闸（见系统提示「自我管理与探索纪律」）。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": ["open_panel", "close_panel", "list_panels", "open_file", "open_memory", "open_sidebar", "close_sidebar", "open_terminal", "close_terminal", "open_settings", "close_settings", "set_theme", "open_tab", "close_tab", "state", "inject_css", "fire_event", "undo_checkpoint"], "description": "界面操作方法" },
                    "name": { "type": "string", "enum": ["trace", "board", "usage", "artifacts", "git", "web"], "description": "面板插件 id（trace/board/usage）或内置标签（artifacts/git/web）" },
                    "side": { "type": "string", "enum": ["left", "right"], "description": "open_sidebar/close_sidebar：left=左侧会话列表边栏，right=右侧面板边栏" },
                    "tab": { "type": "string", "enum": ["general", "appearance", "model", "roles", "tools", "memory", "skills", "mcp", "ext", "schedule"], "description": "open_settings：跳哪个设置页签" },
                    "mode": { "type": "string", "enum": ["dark", "light", "system"], "description": "set_theme：dark/light/system" },
                    "key": { "type": "string", "description": "close_tab：标签 key（artifacts/git/web/ext:usage/file:<路径>）" },
                    "path": { "type": "string", "description": "open_file：要预览的文件路径（工作区相对或绝对）" },
                    "css": { "type": "string", "description": "inject_css：要注入的 CSS 内容" },
                    "append": { "type": "boolean", "description": "inject_css：true=追加到原有手写 CSS 末尾" },
                    "clear": { "type": "boolean", "description": "inject_css：true=清空手写 CSS" },
                    "event": { "type": "object", "description": "fire_event：事件对象（kind 必填）" },
                    "id": { "type": "string", "description": "undo_checkpoint：检查点 id" }
                },
                "required": ["method"]
            }),
            danger_level: 0,
        },
        ToolSpec {
            name: "manage",
            description: "本应用配置与资源的统一管理入口（按 domain + action 分发；所有只读动作不受自改闸，改动类动作受「允许Pawch调整自身界面和设置」开关闸与审批分级）：\n- domain=settings：schema / get / set(patch) / set_config(key,value) / config(op=new|delete,id) / workspace(path) / alias(name,path) / memory(op=reindex)。\n- domain=skill：list / read(name,可选 ref 读参考资料) / save(name,description,content) / delete(name)。\n- domain=plugin：list / install(name,manifest,files) / remove(name) / enable(name) / disable(name)。\n- domain=mcp：list / refresh(name) / save(server) / remove(name)。\n- domain=schedule：list / run(id) / save(task) / delete(id)。\n- domain=session：list / new / open(id) / rename(id,title) / fork(id) / delete(id) / pin(id,on) / archive(id,on)。\n注意：审批档位、API key、全局工具停用表均不可由此工具修改；改配置前先用 domain=settings action=schema 看合法路径。",
            parameters: json!({
                "type": "object",
                "properties": {
                    "domain": { "type": "string", "enum": ["settings", "skill", "plugin", "mcp", "schedule", "session"], "description": "管理域" },
                    "action": { "type": "string", "description": "操作名：settings(schema/get/set/set_config/config/workspace/alias/memory)；skill(list/read/save/delete)；plugin(list/install/remove/enable/disable)；mcp(list/refresh/save/remove)；schedule(list/run/save/delete)；session(list/new/open/rename/fork/delete/pin/archive)" },
                    "patch": { "type": "object", "description": "settings.set：要改的设置键值（顶层键或点号子路径）" },
                    "key": { "type": "string", "description": "settings.set_config：config.toml 键路径（如 agent.max_steps）" },
                    "value": { "description": "settings.set_config：新值" },
                    "op": { "type": "string", "enum": ["new", "delete", "refresh", "reindex"], "description": "settings.config(new/delete) / settings.memory(reindex)" },
                    "id": { "type": "string", "description": "配置 id / 定时任务 id / 会话 id" },
                    "name": { "type": "string", "description": "技能名 / 插件名 / MCP server 名 / 工作区别名" },
                    "path": { "type": "string", "description": "settings.workspace 目标目录 / settings.alias 项目路径" },
                    "ref": { "type": "string", "description": "skill.read 可选：参考资料文件名" },
                    "description": { "type": "string", "description": "skill.save：一句话描述" },
                    "content": { "type": "string", "description": "skill.save：技能正文 markdown" },
                    "title": { "type": "string", "description": "session.rename：新标题" },
                    "on": { "type": "boolean", "description": "session.pin / archive：true=开启，false=取消" },
                    "manifest": { "type": "object", "description": "plugin.install：manifest.json 对象" },
                    "files": { "type": "object", "description": "plugin.install：{相对路径: 文本内容}" },
                    "server": { "type": "object", "description": "mcp.save：MCP server 配置对象（name/transport/command/args/url/enabled 等）" },
                    "task": { "type": "object", "description": "schedule.save：定时任务对象（name/message/cron 或 once_ts/enabled 等）" }
                },
                "required": ["domain", "action"]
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
    let canon = canonical_tool_name(name);
    all().iter().find(|t| t.name == canon)
}

/// 将旧版兼容工具名映射到当前 18 工具体系的规范名（MCP/WASM 等外部工具原样返回）。
pub fn canonical_tool_name(name: &str) -> &str {
    match name {
        "read_page" => "read_file",
        "search" | "code_index" => "index",
        "git" => "shell",
        "subagent_spawn" | "subagent_stop" => "subagent",
        "read_skill" | "settings" | "skill" | "plugin" | "session" => "manage",
        other => other,
    }
}

/// 检查指定工具是否在全局设置中被停用（覆盖 18 内置工具、旧别名以及 MCP/WASM 总开关与单工具名）。
pub fn is_tool_disabled(name: &str) -> bool {
    let canon = canonical_tool_name(name);
    if canon == "computer" && !computer_enabled() {
        return true;
    }
    if canon == "android" && !crate::android::android_enabled() {
        return true;
    }
    crate::config::settings::shared_settings()
        .map(|h| {
            h.read()
                .map(|s| {
                    if name.starts_with(crate::mcp::PREFIX)
                        && s.disabled_tools.iter().any(|t| t == "mcp")
                    {
                        return true;
                    }
                    if name.starts_with(crate::plugin::wasm::PREFIX)
                        && s.disabled_tools.iter().any(|t| t == "wasm")
                    {
                        return true;
                    }
                    s.disabled_tools.iter().any(|t| t == name || t == canon)
                })
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

/// 工具被停用时的清晰拒因。
pub fn disabled_tool_message(name: &str) -> String {
    let canon = canonical_tool_name(name);
    if canon == "computer" && !computer_enabled() {
        return "电脑操作当前是关闭状态（请到 设置 → 工具 启用 computer）。需要的话请用户先打开再试。".into();
    }
    if canon == "android" && !crate::android::android_enabled() {
        return crate::android::ANDROID_OFF_MSG.to_string();
    }
    if name.starts_with(crate::mcp::PREFIX)
        && crate::config::settings::shared_settings()
            .and_then(|h| {
                h.read()
                    .ok()
                    .map(|s| s.disabled_tools.iter().any(|t| t == "mcp"))
            })
            .unwrap_or(false)
    {
        return "MCP 工具总开关已在设置中停用（请到 设置 → 工具 打开后再试）。".into();
    }
    if name.starts_with(crate::plugin::wasm::PREFIX)
        && crate::config::settings::shared_settings()
            .and_then(|h| {
                h.read()
                    .ok()
                    .map(|s| s.disabled_tools.iter().any(|t| t == "wasm"))
            })
            .unwrap_or(false)
    {
        return "插件工具总开关已在设置中停用（请到 设置 → 工具 打开后再试）。".into();
    }
    format!("工具「{name}」已在设置中停用（请到 设置 → 工具 打开后再试）。")
}

/// 发给 OpenAI 兼容请求的 tools 数组（默认含 ask 与 subagent）。
pub fn definitions() -> Vec<Value> {
    definitions_for(true, true)
}

/// 按当前运行上下文生成 tools schema 列表：
/// - 无头/子代理会话（`has_ask = false`）自动剥离 `ask`；
/// - 子代理会话（`has_subagent = false`）自动剥离 `subagent`；
/// - 被用户在「设置 → 工具」停用的内置/MCP/WASM 工具不下发 schema，硬调也会被拒。
pub fn definitions_for(has_ask: bool, has_subagent: bool) -> Vec<Value> {
    let mut out: Vec<Value> = all()
        .iter()
        .filter(|t| {
            if !has_ask && t.name == "ask" {
                return false;
            }
            if !has_subagent && t.name == "subagent" {
                return false;
            }
            !is_tool_disabled(t.name)
        })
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
                    "Read a UTF-8 text file with line numbers (start_line/end_line or page/page_size) or an image file directly.",
                ),
                "index" => Some(
                    "Search & inspect workspace code: action=grep (default regex/ripgrep) | files | symbols | fts | stats | sync.",
                ),
                "write_file" => {
                    Some("Create or overwrite a UTF-8 text file (creates parent dirs).")
                }
                "edit_file" => {
                    Some("Edit a file by replacing target text (supports atomic batch edits).")
                }
                "shell" => Some(if cfg!(windows) {
                    "Run a Windows command in workspace (cmd or powershell; includes git; avoid Unix ls/cat/head/tail/grep/wc)."
                } else {
                    "Run a bash/sh command in workspace (includes git) with timeout and process-group kill."
                }),
                "task" => Some("Manage background shell tasks: action=list|status|logs|kill."),
                "todo" => Some("Track task checklist items (optional)."),
                _ => None,
            };
            if let Some(desc) = short {
                v["function"]["description"] = json!(desc);
            }
        }
        return out;
    }
    out.extend(
        crate::mcp::tool_definitions()
            .into_iter()
            .filter(|v| !v["function"]["name"].as_str().is_some_and(is_tool_disabled)),
    );
    out.extend(
        crate::plugin::wasm::tool_definitions()
            .into_iter()
            .filter(|v| !v["function"]["name"].as_str().is_some_and(is_tool_disabled)),
    );
    out
}

/// 电脑操作总闸（2026-12-05 回到 features.computer）：关 = 工具清单不下发 +
/// 执行拒绝；开关在 设置→通用 与 设置→工具 同步。共享设置没安装（测试/极早调用）按开处理。
pub(crate) fn computer_enabled() -> bool {
    crate::config::settings::shared_settings()
        .map(|h| {
            h.read()
                .map(|s| s.features.computer && !s.disabled_tools.iter().any(|t| t == "computer"))
                .unwrap_or(true)
        })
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
    if is_tool_disabled(name) {
        return Err(disabled_tool_message(name));
    }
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
        "index" => {
            index::run(
                cfg.workspace.clone(),
                args,
                cfg.max_chars,
                cfg.fs_unconfined,
            )
            .await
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
        "browser" => crate::browser::command(args, cfg.max_chars).await,
        "android" => crate::android::execute(args, cfg.max_chars, &cfg.workspace).await,
        "computer" => crate::computer::execute(args, cfg.max_chars).await,
        "self_status" => self_status::run(cfg, args),
        "manage" => manage::run(args).await,
        // 旧工具名向后兼容路由（不下发 schema）
        "settings" => settings::run(args).await,
        "plugin" => plugin::run(args).await,
        "auto" => auto::run(args).await,
        "skill" => skill::run(args).await,
        "session" => session::run(args).await,
        "memory" => memory::run(args).await,
        "todo" => todo::run(args).await,
        "task" => task::run(args).await,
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
        let ws = std::env::temp_dir().join(format!("pawch-readbig-{}", uuid::Uuid::new_v4()));
        let dir = ws.join(".p8-test-readbig");
        let _ = std::fs::remove_dir_all(&ws);
        std::fs::create_dir_all(&dir).ok();
        let mut c = cfg();
        c.workspace = ws.clone();
        // 2MB 出头，行数少而单行长——整读该拒、分页该过
        let big_line = "x".repeat(4096);
        let mut body = String::new();
        while body.len() < 2 * 1024 * 1024 + 4096 {
            body.push_str(&big_line);
            body.push('\n');
        }
        std::fs::write(dir.join("huge.log"), &body).ok();
        let e = execute(&c, "read_file", r#"{"path":".p8-test-readbig/huge.log"}"#)
            .await
            .unwrap_err();
        assert!(
            e.contains("文件过大") && e.contains("page"),
            "应拒并指路: {e}"
        );
        let r = execute(
            &c,
            "read_file",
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
            &c,
            "read_file",
            r#"{"path":".p8-test-readbig/empty.txt","page":1}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("空文件"));
        std::fs::write(dir.join("notrail.txt"), "a\nb").ok();
        let r = execute(
            &c,
            "read_file",
            r#"{"path":".p8-test-readbig/notrail.txt","page":1}"#,
        )
        .await
        .unwrap();
        assert!(
            r.contains("共 2 行") && r.contains("本页 1-2 行"),
            "无尾换行应算 2 行: {r}"
        );
        let _ = std::fs::remove_dir_all(&ws);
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

    #[test]
    fn builtin_registry_has_exact_18_tools_and_strips_contextual_ones() {
        let names: Vec<&str> = all().iter().map(|t| t.name).collect();
        assert_eq!(names.len(), 18, "内置工具必须收拢为精确 18 个: {names:?}");
        for expected in [
            "read_file",
            "write_file",
            "edit_file",
            "index",
            "shell",
            "task",
            "web_search",
            "web_fetch",
            "todo",
            "ask",
            "memory",
            "subagent",
            "browser",
            "computer",
            "android",
            "self_status",
            "auto",
            "manage",
        ] {
            assert!(names.contains(&expected), "缺少内置工具: {expected}");
        }
        // 无头/子代理剥离 ask 与 subagent
        let stripped = definitions_for(false, false);
        let stripped_names: Vec<&str> = stripped
            .iter()
            .filter_map(|v| v["function"]["name"].as_str())
            .collect();
        assert!(!stripped_names.contains(&"ask"), "无头/子代理应剥离 ask");
        assert!(
            !stripped_names.contains(&"subagent"),
            "子代理应剥离 subagent"
        );
    }

    #[tokio::test]
    async fn read_file_paging_and_index_merge_work() {
        init_logger();
        let ws = std::env::temp_dir().join(format!("pawch-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let body: String = (1..=30).map(|i| format!("row_item_{i}\n")).collect();
        std::fs::write(ws.join("items.txt"), &body).unwrap();
        let mut c = cfg();
        c.workspace = ws.clone();

        // read_file(page=2, page_size=10)
        let r = execute(
            &c,
            "read_file",
            r#"{"path":"items.txt","page":2,"page_size":10}"#,
        )
        .await
        .unwrap();
        assert!(
            r.contains("第 2/3 页") && r.contains("11| row_item_11"),
            "{r}"
        );

        // index(action="grep") 与默认 action=grep
        let g = execute(&c, "index", r#"{"query":"row_item_15"}"#)
            .await
            .unwrap();
        assert!(g.contains("row_item_15"), "{g}");
        let f = execute(&c, "index", r#"{"action":"files","query":"items"}"#)
            .await
            .unwrap();
        assert!(f.contains("items.txt"), "{f}");

        // manage(domain="skill", action="list")
        let s = execute(&c, "manage", r#"{"domain":"skill","action":"list"}"#)
            .await
            .unwrap();
        assert!(s.contains("skills"), "{s}");

        let _ = std::fs::remove_dir_all(&ws);
    }
}
