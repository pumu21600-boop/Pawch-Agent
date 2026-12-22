//! MCP client—— stdio / streamable HTTP / SSE 三 transport
//!
//! 总架构 §7：MCP 借生态省自研；进程级隔离天然防崩；tool poisoning 用
//! 「首装确认 + 同级审批」对冲（确认前一律 Dangerous）。
//!
//! 协议：JSON-RPC 2.0，只做 tools 子集：
//! initialize → notifications/initialized → tools/list → tools/call。
//!
//! - **stdio**（016）：换行分隔，子进程 stdin/stdout。
//! - **http**（021）：MCP Streamable HTTP —— POST JSON-RPC 到 url，响应可以是
//!   `application/json` 单包，也可以是 `text/event-stream`（读 `data:` 帧、按 id 取
//!   匹配帧）；`Mcp-Session-Id` 响应头拿到后在同 server 的后续请求里回带；
//!   通知（无 id）只校验 2xx/202 不看响应体。
//!
//! 线程模型：每个 server 一把执行态锁（工具调用本就串行）；两种 transport 都是阻塞
//! IO，整体调用包 tokio timeout（超时放弃等待，残留响应由「id 不匹配即跳过」自愈）。
//! 审批判定/工具清单走**轻量快照**（ServerBrief），不和执行态锁抢——一个卡住的
//! server 不许把异步执行器上的风险判定一起拖死（2026-10-30 修）。
//! 子进程挂 kill-on-close Job 保险丝（crate::jobguard，审计 09）：正常断开走 reset_proc
//! 显式 kill；服务被硬杀/崩溃时 Job 句柄随进程消失，node 进程树整树团灭不留孤儿。
//! 崩溃只标记离线，绝不拖垮主服务。
//!
//! 独立国（分家）：MCP 自己的配置（settings.json `mcp_servers`）、自己的 OAuth
//! （`oauth` 子模块 + `mcp_tokens.json`）、自己的 `mcp__` 工具前缀——与「插件」
//! （`crate::plugin`）互不隶属，唯一过境点是共享的工具总线类型 `crate::plugin::ToolBrief`。

pub mod oauth;

use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, OnceLock, RwLock},
    time::Duration,
};

use serde_json::{Value, json};

use crate::config::settings::McpServerCfg;
use crate::plugin::ToolBrief;

/// 工具全名前缀（mcp__<server>__<tool>）。
pub const PREFIX: &str = "mcp__";
/// server 与 tool 的分隔（server 名禁止包含它，配置层校验）。
pub const SEP: &str = "__";

/// 该 server 是否走 HTTP transport。
fn is_http(cfg: &McpServerCfg) -> bool {
    cfg.transport.eq_ignore_ascii_case("http")
}

/// SSE transport（MCP 2024-11-05 的 HTTP+SSE transport）。
fn is_sse(cfg: &McpServerCfg) -> bool {
    cfg.transport.eq_ignore_ascii_case("sse")
}

/// HTTP transport 运行态（stdio 不用）。
#[derive(Debug, Clone)]
struct HttpState {
    client: reqwest::blocking::Client,
    /// initialize 响应头 `Mcp-Session-Id`；有则后续请求回带
    session_id: Option<String>,
}

/// SSE transport 运行态（MCP 2024-11-05 的 HTTP+SSE transport）：
/// GET 一条长连接收 server→client 的 message 事件，client→server 走 endpoint 事件
/// 给出的 POST URL。reader 线程把 message 帧推进 rx；主侧按 id 配对。
#[derive(Debug)]
struct SseState {
    client: reqwest::blocking::Client,
    /// endpoint 事件给出的 POST 地址（绝对化后的）
    post_url: String,
    rx: std::sync::mpsc::Receiver<Value>,
}

/// 单个 server 的运行态。
#[derive(Debug, Default)]
struct ServerState {
    cfg: Option<McpServerCfg>,
    /// tools/list 缓存：(工具名, 描述, inputSchema)
    tools: Vec<(String, String, Value)>,
    /// resources/list 缓存：(uri, name, mimeType)
    resources: Vec<(String, String, String)>,
    /// prompts/list 缓存：(name, description)
    prompts: Vec<(String, String)>,
    /// initialize 声明的能力：(resources, prompts)
    caps: (bool, bool),
    online: bool,
    child: Option<Child>,
    /// stdio 子进程的 kill-on-close 保险丝（审计 09：服务硬杀/崩溃时 node 树不留孤儿）
    job: Option<crate::jobguard::ChildJob>,
    stdin: Option<ChildStdin>,
    /// stdout 行通道（2026-11-10 修）：reader 线程把每行推进来，rpc_round 侧带
    /// 超时 receive——直接在调用里 read_line 没有超时，server 卡住不输出会永久
    /// 阻塞并一直持有执行态锁，该 server 之后每次都等满超时、还泄漏读线程。
    rx: Option<std::sync::mpsc::Receiver<String>>,
    /// stdio 子进程 stderr 尾部（环形 50 行）：握手/调用失败时附在错误里，让
    /// 「npx 拉不起包 / server panic」这类真因可见，而不是只剩一句超时（2026-11-10）。
    stderr_tail: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    /// HTTP transport 态（Some 即代表该 server 走 http）
    http: Option<HttpState>,
    /// SSE transport 态（Some 即代表该 server 走 sse）
    sse: Option<SseState>,
    next_id: u64,
}

impl ServerState {
    /// 断开连接（两种 transport 通用）：杀子进程 / 丢 HTTP 会话，标记离线。
    fn reset_proc(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
        }
        // Job 保险丝先摘（Drop 整树击杀，含 kill 后尚未收割的孙进程），再丢子进程句柄
        self.job = None;
        self.child = None;
        self.stdin = None;
        self.rx = None;
        self.http = None;
        self.sse = None; // 丢 rx → reader 线程下一次 send 失败即自行退出
        self.online = false;
    }

    /// stderr 尾部摘要（诊断用；空则空串，非空时带「；server stderr：」前缀）。
    fn stderr_hint(&self) -> String {
        let t = self.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
        if t.is_empty() {
            String::new()
        } else {
            format!(
                "；server stderr：{}",
                t.iter().cloned().collect::<Vec<_>>().join(" | ")
            )
        }
    }
}

/// 单个 server 的轻量只读快照：审批判定（risk_for）与工具清单下发（tool_definitions）
/// 走它，**绝不碰执行态锁**——`tools/call` 可能持锁跑满 120s，快照读必须毫秒级返回。
#[derive(Clone, Default)]
struct ServerBrief {
    enabled: bool,
    online: bool,
    tools: Vec<(String, String, Value)>,
    caps: (bool, bool),
    resources: Vec<(String, String, String)>,
    prompts: Vec<(String, String)>,
}

impl ServerBrief {
    fn from_state(st: &ServerState) -> Self {
        Self {
            enabled: st.cfg.as_ref().map(|c| c.enabled).unwrap_or(false),
            online: st.online,
            tools: st.tools.clone(),
            caps: st.caps,
            resources: st.resources.clone(),
            prompts: st.prompts.clone(),
        }
    }
}

/// 待同步配置：settings 保存时若该 server 正被长调用占用执行态锁，不阻塞等待，
/// 只记下待应用变更，等它下一次调用/刷新时在锁内应用（2026-11-10 P1：一次慢
/// MCP 调用曾把保存设置/切换工作区整条链挂住最长 120s）。
#[derive(Clone, Default)]
enum PendingCfg {
    #[default]
    None,
    Set(Box<McpServerCfg>),
    Remove,
}

impl PendingCfg {
    fn apply(&self, st: &mut ServerState) {
        match self {
            PendingCfg::None => {}
            PendingCfg::Remove => {
                st.reset_proc();
                st.cfg = None;
                st.tools.clear();
            }
            PendingCfg::Set(c) => {
                if st
                    .cfg
                    .as_ref()
                    .map(|old| cfg_changed(old, c))
                    .unwrap_or(true)
                {
                    st.reset_proc();
                    st.tools.clear();
                }
                st.cfg = Some((**c).clone());
            }
        }
    }
}

fn cfg_changed(old: &McpServerCfg, new: &McpServerCfg) -> bool {
    old.command != new.command
        || old.args != new.args
        || old.env != new.env
        || old.transport != new.transport
        || old.url != new.url
        || old.headers != new.headers
        || old.oauth != new.oauth
        || old.enabled != new.enabled
}

/// 一个 server 的两层状态：
/// - `state`：进程/连接/rpc 执行态（大锁，可能被 120s 的 tools/call 长期持有）
/// - `brief`：供 risk_for / tool_definitions / status / catalogs 读的轻量快照
/// - `pending`：拿不到执行态锁时的待同步配置（不阻塞设置保存）
struct ManagedServer {
    state: Mutex<ServerState>,
    brief: RwLock<ServerBrief>,
    pending: Mutex<PendingCfg>,
}

impl ManagedServer {
    fn new(state: ServerState) -> Arc<Self> {
        let brief = ServerBrief::from_state(&state);
        Arc::new(Self {
            state: Mutex::new(state),
            brief: RwLock::new(brief),
            pending: Mutex::new(PendingCfg::None),
        })
    }

    /// 应用待同步配置。调用方必须持有 `state` 锁（ensure_online 等入口开头调）。
    fn apply_pending(&self, st: &mut ServerState) {
        let p = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        p.apply(st);
    }

    /// 改完执行态后同步快照（调用方必须持有 `state` 锁，避免读到半更新状态）。
    fn publish(&self, st: &ServerState) {
        *self.brief.write().unwrap_or_else(|e| e.into_inner()) = ServerBrief::from_state(st);
    }

    fn brief(&self) -> ServerBrief {
        self.brief.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

static MANAGER: OnceLock<Mutex<HashMap<String, Arc<ManagedServer>>>> = OnceLock::new();

fn mgr() -> &'static Mutex<HashMap<String, Arc<ManagedServer>>> {
    MANAGER.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 取一个 server 的句柄（全局表锁只持有一瞬，后续慢操作都在 per-server 锁里）。
fn managed(name: &str) -> Option<Arc<ManagedServer>> {
    mgr()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .cloned()
}

/// 全部 server 句柄（按名字排序，顺带保住工具定义的稳定顺序）。
fn all_managed() -> Vec<(String, Arc<ManagedServer>)> {
    let m = mgr().lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<(String, Arc<ManagedServer>)> =
        m.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// 从全名解析 (server, tool)；非 mcp__ 前缀返回 None。
pub fn split_full_name(full: &str) -> Option<(String, String)> {
    let rest = full.strip_prefix(PREFIX)?;
    let (srv, tool) = rest.split_once(SEP)?;
    if srv.is_empty() || tool.is_empty() {
        return None;
    }
    Some((srv.to_string(), tool.to_string()))
}

/// 强制某 server 下线（杀子进程/丢 HTTP 会话、清工具缓存）：撤销授权、配置大改后用。
/// 下次工具调用/refresh 时按需重连（无 token 的 OAuth 服务会拿到「需要授权」人话）。
pub fn force_offline(name: &str) {
    let Some(ms) = managed(name) else { return };
    let pending = match ms.state.try_lock() {
        Ok(mut st) => {
            st.reset_proc();
            st.tools.clear();
            ms.publish(&st);
            PendingCfg::None
        }
        // 长调用在跑：不能阻塞撤销/停用，留待下一次交互时应用
        Err(_) => PendingCfg::Remove,
    };
    *ms.pending.lock().unwrap_or_else(|e| e.into_inner()) = pending;
}

/// settings 加载/保存后同步配置：新增的占位、删除的杀进程下线。
/// 不在这里主动 spawn（首次工具调用/refresh 时按需启动）。
pub fn sync_configs(cfgs: &[McpServerCfg]) {
    let names: Vec<String> = cfgs.iter().map(|c| c.name.clone()).collect();
    // 在**全局表锁外**逐个改执行态。2026-11-10 修：拿得到执行态锁就地应用；
    // 拿不到（该 server 正跑 120s 的 tools/call）绝不阻塞等待——只记 pending，
    // 等它下一次调用/刷新时应用。原先阻塞式 lock 会把「保存设置/切换工作区/
    // 外部配置重载」整条链挂住最长两分钟。
    for (name, ms) in all_managed() {
        let pending = if names.contains(&name) {
            match cfgs.iter().find(|c| c.name == name) {
                Some(c) => PendingCfg::Set(Box::new(c.clone())),
                None => PendingCfg::Remove,
            }
        } else {
            PendingCfg::Remove
        };
        match ms.state.try_lock() {
            Ok(mut st) => {
                pending.apply(&mut st);
                ms.publish(&st);
                *ms.pending.lock().unwrap_or_else(|e| e.into_inner()) = PendingCfg::None;
            }
            Err(_) => {
                *ms.pending.lock().unwrap_or_else(|e| e.into_inner()) = pending;
            }
        }
    }
    // 已从配置移除的 server：清掉管理器条目（原来只重置执行态不删键，进程存续期内
    // 永久留僵尸条目；2026-11-10）。先在第一轮里 reset 过，这里安全移除。
    {
        let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|name, _| names.contains(name));
    }
    // 新增的 server：只建占位（cfg 就位、工具清单空），第一次调用/refresh 时拉起。
    let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
    for c in cfgs {
        if !m.contains_key(&c.name) {
            let st = ServerState {
                cfg: Some(c.clone()),
                ..Default::default()
            };
            m.insert(c.name.clone(), ManagedServer::new(st));
        }
    }
}

/// 拉起（或重连）并握手（initialize → initialized → tools/list）。
/// 已在线则直接返回；失败断开并返回 Err（离线）。两种 transport 共用同一握手序列。
fn ensure_online(st: &mut ServerState) -> Result<(), String> {
    // 2026-11-10 修：停用的 server 一律拒绝——工具清单/审批虽已过滤，但调用路径
    // 原先只查 cfg 存在，完全访问档下仍能调用并把子进程拉起来（开关形同虚设）。
    if let Some(cfg) = &st.cfg
        && !cfg.enabled
    {
        return Err(format!(
            "MCP server「{}」已停用：请在设置里打开开关后再调用",
            cfg.name
        ));
    }
    // 先收割已退出的子进程（崩溃自愈：标记离线，走下方重连路径）
    if let Some(child) = st.child.as_mut()
        && matches!(child.try_wait(), Ok(Some(_)))
    {
        st.reset_proc();
    }
    if st.online
        && (st.http.is_some() || st.sse.is_some() || (st.stdin.is_some() && st.rx.is_some()))
    {
        return Ok(());
    }
    st.reset_proc();
    let cfg = st.cfg.clone().ok_or("无配置")?;
    if is_sse(&cfg) {
        spawn_sse(st, &cfg)?;
    } else if is_http(&cfg) {
        let url = cfg.url.trim().to_string();
        if url.is_empty() {
            return Err("transport=http 但 url 为空".into());
        }
        let mut builder = reqwest::blocking::Client::builder()
            // 单请求超时由 http_round 逐次设置；这里给的是整体上限兜底
            .timeout(Duration::from_secs(300));
        // 环回地址的 MCP server 不经代理：环境里配了 http_proxy 时（挂着代理/VPN 很常见），
        // 代理多半连不到 127.0.0.1，本机 server 会莫名其妙连不上。
        if is_loopback_url(&url) {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| format!("HTTP 客户端创建失败: {e}"))?;
        st.http = Some(HttpState {
            client,
            session_id: None,
        });
    } else {
        spawn_stdio(st, &cfg)?;
    }

    // —— 握手：initialize ——
    let init = json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "agent-local", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    // 首次 npx -y 等冷启动需要现场下载依赖，握手超时放宽至 60s（已缓存时仍毫秒级完成）
    let init_resp = match rpc_round(st, &init, Some(0), 60_000) {
        Ok(v) => v,
        Err(e) => {
            let hint = st.stderr_hint();
            st.reset_proc();
            return Err(format!("initialize 失败: {e}{hint}"));
        }
    };
    // 能力声明：决定要不要暴露 resources / prompts 相关工具（拿不到就按不支持处理）
    let caps = init_resp
        .get("capabilities")
        .cloned()
        .unwrap_or_else(|| json!({}));
    st.caps = (
        caps.get("resources").is_some(),
        caps.get("prompts").is_some(),
    );
    // initialized 通知（无 id，无响应体）
    let _ = rpc_round(
        st,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        None,
        15_000,
    );
    // —— tools/list ——
    let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let resp = match rpc_round(st, &list_req, Some(1), 15_000) {
        Ok(v) => v,
        Err(e) => {
            let hint = st.stderr_hint();
            st.reset_proc();
            return Err(format!("tools/list 失败: {e}{hint}"));
        }
    };
    let tools = resp
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    st.tools = tools
        .iter()
        .filter_map(|t| {
            let name = t.get("name").and_then(Value::as_str)?.to_string();
            let desc = t
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let schema = t
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type":"object"}));
            Some((name, desc, schema))
        })
        .collect();
    // —— resources/list、prompts/list（声明了能力才拉；失败不影响上线，按空清单处理）——
    if st.caps.0 {
        let req = json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/list", "params": {} });
        if let Ok(resp) = rpc_round(st, &req, Some(2), 10_000) {
            st.resources = parse_resource_list(&resp);
        }
    }
    if st.caps.1 {
        let req = json!({ "jsonrpc": "2.0", "id": 3, "method": "prompts/list", "params": {} });
        if let Ok(resp) = rpc_round(st, &req, Some(3), 10_000) {
            st.prompts = parse_prompt_list(&resp);
        }
    }
    st.online = true;
    Ok(())
}

/// resources/list 响应 → (uri, name, mimeType)。
fn parse_resource_list(resp: &Value) -> Vec<(String, String, String)> {
    resp.get("resources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let uri = r.get("uri").and_then(Value::as_str)?.to_string();
                    let name = r
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mime = r
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some((uri, name, mime))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// prompts/list 响应 → (name, description)。
fn parse_prompt_list(resp: &Value) -> Vec<(String, String)> {
    resp.get("prompts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(Value::as_str)?.to_string();
                    let desc = p
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some((name, desc))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// URL 主机是不是环回（127.x / localhost / [::1]）——决定要不要绕过环境代理。
fn is_loopback_url(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(h) = host_port.strip_prefix('[') {
        h.split(']').next().unwrap_or("") // IPv6 字面量
    } else {
        host_port
            .rsplit_once(':')
            .map(|(h, _)| h)
            .unwrap_or(host_port)
    };
    let h = host.trim().to_ascii_lowercase();
    h == "localhost" || h == "::1" || h.starts_with("127.")
}

/// 按 `PATH` + 常见用户级 CLI 目录 + `.exe/.cmd/.bat/.com` 解析裸命令名。
///
/// 1) Windows 上 Node 安装的 `npx` / `pnpm` / `yarn` 实际是 `.cmd`，`Command::new("npx")`
///    底层 `CreateProcessW` 只补 `.exe` 会报 `program not found`；解析出完整路径后
///    Rust 标准库对 `.cmd/.bat` 原生支持安全调用与参数转义。
/// 2) `uv` / `uvx` / 全局 npm 等常装在 `%USERPROFILE%\.local\bin`、`%APPDATA%\npm` 等
///    用户级目录，未重启桌面或经计划任务拉起的服务进程可能尚未刷新到最新 `PATH`，
///    兜底扫描这些常见目录即可直接命中。
fn resolve_command(cmd: &str, path_env: Option<&str>) -> std::path::PathBuf {
    let p = std::path::Path::new(cmd);
    if p.components().count() > 1 || p.extension().is_some() {
        return p.to_path_buf();
    }
    const EXTS: [&str; 4] = [".exe", ".cmd", ".bat", ".com"];
    let mut dirs: Vec<std::path::PathBuf> = path_env
        .map(|s| std::env::split_paths(s).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = std::path::PathBuf::from(home);
        dirs.push(h.join(".local").join("bin"));
        dirs.push(h.join(".cargo").join("bin"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(std::path::PathBuf::from(appdata).join("npm"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = std::path::PathBuf::from(local);
        dirs.push(l.join("Programs").join("uv"));
        dirs.push(l.join("Microsoft").join("WinGet").join("Links"));
    }
    for dir in dirs {
        for ext in EXTS {
            let candidate = dir.join(format!("{cmd}{ext}"));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    p.to_path_buf()
}

/// stdio transport：起子进程并把 stdin/stdout 挂到运行态。
fn spawn_stdio(st: &mut ServerState, cfg: &McpServerCfg) -> Result<(), String> {
    if cfg.command.trim().is_empty() {
        return Err("command 为空".into());
    }
    let mut env_map = sanitize_env(&cfg.env);
    let path_key = env_map
        .keys()
        .find(|k| k.eq_ignore_ascii_case("PATH"))
        .cloned()
        .unwrap_or_else(|| "PATH".to_string());
    let resolved = resolve_command(&cfg.command, env_map.get(&path_key).map(String::as_str));
    // 若命中的可执行文件所在目录尚未在子进程 PATH 里（如 ~/.local/bin 下的 uvx），
    // 把它前置进 PATH，确保子进程内部调用同目录伴生工具（如 uv）也能找到。
    if let Some(parent) = resolved.parent().filter(|p| !p.as_os_str().is_empty()) {
        let cur = env_map.get(&path_key).cloned().unwrap_or_default();
        let parent_s = parent.to_string_lossy();
        let already = std::env::split_paths(&cur).any(|d| d == parent);
        if !already {
            let next = if cur.is_empty() {
                parent_s.into_owned()
            } else {
                format!("{parent_s};{cur}")
            };
            env_map.insert(path_key, next);
        }
    }
    let mut cmd = Command::new(&resolved);
    cmd.args(&cfg.args)
        // 密钥不进子进程（与沙箱同一红线）：MCP server 不继承主服务环境，
        // 白名单重建 + 用户在 server 配置里显式填的 env 才注入。
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped()); // 收进环形缓冲：握手失败时把真因带出来（2026-11-10）
    {
        #[cfg(windows)]
        use std::os::windows::process::CommandExt;
        #[cfg(not(windows))]
        use crate::unix_cmd::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW：后台服务不起黑窗
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 {} 失败: {e}", cfg.command))?;
    // 生命周期保险丝（审计 09）：npx/node 会派生孙进程，服务被硬杀时 Child::kill
    // 那套优雅路径来不及跑——挂 kill-on-close Job，服务一死整棵树跟着团灭。
    let job = crate::jobguard::ChildJob::new();
    #[cfg(windows)]
    if let Some(j) = job.as_ref() {
        use std::os::windows::io::AsRawHandle;
        j.assign(child.as_raw_handle() as isize);
    }
    let stdin = child.stdin.take().ok_or("无 stdin")?;
    let stdout = child.stdout.take().ok_or("无 stdout")?;
    // stderr 尾部收集（环形 50 行，不阻塞主链）：旧实现 Stdio::null() 直接丢弃，
    // npx 拉不起包 / server panic 时用户只看到「initialize 超时」。
    if let Some(stderr) = child.stderr.take() {
        st.stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let tail = st.stderr_tail.clone();
        let _ = std::thread::Builder::new()
            .name(format!("mcp-stderr-{}", cfg.name))
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
                            if t.len() >= 50 {
                                t.pop_front();
                            }
                            t.push_back(line.trim_end().to_string());
                        }
                    }
                }
            });
    }
    // stdout 交给独立 reader 线程收行：rpc_round 侧用 recv_timeout 带超时接收，
    // server 卡死不再永久阻塞（2026-11-10 P1）。线程随 EOF 或通道关闭自然退出；
    // reset_proc 丢掉 rx 即视为断开，下一次 send 失败时线程自行收尾。
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::Builder::new()
        .name(format!("mcp-stdout-{}", cfg.name))
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(line.clone()).is_err() {
                            break; // 主侧已断开（reset_proc 清掉了 rx）
                        }
                    }
                }
            }
        })
        .map_err(|e| format!("启动 stdout reader 线程失败: {e}"))?;
    st.stdin = Some(stdin);
    st.rx = Some(rx);
    st.child = Some(child);
    st.job = job;
    Ok(())
}

/// 一轮 JSON-RPC：按 transport 分发。
/// `expect_id = None` 表示通知（无响应体，只确认送达）。
fn rpc_round(
    st: &mut ServerState,
    req: &Value,
    expect_id: Option<u64>,
    timeout_ms: u64,
) -> Result<Value, String> {
    if st.sse.is_some() {
        return sse_round(st, req, expect_id, timeout_ms);
    }
    if st.http.is_some() {
        return http_round(st, req, expect_id, timeout_ms);
    }
    let line = format!(
        "{}\n",
        serde_json::to_string(req).map_err(|e| e.to_string())?
    );
    // 写与读分两段拿走借用，避免同时持有 stdin/reader 的可变借用
    let stdin = st.stdin.as_mut().ok_or("进程未启动")?;
    stdin
        .write_all(line.as_bytes())
        .map_err(|e| format!("写 stdin: {e}"))?;
    stdin.flush().map_err(|e| format!("flush stdin: {e}"))?;
    let Some(expect_id) = expect_id else {
        return Ok(Value::Null); // 通知：stdio 侧无需等待
    };

    // 读响应：带超时从 reader 线程的通道取行（2026-11-10 修：原 read_line 没有
    // 超时，server 一行不发就永久阻塞并一直持有执行态锁——该 server 之后每次调用
    // 都要等满超时、还每次泄漏一条阻塞线程）。超时/EOF 属传输故障：杀进程重建，
    // 下一次调用冷启动；JSON-RPC 业务错误（server 明确回了 error）不杀连接。
    let outcome = {
        let rx = st.rx.as_ref().ok_or("进程未启动")?;
        recv_stdio_response(rx, expect_id, timeout_ms)
    };
    match outcome {
        Ok(v) => Ok(v),
        Err((transport, msg)) => {
            if transport {
                st.reset_proc(); // 半死连接不留给下一次调用继续堵
            }
            Err(msg)
        }
    }
}

/// 从 reader 线程的通道里等 id 匹配的响应（带总超时）。
/// `Err((transport, msg))`：transport=true 表示超时/EOF（连接已不可用，调用方应
/// 杀进程重建）；false 表示 server 明确回了 JSON-RPC error（连接仍可用，不杀）。
fn recv_stdio_response(
    rx: &std::sync::mpsc::Receiver<String>,
    expect_id: u64,
    timeout_ms: u64,
) -> Result<Value, (bool, String)> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err((true, format!("超时（{timeout_ms}ms）")));
        }
        let line = match rx.recv_timeout(remaining) {
            Ok(l) => l,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err((true, format!("超时（{timeout_ms}ms）")));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err((true, "server 已退出（EOF）".to_string()));
            }
        };
        let v: Value = match serde_json::from_str(line.trim()) {
            Ok(v) => v,
            Err(_) => continue, // 非 JSON 行跳过
        };
        if v.get("id").and_then(Value::as_u64) != Some(expect_id) {
            continue; // notification / 日志 / 串扰行跳过（自愈）
        }
        return match v.get("error") {
            Some(err) => Err((false, format!("server 错误: {err}"))),
            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
        };
    }
}

/// SSE transport：GET 长连接 + reader 线程。
/// 首事件 `endpoint` 给出 client→server 的 POST URL（可能相对路径，按 base origin 补全）；
/// 之后 `message` 事件的 data 即 JSON-RPC 帧，推进 rx 由 sse_round 按 id 配对。
fn spawn_sse(st: &mut ServerState, cfg: &McpServerCfg) -> Result<(), String> {
    let url = cfg.url.trim().to_string();
    if url.is_empty() {
        return Err("transport=sse 但 url 为空".into());
    }
    let mut builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(300));
    if is_loopback_url(&url) {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| format!("SSE 客户端创建失败: {e}"))?;
    let resp = client
        .get(&url)
        .header("Accept", "text/event-stream")
        .send()
        .map_err(|e| format!("SSE 连接失败（{url}）: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("SSE 连接返回 HTTP {}", resp.status().as_u16()));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let (ep_tx, ep_rx) = std::sync::mpsc::channel();
    let base = url.clone();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let reader = std::io::BufReader::new(resp);
        let mut event = String::new();
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.is_empty() {
                event.clear();
                continue;
            }
            if let Some(rest) = line.strip_prefix("event:") {
                event = rest.trim().to_string();
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            match event.as_str() {
                "endpoint" => {
                    let post_url = if data.starts_with("http://") || data.starts_with("https://") {
                        data.to_string()
                    } else {
                        // 相对路径（/messages?sessionId=…）：按 base 的 origin 补全
                        let after = base.split_once("://").map(|(_, r)| r).unwrap_or(&base);
                        let host = after.split('/').next().unwrap_or("");
                        let scheme = base.split_once("://").map(|(s, _)| s).unwrap_or("http");
                        format!("{scheme}://{host}{data}")
                    };
                    let _ = ep_tx.send(post_url);
                }
                "message" => {
                    if let Ok(v) = serde_json::from_str::<Value>(data)
                        && tx.send(v).is_err()
                    {
                        break; // 主侧已丢弃（reset_proc/删配置）：收线程
                    }
                }
                _ => {}
            }
        }
        // 流结束：drop tx/ep_tx → 主侧 recv 失败 → 离线重连
    });
    let post_url = ep_rx
        .recv_timeout(Duration::from_secs(15))
        .map_err(|_| "SSE 等 endpoint 事件超时（server 没给 POST 地址）".to_string())?;
    st.sse = Some(SseState {
        client,
        post_url,
        rx,
    });
    Ok(())
}

/// OAuth Bearer 值：配置了 oauth 且有 token 返回 Some；无 token 返回人话 Err。
/// http / sse 两种 transport 共用。
fn oauth_bearer(cfg: &McpServerCfg, url: &str) -> Result<Option<String>, String> {
    let Some(oauth) = &cfg.oauth else {
        return Ok(None);
    };
    match crate::mcp::oauth::token_for(&cfg.name) {
        Some(t) => {
            let t = crate::mcp::oauth::refresh_if_needed(&cfg.name, url, oauth, &t)
                .map_err(|e| format!("MCP 授权已过期且刷新失败：{e}"))?;
            Ok(Some(t.access_token))
        }
        None => Err(format!(
            "MCP 服务「{}」需要授权：设置 → 插件 → MCP → 点「授权」完成登录",
            cfg.name
        )),
    }
}

/// SSE transport 的一轮：POST JSON-RPC 到 endpoint 事件给的地址（2xx 即受理），
/// 响应经 SSE 长连接回流，按 id 配对（跳过通知/心跳帧）。
fn sse_round(
    st: &mut ServerState,
    req: &Value,
    expect_id: Option<u64>,
    timeout_ms: u64,
) -> Result<Value, String> {
    let cfg = st.cfg.clone().ok_or("无配置")?;
    let (client, post_url) = {
        let s = st.sse.as_ref().ok_or("SSE 会话未建立")?;
        (s.client.clone(), s.post_url.clone())
    };
    let body_text = serde_json::to_string(req).map_err(|e| e.to_string())?;
    let mut rb = client
        .post(&post_url)
        .timeout(Duration::from_millis(timeout_ms))
        .header("Content-Type", "application/json")
        .body(body_text);
    for (k, v) in &cfg.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    if let Some(token) = oauth_bearer(&cfg, &post_url)? {
        rb = rb.header("Authorization", format!("Bearer {token}"));
    }
    let resp = rb
        .send()
        .map_err(|e| offline(st, format!("SSE POST 失败（{post_url}）: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().unwrap_or_default();
        let snip: String = body.chars().take(300).collect();
        if matches!(status.as_u16(), 401 | 403) && cfg.oauth.is_some() {
            return Err(offline(
                st,
                format!(
                    "MCP 服务「{}」授权被拒绝（HTTP {}）：token 可能已过期或被撤销，请到设置 → 插件 → MCP 点「授权」重新登录",
                    cfg.name,
                    status.as_u16()
                ),
            ));
        }
        return Err(offline(st, format!("HTTP {}: {snip}", status.as_u16())));
    }
    let Some(expect_id) = expect_id else {
        return Ok(Value::Null); // 通知：2xx 即视为已送达
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(offline(st, format!("SSE 等响应超时（{timeout_ms}ms）")));
        }
        // 每轮重借 rx：reset_proc 会换掉整个 SseState，不能跨调用持有借用
        let got = {
            let s = st.sse.as_ref().ok_or("SSE 会话已断开")?;
            s.rx.recv_timeout(remaining)
        };
        match got {
            Ok(v) => {
                if v.get("id").and_then(Value::as_u64) != Some(expect_id) {
                    continue; // 通知/心跳/别的响应帧
                }
                if let Some(err) = v.get("error") {
                    return Err(format!("server 错误: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err(offline(st, format!("SSE 等响应超时（{timeout_ms}ms）")));
            }
            Err(_) => {
                return Err(offline(
                    st,
                    "SSE 连接已断开（server 关闭了长连接）".to_string(),
                ));
            }
        }
    }
}

/// HTTP（MCP Streamable HTTP）：POST JSON-RPC。响应可以是 application/json 单包，
/// 也可以是 text/event-stream（读 `data:` 帧、取 id 匹配的那一帧）。
/// 会话头 `Mcp-Session-Id` 一旦从响应里拿到，同 server 后续请求回带。
/// 传输层失败（连不上/非 2xx/解析不出）标记离线 → 下次调用重连重握手；协议层错误
/// （JSON-RPC error）不标记离线，调用方能看见 server 的真实报错。
fn http_round(
    st: &mut ServerState,
    req: &Value,
    expect_id: Option<u64>,
    timeout_ms: u64,
) -> Result<Value, String> {
    let cfg = st.cfg.clone().ok_or("无配置")?;
    let url = cfg.url.trim().to_string();
    let (client, session_id) = {
        let h = st.http.as_ref().ok_or("HTTP 会话未建立")?;
        (h.client.clone(), h.session_id.clone())
    };
    let mut rb = client
        .post(&url)
        .timeout(Duration::from_millis(timeout_ms))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(req);
    if let Some(sid) = &session_id {
        rb = rb.header("Mcp-Session-Id", sid.as_str());
    }
    for (k, v) in &cfg.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    // OAuth：配置了 oauth 的远端服务，Bearer 从 token 存取取（近过期自动刷新）
    if let Some(token) = oauth_bearer(&cfg, &url)? {
        rb = rb.header("Authorization", format!("Bearer {token}"));
    }
    let resp = rb
        .send()
        .map_err(|e| offline(st, format!("HTTP 请求失败（{url}）: {e}")))?;
    // 会话头：initialize 响应里带，之后每次都要回带（规范 2025-03-26）
    if let Some(sid) = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        && let Some(h) = st.http.as_mut()
    {
        h.session_id = Some(sid.to_string());
    }
    let status = resp.status();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !status.is_success() {
        let body = resp.text().unwrap_or_default();
        let snip: String = body.chars().take(300).collect();
        // OAuth 服务吃 401/403——token 过期/被撤销，人话指路重新授权
        if matches!(status.as_u16(), 401 | 403) && cfg.oauth.is_some() {
            return Err(offline(
                st,
                format!(
                    "MCP 服务「{}」授权被拒绝（HTTP {}）：token 可能已过期或被撤销，请到设置 → 插件 → MCP 点「授权」重新登录",
                    cfg.name,
                    status.as_u16()
                ),
            ));
        }
        return Err(offline(st, format!("HTTP {}: {snip}", status.as_u16())));
    }
    let Some(expect_id) = expect_id else {
        return Ok(Value::Null); // 通知：2xx/202 即视为已送达
    };
    let body = resp
        .text()
        .map_err(|e| offline(st, format!("读响应体失败: {e}")))?;
    let frames: Vec<Value> = if ctype.contains("text/event-stream") {
        parse_sse_frames(&body)
    } else if body.trim().is_empty() {
        Vec::new()
    } else {
        vec![
            serde_json::from_str(body.trim())
                .map_err(|e| offline(st, format!("响应不是合法 JSON: {e}")))?,
        ]
    };
    for v in frames {
        if v.get("id").and_then(Value::as_u64) != Some(expect_id) {
            continue; // 心跳/进度通知/别的响应帧
        }
        if let Some(err) = v.get("error") {
            return Err(format!("server 错误: {err}"));
        }
        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
    }
    Err(offline(st, format!("响应里没有 id={expect_id} 的结果帧")))
}

/// 传输层失败统一出口：标记离线（下次 ensure_online 重连重握手）并回原错误串。
fn offline(st: &mut ServerState, msg: String) -> String {
    st.online = false;
    msg
}

/// 解析 SSE 响应体：把 `data:` 帧拼回 JSON 值（多行 data 以换行连接）。
/// 注释行（`:` 开头）、心跳空帧、非 JSON 帧一律跳过——HTTP MCP server 普遍夹这些。
/// 纯函数（可单测）：不碰网络。
fn parse_sse_frames(body: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Value>| {
        let t = buf.trim();
        if !t.is_empty()
            && let Ok(v) = serde_json::from_str::<Value>(t)
        {
            out.push(v);
        }
        buf.clear();
    };
    for raw in body.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            flush(&mut buf, &mut out); // 空行 = 帧结束
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(rest.trim_start());
        }
        // 其余字段（event:/id:/retry:/注释）v0 不需要
    }
    flush(&mut buf, &mut out); // 末尾无空行也收一帧
    out
}

/// 公开：拉起（或重连）一个 server 并刷新工具清单。
pub fn ensure_online_by_name(name: &str) -> Result<usize, String> {
    let ms = managed(name).ok_or("未知 server")?;
    let mut st = ms.state.lock().unwrap_or_else(|e| e.into_inner());
    ms.apply_pending(&mut st);
    let r = ensure_online(&mut st);
    let n = st.tools.len();
    // 失败也要 publish：ensure_online 已把 online 置假/清了连接，快照不能还显示在线
    ms.publish(&st);
    r.map(|_| n)
}

/// 公开：server 状态快照（UI 用）。
pub fn status() -> Vec<(String, bool, Vec<ToolBrief>)> {
    // 先回收已退出的进程：否则 server 崩了没人调用的话，界面会长期显示「在线」假状态。
    // 用 try_lock：正在跑长 rpc 的 server 先按快照报，不能让状态栏把执行态锁拖住。
    let mut out = Vec::new();
    for (name, ms) in all_managed() {
        if let Ok(mut st) = ms.state.try_lock() {
            let dead = st
                .child
                .as_mut()
                .map(|child| matches!(child.try_wait(), Ok(Some(_))))
                .unwrap_or(false);
            if dead {
                st.reset_proc();
            }
            ms.publish(&st);
        }
        let b = ms.brief();
        out.push((
            name,
            b.online,
            b.tools
                .iter()
                .map(|(n, d, _)| (n.clone(), d.clone()))
                .collect(),
        ));
    }
    out
}

/// 审批档判定（rules.rs mcp__ 分支调用）。
/// 未确认 → Dangerous；禁用 → Dangerous；确认过 → Normal（
/// 去掉每服务独立审批档，MCP 工具与内置工具一样跟随输入框的全局档位）。
/// **只读轻量快照**：不在异步 worker 上等一个卡住的 server（2026-10-30 修）。
pub fn risk_for(full_name: &str) -> Option<u8> {
    let (srv, _tool) = split_full_name(full_name)?;
    let ms = managed(&srv)?;
    let b = ms.brief();
    if !b.enabled {
        return Some(2); // Dangerous：停用的 MCP 工具不可调用
    }
    Some(1) // Normal：按全局审批档位走（装了就能用，无首装确认）
}

/// 资源/提示词相关的合成工具名（server 自己若已有同名工具，以它为准，不覆盖）。
const SYNTH_TOOLS: [&str; 4] = [
    "list_resources",
    "read_resource",
    "list_prompts",
    "get_prompt",
];

/// 合成工具的 function 定义（reads resources / prompts）。
fn synth_def(srv: &str, name: &str) -> Value {
    let (desc, params) = match name {
        "list_resources" => (
            "列出这个 MCP 服务暴露的资源（URI 清单）。要读正文用 read_resource。",
            json!({"type":"object","properties":{}}),
        ),
        "read_resource" => (
            "读取一个 MCP 资源的正文（uri 来自 list_resources）。",
            json!({"type":"object","properties":{"uri":{"type":"string","description":"资源 URI"}},"required":["uri"]}),
        ),
        "list_prompts" => (
            "列出这个 MCP 服务提供的提示词模板（名称 + 说明）。要取模板用 get_prompt。",
            json!({"type":"object","properties":{}}),
        ),
        "get_prompt" => (
            "取一个 MCP 提示词模板（可带参数），返回渲染后的提示词正文。",
            json!({"type":"object","properties":{
                "name":{"type":"string","description":"模板名（来自 list_prompts）"},
                "arguments":{"type":"object","description":"模板参数（可选，键值均为字符串）"}
            },"required":["name"]}),
        ),
        _ => {
            // F11：兜底定义而不是 unreachable!——新增合成工具忘加分支时，
            // panic 会拖垮整个 agent 进程；debug_assert 只在测试构建里喊
            debug_assert!(false, "未知合成工具: {name}");
            (
                "MCP 合成工具（未知类型）。",
                json!({"type":"object","properties":{}}),
            )
        }
    };
    json!({
        "type": "function",
        "function": { "name": format!("{PREFIX}{srv}{SEP}{name}"), "description": desc, "parameters": params }
    })
}

/// 已启用 + 已确认 + 在线工具的 OpenAI function 定义（含声明了 resources/prompts 时的合成工具）。
/// **顺序确定**：manager 是 HashMap，迭代顺序每进程随机——工具定义数组是提示前缀的
/// 一部分（Anthropic 协议里 tools 排在 system 之后、messages 之前），顺序一变整个
/// 前缀作废、缓存全丢。按 server 名排序后，重启/重连前后逐字节一致（缓存命中率的地基）。
pub fn tool_definitions() -> Vec<Value> {
    // 只读快照：即使某个 server 正卡在 120s 的 tools/call 里，这里也毫秒级返回。
    let mut out = Vec::new();
    for (srv, ms) in all_managed() {
        let b = ms.brief();
        if !(b.online && b.enabled) {
            continue;
        }
        for (name, desc, schema) in &b.tools {
            out.push(json!({
                "type": "function",
                "function": {
                    "name": format!("{PREFIX}{srv}{SEP}{name}"),
                    "description": if desc.is_empty() { format!("MCP 工具（{srv}）") } else { desc.clone() },
                    "parameters": schema,
                }
            }));
        }
        let has_own = |n: &str| b.tools.iter().any(|(t, _, _)| t == n);
        let (want_res, want_prompts) = (b.caps.0, b.caps.1);
        for name in SYNTH_TOOLS {
            let wanted = match name {
                "list_resources" | "read_resource" => want_res,
                "list_prompts" | "get_prompt" => want_prompts,
                _ => false,
            };
            if wanted && !has_own(name) {
                out.push(synth_def(&srv, name));
            }
        }
    }
    out
}

/// 公开：各 server 的资源/提示词清单（设置面板展示用；只读快照）。
pub fn catalogs() -> std::collections::HashMap<String, (Vec<String>, Vec<String>)> {
    all_managed()
        .into_iter()
        .map(|(name, ms)| {
            let b = ms.brief();
            let res: Vec<String> = b
                .resources
                .iter()
                .map(|(uri, n, _)| {
                    if n.is_empty() {
                        uri.clone()
                    } else {
                        format!("{n} ({uri})")
                    }
                })
                .collect();
            let prompts: Vec<String> = b.prompts.iter().map(|(n, _)| n.clone()).collect();
            (name, (res, prompts))
        })
        .collect()
}

/// 执行 MCP 工具调用（tools::execute 对 mcp__ 前缀分发到这里）。
pub async fn call_tool(full_name: &str, args_json: &str) -> Result<String, String> {
    let (srv, tool) = split_full_name(full_name).ok_or("非法 MCP 工具名")?;
    let args: Value = if args_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(args_json).map_err(|e| format!("参数不是合法 JSON: {e}"))?
    };
    // 资源/提示词是客户端侧合成的工具，直接走本地实现（不进 tools/call）
    if SYNTH_TOOLS.contains(&tool.as_str()) {
        return call_resource_or_prompt(&srv, &tool, args).await;
    }
    let ms = managed(&srv).ok_or_else(|| format!("未知 server: {srv}"))?;

    // 阻塞 IO 丢进 blocking 线程池；外层 timeout 到点放弃（残留行由 id 过滤自愈）
    let fut = tokio::task::spawn_blocking(move || {
        let mut st = ms.state.lock().unwrap_or_else(|e| e.into_inner());
        // 保存设置时若本 server 正被上一次长调用占着，新配置记在 pending——这里应用
        ms.apply_pending(&mut st);
        let out = (|| -> Result<String, String> {
            ensure_online(&mut st)?;
            let req = json!({
                "jsonrpc": "2.0", "id": st.next_id, "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            let id = st.next_id;
            st.next_id += 1;
            let resp = rpc_round(&mut st, &req, Some(id), 120_000)?;
            // 拼接 content 里全部 text 段
            let mut texts: Vec<String> = Vec::new();
            let mut is_err = false;
            if let Some(arr) = resp.get("content").and_then(Value::as_array) {
                for c in arr {
                    if c.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(t) = c.get("text").and_then(Value::as_str)
                    {
                        texts.push(t.to_string());
                    }
                }
            }
            if resp.get("isError").and_then(Value::as_bool) == Some(true) {
                is_err = true;
            }
            if texts.is_empty() {
                texts.push(String::new());
            }
            let joined = texts.join("\n");
            if is_err {
                Err(format!("MCP 工具报告失败: {joined}"))
            } else {
                Ok(joined)
            }
        })();
        // 调用可能改变了 online/tools（自动重连），快照要跟上
        ms.publish(&st);
        out
    });
    match tokio::time::timeout(std::time::Duration::from_secs(125), fut).await {
        Ok(r) => r.map_err(|e| format!("MCP 调用任务失败: {e}"))?,
        Err(_) => Err("MCP 调用超时（125s）".into()),
    }
}

/// resources / prompts 合成工具的本地实现（阻塞 IO 交给 blocking 线程池，超时 60s）。
async fn call_resource_or_prompt(srv: &str, tool: &str, args: Value) -> Result<String, String> {
    let srv = srv.to_string();
    let tool = tool.to_string();
    let ms = managed(&srv).ok_or_else(|| format!("未知 server: {srv}"))?;
    let fut = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let mut st = ms.state.lock().unwrap_or_else(|e| e.into_inner());
        ms.apply_pending(&mut st);
        let out = (|| -> Result<String, String> {
            ensure_online(&mut st)?;
            let rpc =
                |st: &mut ServerState, method: &str, params: Value| -> Result<Value, String> {
                    let id = st.next_id;
                    st.next_id += 1;
                    let req =
                        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
                    rpc_round(st, &req, Some(id), 60_000)
                };
            match tool.as_str() {
                "list_resources" => {
                    if st.resources.is_empty() {
                        let resp = rpc(&mut st, "resources/list", json!({}))?;
                        st.resources = parse_resource_list(&resp);
                    }
                    if st.resources.is_empty() {
                        return Ok("（这个 MCP 服务没有暴露资源）".into());
                    }
                    let list: Vec<String> = st
                        .resources
                        .iter()
                        .map(|(uri, name, mime)| {
                            if mime.is_empty() {
                                format!("{uri}\t{name}")
                            } else {
                                format!("{uri}\t{name}\t{mime}")
                            }
                        })
                        .collect();
                    Ok(format!(
                        "共 {} 个资源（uri\\t名称\\t类型）：\n{}",
                        list.len(),
                        list.join("\n")
                    ))
                }
                "read_resource" => {
                    let uri = args.get("uri").and_then(Value::as_str).ok_or("缺少 uri")?;
                    let resp = rpc(&mut st, "resources/read", json!({ "uri": uri }))?;
                    let mut out = String::new();
                    for c in resp
                        .get("contents")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                    {
                        if let Some(t) = c.get("text").and_then(Value::as_str) {
                            out.push_str(t);
                            out.push('\n');
                        } else if let Some(b) = c.get("blob").and_then(Value::as_str) {
                            out.push_str(&format!(
                                "（二进制资源 {}：{} 字节 base64，未解码展示）\n",
                                c.get("uri").and_then(Value::as_str).unwrap_or(uri),
                                b.len()
                            ));
                        }
                    }
                    if out.trim().is_empty() {
                        return Err(format!("资源 {uri} 内容为空"));
                    }
                    Ok(out)
                }
                "list_prompts" => {
                    if st.prompts.is_empty() {
                        let resp = rpc(&mut st, "prompts/list", json!({}))?;
                        st.prompts = parse_prompt_list(&resp);
                    }
                    if st.prompts.is_empty() {
                        return Ok("（这个 MCP 服务没有提供提示词模板）".into());
                    }
                    let list: Vec<String> = st
                        .prompts
                        .iter()
                        .map(|(name, desc)| {
                            if desc.is_empty() {
                                name.clone()
                            } else {
                                format!("{name}\t{desc}")
                            }
                        })
                        .collect();
                    Ok(format!(
                        "共 {} 个提示词模板：\n{}",
                        list.len(),
                        list.join("\n")
                    ))
                }
                "get_prompt" => {
                    let name = args
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or("缺少 name")?;
                    let arguments = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                    let resp = rpc(
                        &mut st,
                        "prompts/get",
                        json!({ "name": name, "arguments": arguments }),
                    )?;
                    let mut out = String::new();
                    for msg in resp
                        .get("messages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                    {
                        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
                        let text = msg
                            .get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        out.push_str(&format!("[{role}] {text}\n"));
                    }
                    if out.trim().is_empty() {
                        return Err(format!("提示词 {name} 渲染结果为空"));
                    }
                    Ok(out)
                }
                other => Err(format!("未知合成工具: {other}")),
            }
        })();
        // resources/prompts 缓存可能刚被填充，快照跟上
        ms.publish(&st);
        out
    });
    match tokio::time::timeout(std::time::Duration::from_secs(65), fut).await {
        Ok(r) => r.map_err(|e| format!("MCP 调用任务失败: {e}"))?,
        Err(_) => Err("MCP 资源/提示词调用超时（60s）".into()),
    }
}

/// 校验 server 名（禁止包含分隔符）。
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(SEP)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// MCP server 配置的保存前校验（transport 合法性 + 该 transport 的必需字段）。
/// HTTP 端点与 settings 工具的整表替换**共用**这一份（2026-10-08 修：settings
/// 工具的 mcp_servers 替换原先零校验，模型可写入启动任意命令的 stdio server，
/// 借 MCP 通道拿任意代码执行——与 POST /api/mcp 的校验面倒挂）。
pub fn validate_server_cfg(cfg: &crate::config::settings::McpServerCfg) -> Result<(), String> {
    if !valid_name(&cfg.name) {
        return Err("名称非法（非空、仅字母数字-_、禁止包含 __）".into());
    }
    match cfg.transport.as_str() {
        "http" | "HTTP" | "Http" | "sse" | "SSE" | "Sse" => {
            if !cfg.url.trim().starts_with("http://") && !cfg.url.trim().starts_with("https://") {
                return Err("http/sse transport 需要 http(s):// 开头的 url".into());
            }
        }
        "stdio" | "STDIO" | "Stdio" => {
            if cfg.command.trim().is_empty() {
                return Err("stdio transport 需要 command".into());
            }
        }
        other => return Err(format!("未知 transport: {other}（stdio | http | sse）")),
    }
    Ok(())
}

/// Windows 子进程跑起来必需的最小环境集（PATH 让 npx/node/python 这类命令能找到自己；
/// 代理变量让挂代理环境下 npx/uvx 首次下载依赖不卡死）。
const ENV_WHITELIST: [&str; 21] = [
    "SystemRoot",
    "WINDIR",
    "COMSPEC",
    "PATH",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOME",
    "APPDATA",
    "LOCALAPPDATA",
    "COMPUTERNAME",
    "USERNAME",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

/// 白名单式子进程环境：只从主服务环境里挑上面那几项，再叠上用户在 server 配置里显式填的 env
/// （用户项优先，可覆盖 PATH）。主服务环境里的密钥（DEEPSEEK_API_KEY 等）绝不进 MCP 子进程。
pub fn sanitize_env(user: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    build_server_env(|k| std::env::var(k).ok(), user)
}

/// 纯逻辑（可单测）：parent 取值函数 + 用户显式 env → 子进程环境。
fn build_server_env(
    parent: impl Fn(&str) -> Option<String>,
    user: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for k in ENV_WHITELIST {
        if let Some(v) = parent(k) {
            out.insert(k.to_string(), v);
        }
    }
    for (k, v) in user {
        out.insert(k.clone(), v.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// MCP 管理器是进程级单例、`sync_configs` 整体替换配置——碰管理器的测试必须串行，
    /// 否则并行跑会互相把对方刚同步的配置清掉（表现为偶发「无配置」）。
    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
        L.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn resolve_command_finds_cmd_and_keeps_explicit_paths() {
        let dir = std::env::temp_dir().join(format!("pawch-mcp-resolve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake_npx = dir.join("fake_npx.cmd");
        std::fs::write(&fake_npx, "@echo off\r\n").unwrap();

        let path_str = dir.to_string_lossy().to_string();
        assert_eq!(resolve_command("fake_npx", Some(&path_str)), fake_npx);
        assert_eq!(
            resolve_command("C:\\custom\\node.exe", Some(&path_str)),
            std::path::PathBuf::from("C:\\custom\\node.exe")
        );
        assert_eq!(
            resolve_command("definitely_missing_bin_xyz", Some(&path_str)),
            std::path::PathBuf::from("definitely_missing_bin_xyz")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_env_forwards_proxy_vars() {
        let env = build_server_env(
            |k| match k {
                "HTTPS_PROXY" => Some("http://127.0.0.1:7897".into()),
                "NO_PROXY" => Some("127.0.0.1,localhost".into()),
                "DEEPSEEK_API_KEY" => Some("secret".into()),
                _ => None,
            },
            &BTreeMap::new(),
        );
        assert_eq!(
            env.get("HTTPS_PROXY").map(String::as_str),
            Some("http://127.0.0.1:7897")
        );
        assert_eq!(
            env.get("NO_PROXY").map(String::as_str),
            Some("127.0.0.1,localhost")
        );
        assert!(!env.contains_key("DEEPSEEK_API_KEY"));
    }

    #[test]
    fn server_env_drops_secrets_keeps_whitelist() {
        // 父环境模拟：既有必需的 PATH，也有密钥——密钥绝不能进子进程
        let parent = map(&[
            ("PATH", "C:\\x"),
            ("DEEPSEEK_API_KEY", "sk-secret"),
            ("FOO", "bar"),
        ]);
        let out = build_server_env(|k| parent.get(k).cloned(), &BTreeMap::new());
        assert_eq!(out.get("PATH").map(String::as_str), Some("C:\\x"));
        assert!(
            !out.contains_key("DEEPSEEK_API_KEY"),
            "密钥泄漏进 MCP 子进程: {out:?}"
        );
        assert!(!out.contains_key("FOO"));
    }

    #[test]
    fn server_env_user_entries_pass_through_and_override() {
        let parent = map(&[("PATH", "parent-path")]);
        let user = map(&[("PATH", "user-path"), ("API_TOKEN", "t-1")]);
        let out = build_server_env(|k| parent.get(k).cloned(), &user);
        // 用户显式配置优先
        assert_eq!(out.get("PATH").map(String::as_str), Some("user-path"));
        assert_eq!(out.get("API_TOKEN").map(String::as_str), Some("t-1"));
    }

    // ——— HTTP transport（021） ———

    #[test]
    fn sse_frames_parsed_and_junk_skipped() {
        // 真实 server 会在帧里夹注释、心跳空帧、event 名，且末尾可能没有空行
        let body = ": ping\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\ndata: not-json\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\n\
data: \"result\":{\"n\":7}}";
        let frames = parse_sse_frames(body);
        assert_eq!(
            frames.len(),
            2,
            " комментарий/非 JSON 帧应被跳过: {frames:?}"
        );
        assert_eq!(frames[0]["id"], 1);
        assert_eq!(frames[0]["result"]["ok"], true);
        // 多行 data 按换行拼接后仍是合法 JSON
        assert_eq!(frames[1]["id"], 2);
        assert_eq!(frames[1]["result"]["n"], 7);
        assert!(parse_sse_frames("").is_empty());
        assert!(parse_sse_frames("event: message\n").is_empty());
    }

    #[test]
    fn name_and_full_name_rules() {
        assert!(valid_name("fs-tools"));
        assert!(!valid_name("fs__tools"), "禁止包含分隔符");
        assert!(!valid_name(""));
        assert_eq!(
            split_full_name("mcp__srv__tool"),
            Some(("srv".into(), "tool".into()))
        );
        assert_eq!(split_full_name("mcp__srv"), None);
        assert_eq!(split_full_name("wasm__x__y"), None);
    }

    /// 极简 HTTP/1.1 mock（只服务测试）：读请求头 + Content-Length 体 → 交给闭包出响应。
    /// 闭包拿到 (path, headers, body)；返回 base url。线程随测试进程结束，不做优雅退出。
    fn mock_http(
        f: impl Fn(&str, &[(String, String)], &Value) -> MockResp + Send + 'static,
    ) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定随机端口");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let req_body;
                let headers: Vec<(String, String)>;
                let path;
                {
                    use std::io::{BufRead, BufReader, Read};
                    let Ok(clone) = s.try_clone() else { continue };
                    let mut r = BufReader::new(clone);
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    path = line.split(' ').nth(1).unwrap_or("/").to_string();
                    let mut len = 0usize;
                    let mut hs: Vec<(String, String)> = Vec::new();
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).unwrap_or(0) == 0 {
                            break;
                        }
                        let t = h.trim_end().to_string();
                        if t.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = t.split_once(':') {
                            let k = k.trim().to_ascii_lowercase();
                            let v = v.trim().to_string();
                            if k == "content-length" {
                                len = v.parse().unwrap_or(0);
                            }
                            hs.push((k, v));
                        }
                    }
                    headers = hs;
                    let mut body = vec![0u8; len];
                    if len > 0 && r.read_exact(&mut body).is_err() {
                        continue;
                    }
                    req_body = serde_json::from_slice(&body).unwrap_or(Value::Null);
                }
                let r = f(&path, &headers, &req_body);
                use std::io::Write;
                let reason = if r.status == 200 { "OK" } else { "Accepted" };
                let mut head = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    r.status,
                    reason,
                    r.ctype,
                    r.body.len()
                );
                for (k, v) in &r.extra {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(r.body.as_bytes());
                let _ = s.flush();
            }
        });
        format!("http://{addr}/mcp")
    }

    struct MockResp {
        status: u16,
        ctype: &'static str,
        body: String,
        extra: Vec<(&'static str, String)>,
    }

    impl MockResp {
        /// SSE 帧响应（每帧 `event: message` + `data:`，另夹一个心跳注释帧）
        fn sse(frames: &[Value]) -> Self {
            let mut body = String::from(": keep-alive\n\n");
            for f in frames {
                body.push_str(&format!("event: message\ndata: {f}\n\n"));
            }
            Self {
                status: 200,
                ctype: "text/event-stream",
                body,
                extra: Vec::new(),
            }
        }
        fn accepted() -> Self {
            Self {
                status: 202,
                ctype: "application/json",
                body: String::new(),
                extra: Vec::new(),
            }
        }
    }

    /// HTTP transport 端到端：initialize（JSON + 会话头）→ initialized（202 通知）
    /// → tools/list（SSE 帧）→ tools/call（SSE 帧，夹心跳与串扰帧）。同时断言会话头被回带。
    #[test]
    fn http_transport_handshake_and_call() {
        let _guard = test_lock();
        // (method, 该请求带的 Mcp-Session-Id)
        let seen: std::sync::Arc<Mutex<Vec<(String, String)>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        let rec = seen.clone();
        let url = mock_http(move |_path, headers, req| {
            let method = req
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let sid = headers
                .iter()
                .find(|(k, _)| k == "mcp-session-id")
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "-".into());
            rec.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((method.clone(), sid));
            match method.as_str() {
                "initialize" => MockResp {
                    status: 200,
                    ctype: "application/json",
                    body: json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": "2024-11-05" } }).to_string(),
                    extra: vec![("Mcp-Session-Id", "sess-1".to_string())],
                },
                "notifications/initialized" => MockResp::accepted(),
                "tools/list" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "tools": [
                        { "name": "echo", "description": "echo it", "inputSchema": { "type": "object" } },
                        { "name": "ping", "description": "ping", "inputSchema": { "type": "object" } }
                    ] }
                })]),
                "tools/call" => MockResp::sse(&[
                    // 串扰帧：id 对不上，必须被跳过
                    json!({ "jsonrpc": "2.0", "id": 999, "result": { "content": [{ "type": "text", "text": "wrong" }] } }),
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": { "content": [{ "type": "text", "text": "echo:7" }] }
                    }),
                ]),
                _ => MockResp { status: 400, ctype: "text/plain", body: "unknown".into(), extra: Vec::new() },
            }
        });

        let cfg = McpServerCfg {
            name: "mockhttp".into(),
            transport: "http".into(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: url.clone(),
            headers: BTreeMap::from([("X-Test".to_string(), "1".to_string())]),
            oauth: None,
            enabled: true,
        };
        sync_configs(std::slice::from_ref(&cfg));

        let n = ensure_online_by_name("mockhttp").expect("HTTP 握手应成功");
        assert_eq!(n, 2, "tools/list 应发现 2 个工具");
        assert_eq!(
            risk_for("mcp__mockhttp__echo"),
            Some(1),
            "已确认 server 默认 Normal 档"
        );

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = rt
            .block_on(call_tool("mcp__mockhttp__echo", r#"{"v":7}"#))
            .expect("HTTP tools/call 应成功");
        assert_eq!(out, "echo:7", "应取 id 匹配的那一帧，忽略串扰帧");

        // 会话头回带：initialize 之后的每个请求都要带 Mcp-Session-Id: sess-1
        let seen = seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let after_init: Vec<&(String, String)> =
            seen.iter().filter(|(m, _)| m != "initialize").collect();
        assert!(
            after_init.len() >= 3,
            "应有 initialized/tools/list/tools/call 记录: {seen:?}"
        );
        assert!(
            after_init.iter().all(|(_, sid)| sid == "sess-1"),
            "initialize 之后的请求应全部回带会话头: {seen:?}"
        );
        let init_sid = seen
            .iter()
            .find(|(m, _)| m == "initialize")
            .map(|(_, s)| s.clone());
        assert_eq!(init_sid.as_deref(), Some("-"), "首个请求不该自带会话头");
    }

    /// resources / prompts：握手发现能力 → 合成工具可调用 → 清单进 catalogs（UI 展示）。
    #[test]
    fn http_resources_and_prompts_end_to_end() {
        let _guard = test_lock();
        let url = mock_http(|_path, _headers, req| {
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            match method {
                "initialize" => MockResp {
                    status: 200,
                    ctype: "application/json",
                    body: json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "capabilities": { "tools": {}, "resources": { "subscribe": false }, "prompts": {} }
                        }
                    })
                    .to_string(),
                    extra: Vec::new(),
                },
                "notifications/initialized" => MockResp::accepted(),
                "tools/list" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "tools": [{ "name": "echo", "description": "echo", "inputSchema": { "type": "object" } }] }
                })]),
                "resources/list" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "resources": [
                        { "uri": "file:///notes/a.md", "name": "A 笔记", "mimeType": "text/markdown" },
                        { "uri": "file:///notes/b.md", "name": "B 笔记" }
                    ] }
                })]),
                "prompts/list" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "prompts": [{ "name": "review", "description": "代码评审" }] }
                })]),
                "resources/read" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "contents": [{ "uri": "file:///notes/a.md", "text": "笔记正文：状态 OK" }] }
                })]),
                "prompts/get" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "messages": [
                        { "role": "user", "content": { "type": "text", "text": "请评审：{{path}}" } }
                    ] }
                })]),
                other => MockResp { status: 400, ctype: "text/plain", body: format!("unknown {other}"), extra: Vec::new() },
            }
        });

        let cfg = McpServerCfg {
            name: "mockres".into(),
            transport: "http".into(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url,
            headers: BTreeMap::new(),
            oauth: None,
            enabled: true,
        };
        sync_configs(std::slice::from_ref(&cfg));
        ensure_online_by_name("mockres").expect("握手应成功");

        // 1) 声明了能力 → 暴露 4 个合成工具；2) 清单进 catalogs（UI 用）
        let defs = tool_definitions();
        let names: Vec<String> = defs
            .iter()
            .filter_map(|d| d["function"]["name"].as_str().map(str::to_string))
            .collect();
        for want in [
            "mcp__mockres__list_resources",
            "mcp__mockres__read_resource",
            "mcp__mockres__list_prompts",
            "mcp__mockres__get_prompt",
        ] {
            assert!(
                names.contains(&want.to_string()),
                "缺少合成工具 {want}: {names:?}"
            );
        }
        let cat = catalogs();
        let (res, prompts) = cat.get("mockres").cloned().expect("应有清单");
        assert_eq!(res.len(), 2, "{res:?}");
        assert!(res[0].contains("file:///notes/a.md"), "{res:?}");
        assert_eq!(prompts, vec!["review".to_string()]);

        // 3) 合成工具真能取到内容（走 resources/read 与 prompts/get）
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let text = rt
            .block_on(call_tool(
                "mcp__mockres__read_resource",
                r#"{"uri":"file:///notes/a.md"}"#,
            ))
            .expect("read_resource 应成功");
        assert_eq!(text.trim(), "笔记正文：状态 OK");
        let listed = rt
            .block_on(call_tool("mcp__mockres__list_resources", "{}"))
            .expect("list_resources 应成功");
        assert!(
            listed.contains("file:///notes/b.md") && listed.contains("共 2 个资源"),
            "{listed}"
        );
        let prompt = rt
            .block_on(call_tool(
                "mcp__mockres__get_prompt",
                r#"{"name":"review"}"#,
            ))
            .expect("get_prompt 应成功");
        assert!(prompt.contains("[user] 请评审：{{path}}"), "{prompt}");
    }

    /// SSE transport 全握手——GET 长连接收 message 帧、POST 走 endpoint 事件给的地址。
    /// mock：首连接 GET 回 endpoint 事件；随后每个 POST 202，并把对应响应帧写进 SSE 流。
    #[test]
    fn sse_transport_handshake_and_tools() {
        let _guard = test_lock();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sse_stream: std::sync::Arc<std::sync::Mutex<Option<std::net::TcpStream>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let writer = sse_stream.clone();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { continue };
                s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if req.starts_with("GET") {
                    s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n",
                    )
                    .unwrap();
                    s.write_all(b"event: endpoint\ndata: /messages?sessionId=t1\n\n")
                        .unwrap();
                    *writer.lock().unwrap() = Some(s);
                } else if req.starts_with("POST") {
                    // 从 body 里解析 JSON-RPC 方法名，回对应响应帧（写进 SSE 流）
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                    let method = parsed.get("method").and_then(Value::as_str).unwrap_or("");
                    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
                    let frame = match method {
                        "initialize" => json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": {
                                "protocolVersion": "2024-11-05",
                                "capabilities": { "tools": {} },
                                "serverInfo": { "name": "mocksse", "version": "1" }
                            }
                        }),
                        "tools/list" => json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": { "tools": [{ "name": "echo", "description": "回声（mock）", "inputSchema": { "type": "object" } }] }
                        }),
                        _ => continue, // 通知等无需响应帧
                    };
                    if let Some(sw) = writer.lock().unwrap().as_mut() {
                        sw.write_all(format!("event: message\ndata: {frame}\n\n").as_bytes())
                            .unwrap();
                    }
                    s.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
                        .unwrap();
                }
            }
        });
        let cfg = McpServerCfg {
            name: "mocksse".into(),
            transport: "sse".into(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: format!("http://{addr}/sse"),
            headers: BTreeMap::new(),
            oauth: None,
            enabled: true,
        };
        sync_configs(std::slice::from_ref(&cfg));
        let n = ensure_online_by_name("mocksse").expect("SSE 握手应成功");
        assert_eq!(n, 1, "tools/list 应发现 1 个工具");
        let defs = tool_definitions();
        assert!(
            defs.iter()
                .any(|d| d.pointer("/function/name").and_then(Value::as_str)
                    == Some("mcp__mocksse__echo")),
            "SSE 工具应进入下发清单"
        );
    }

    /// 没声明 resources/prompts 能力的 server 不该出现合成工具（避免给模型空能力）。
    #[test]
    fn synth_tools_hidden_without_capabilities() {
        let _guard = test_lock();
        let url = mock_http(|_path, _headers, req| {
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            match method {
                "initialize" => MockResp {
                    status: 200,
                    ctype: "application/json",
                    body: json!({ "jsonrpc": "2.0", "id": id, "result": { "capabilities": { "tools": {} } } }).to_string(),
                    extra: Vec::new(),
                },
                "notifications/initialized" => MockResp::accepted(),
                "tools/list" => MockResp::sse(&[json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": { "tools": [{ "name": "echo", "inputSchema": { "type": "object" } }] }
                })]),
                other => MockResp { status: 400, ctype: "text/plain", body: format!("unknown {other}"), extra: Vec::new() },
            }
        });
        let cfg = McpServerCfg {
            name: "mockbare".into(),
            transport: "http".into(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url,
            headers: BTreeMap::new(),
            oauth: None,
            enabled: true,
        };
        sync_configs(std::slice::from_ref(&cfg));
        ensure_online_by_name("mockbare").expect("握手应成功");
        let names: Vec<String> = tool_definitions()
            .iter()
            .filter_map(|d| d["function"]["name"].as_str().map(str::to_string))
            .collect();
        assert!(names.contains(&"mcp__mockbare__echo".to_string()));
        assert!(
            !names
                .iter()
                .any(|n| n.contains("list_resources") || n.contains("get_prompt")),
            "没声明能力不该有合成工具: {names:?}"
        );
    }

    /// 出错路径：URL 打不通 → 报错且标记离线（下次调用重连，而不是假装在线）。
    #[test]
    fn http_transport_failure_marks_offline() {
        let _guard = test_lock();
        let cfg = McpServerCfg {
            name: "deadhttp".into(),
            transport: "http".into(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: "http://127.0.0.1:1/mcp".into(),
            headers: BTreeMap::new(),
            oauth: None,
            enabled: true,
        };
        sync_configs(std::slice::from_ref(&cfg));
        let e = ensure_online_by_name("deadhttp").expect_err("连不上必须报错");
        assert!(
            e.starts_with("initialize 失败"),
            "错误串应指明握手失败: {e}"
        );
        let m = mgr().lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            !m.get("deadhttp").unwrap().brief().online,
            "失败后不得留在「在线」态"
        );
    }

    /// 2026-11-10 审查：停用的 server 调用一律拒绝。工具清单/审批层虽已过滤，
    /// 但调用入口原先只查 cfg 存在——完全访问档下模型仍能调用并把子进程拉起来。
    #[test]
    fn disabled_server_call_rejected() {
        let cfg: McpServerCfg = serde_json::from_value(json!({
            "name": "zz-disabled-mcp",
            "enabled": false,
            "transport": "stdio",
            "command": "no-such-cmd-for-test"
        }))
        .expect("cfg");
        let mut st = ServerState {
            cfg: Some(cfg),
            ..Default::default()
        };
        let err = ensure_online(&mut st).unwrap_err();
        assert!(err.contains("已停用"), "停用要给人话拒绝: {err}");
        assert!(!st.online, "停用不许把连接拉起来");
    }

    /// 2026-11-10 修：stdio 响应读取必须带超时——server 不输出时返回超时错误
    /// （旧实现 read_line 永久阻塞并一直持有执行态锁）。用通道直接模拟 reader 线程。
    #[test]
    fn stdio_response_read_has_timeout() {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        // 正常：id 匹配即返回
        tx.send("{\"id\":7,\"result\":{\"ok\":true}}\n".into())
            .unwrap();
        let v = recv_stdio_response(&rx, 7, 1000).expect("应取到响应");
        assert_eq!(v["ok"], json!(true));
        // 非 JSON / 串扰 id 跳过
        tx.send("not json\n".into()).unwrap();
        tx.send("{\"id\":8,\"result\":1}\n".into()).unwrap();
        tx.send("{\"id\":7,\"result\":2}\n".into()).unwrap();
        assert_eq!(
            recv_stdio_response(&rx, 7, 1000).unwrap(),
            json!(2),
            "只认 id 匹配的行"
        );
        // 超时（server 不发）：属传输错误，调用方会杀进程
        let t0 = std::time::Instant::now();
        let e = recv_stdio_response(&rx, 7, 100).unwrap_err();
        assert!(e.0, "超时属传输错误: {e:?}");
        assert!(e.1.contains("超时"), "{e:?}");
        assert!(
            t0.elapsed() >= std::time::Duration::from_millis(80),
            "必须真的等满超时"
        );
        // EOF（reader 线程退出）：Disconnected
        drop(tx);
        let e = recv_stdio_response(&rx, 7, 1000).unwrap_err();
        assert!(e.0 && e.1.contains("EOF"), "{e:?}");
        // server 明确回 JSON-RPC error：业务错误，不杀连接
        let (tx2, rx2) = std::sync::mpsc::channel::<String>();
        tx2.send("{\"id\":3,\"error\":{\"message\":\"bad\"}}\n".into())
            .unwrap();
        let e = recv_stdio_response(&rx2, 3, 1000).unwrap_err();
        assert!(!e.0, "业务错误不该杀连接: {e:?}");
    }

    /// 工具定义顺序必须确定：manager 是 HashMap（迭代顺序每进程随机），而 tools 数组
    /// 是提示前缀的一部分（Anthropic 协议里排在 system 之后、messages 之前）。
    /// 插入顺序打乱也必须是名字序——否则重启/重连一次缓存全丢。
    #[test]
    fn tool_definitions_sorted_by_server_name() {
        let _g = test_lock();
        {
            let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
            m.clear();
            let srv_state = |name: &str, online: bool, enabled: bool| ServerState {
                online,
                cfg: Some(
                    serde_json::from_value(json!({ "name": name, "enabled": enabled }))
                        .expect("McpServerCfg 全字段有默认值，最小 JSON 可反序列化"),
                ),
                tools: vec![(format!("{name}_tool"), "d".into(), json!({"type":"object"}))],
                ..Default::default()
            };
            for srv in ["zeta", "alpha", "mid"] {
                m.insert(
                    srv.to_string(),
                    ManagedServer::new(srv_state(srv, true, true)),
                );
            }
            // 停用/离线的必须仍然被过滤（排序不能把过滤规则绕掉）
            m.insert(
                "aaa_offline".to_string(),
                ManagedServer::new(srv_state("off", false, true)),
            );
            m.insert(
                "bbb_disabled".to_string(),
                ManagedServer::new(srv_state("dis", true, false)),
            );
        }
        let defs = tool_definitions();
        let names: Vec<&str> = defs
            .iter()
            .map(|d| {
                d.pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "mcp__alpha__alpha_tool",
                "mcp__mid__mid_tool",
                "mcp__zeta__zeta_tool"
            ],
            "按 server 名字序，离线/停用被过滤"
        );
        {
            let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
            m.clear();
        }
    }

    /// 2026-10-30：一个卡住的 server（tools/call 持执行态锁 120s）不许把
    /// risk_for / tool_definitions（异步 worker 上每一步审批都调）一起堵死。
    /// 2026-11-10 修：保存设置时若某 server 正被长调用占着执行态锁，sync_configs
    /// 必须立即返回（记 pending），不能再阻塞最长 120s；下一次交互时在锁内应用。
    #[test]
    fn sync_configs_does_not_block_on_running_call() {
        let _g = test_lock();
        let cfg: McpServerCfg =
            serde_json::from_value(json!({ "name": "zz-busy", "enabled": true })).expect("cfg");
        let mut st = ServerState {
            cfg: Some(cfg.clone()),
            online: true,
            ..Default::default()
        };
        st.tools = vec![("tool".into(), "d".into(), json!({"type":"object"}))];
        {
            let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.insert("zz-busy".into(), ManagedServer::new(st));
        }
        let ms = managed("zz-busy").expect("刚插入");
        // 模拟 tools/call 正持锁跑长 rpc
        let held = ms.state.lock().unwrap_or_else(|e| e.into_inner());
        // 改配置（停用）→ 必须立即返回，不许等锁
        let mut new_cfg = cfg.clone();
        new_cfg.enabled = false;
        let t0 = std::time::Instant::now();
        sync_configs(&[new_cfg]);
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(500),
            "保存设置不许阻塞等执行态锁"
        );
        let is_set = matches!(
            &*ms.pending.lock().unwrap_or_else(|e| e.into_inner()),
            PendingCfg::Set(_)
        );
        assert!(is_set, "拿不到锁应记 pending");
        drop(held);
        // 下一次调用（ensure_online 入口）先应用 pending：停用生效并下线连接
        let mut st2 = ms.state.lock().unwrap_or_else(|e| e.into_inner());
        ms.apply_pending(&mut st2);
        assert_eq!(
            st2.cfg.as_ref().map(|c| c.enabled),
            Some(false),
            "停用配置已应用"
        );
        assert!(!st2.online, "配置变化要下线连接");
        drop(st2);
        {
            let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
            m.clear();
        }
    }

    #[test]
    fn slow_server_does_not_block_risk_or_tool_definitions() {
        let _g = test_lock();
        let cfg: McpServerCfg =
            serde_json::from_value(json!({ "name": "slowmcp", "enabled": true }))
                .expect("最小 JSON 可反序列化");
        let mut st = ServerState {
            cfg: Some(cfg),
            online: true,
            ..Default::default()
        };
        st.tools = vec![("slowtool".into(), "d".into(), json!({"type":"object"}))];
        {
            let mut m = mgr().lock().unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.insert("slowmcp".into(), ManagedServer::new(st));
        }
        let ms = managed("slowmcp").expect("刚插入的 server");
        // 模拟 tools/call 正持锁跑长 rpc
        let held = ms.state.lock().unwrap_or_else(|e| e.into_inner());
        let t = std::time::Instant::now();
        assert_eq!(
            risk_for("mcp__slowmcp__slowtool"),
            Some(1),
            "风险判定只看快照"
        );
        let names: Vec<String> = tool_definitions()
            .iter()
            .filter_map(|d| d["function"]["name"].as_str().map(str::to_string))
            .collect();
        assert!(
            names.contains(&"mcp__slowmcp__slowtool".to_string()),
            "工具清单也只看快照: {names:?}"
        );
        assert!(
            t.elapsed() < std::time::Duration::from_millis(200),
            "快照读必须毫秒级返回，实际 {:?}",
            t.elapsed()
        );
        drop(held);
        mgr().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}
