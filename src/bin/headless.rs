//! `pawch-headless` —— 跨平台无头 Agent 执行与 Linux CLI（Linux / WSL2 / Docker / Harbor / Windows 通用）。
//!
//! 直接复用 `pawch_agent::core::agent::run_task` 与共享核心模块，不启 HTTP 服务、不启桌面壳。
//! 支持：
//! - 位置参数、`--prompt`、`--prompt-file` 与 `stdin` 管道输入；
//! - `--output-format json|text|stream-json`（默认 `json` 保持 Harbor/脚本兼容，`stream-json` 输出 NDJSON 事件流）；
//! - XDG 持久化会话与 `--resume <ID>` / `--continue` / `--persist` / `--list-sessions`；
//! - Linux `bwrap` 文件系统隔离（`--sandbox off|auto|workspace-write|read-only`）与可选持久 Bash（`--persistent-shell`）；
//! - `SIGINT` / `SIGTERM` 优雅取消（回收子进程树并刷出报告）与规范 POSIX 退出码（0/1/2/3/124/130/143）。

use std::{
    fs::OpenOptions,
    future::Future,
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pawch_agent::{
    compact::CompactView,
    config::{AgentConfig, ContextConfig, MemoryConfig, RecoveryConfig, SandboxConfig},
    core::{
        agent::{
            AgentEvent, ApprovalGate, LoopChannels, LoopOutcome, run_task, truncate_utf16_suffix,
        },
        cancel::CancelFlag,
    },
    gateway::{Channel, ChatParams, Gateway},
    memory::Memory,
    sandbox,
    session::SessionManager,
};
use serde_json::{Value, json};

const EXIT_OK: i32 = 0;
const EXIT_ERROR: i32 = 1;
const EXIT_USAGE: i32 = 2;
const EXIT_STEP_LIMIT: i32 = 3;
const EXIT_TIMEOUT: i32 = 124;
const EXIT_SIGINT: i32 = 130;
const EXIT_SIGTERM: i32 = 143;

const CANCEL_NONE: u8 = 0;
const CANCEL_TIMEOUT: u8 = 1;
const CANCEL_SIGINT: u8 = 2;
const CANCEL_SIGTERM: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Json,
    Text,
    StreamJson,
}

impl OutputFormat {
    fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "json" => Ok(Self::Json),
            "text" | "plain" => Ok(Self::Text),
            "stream-json" | "jsonl" | "ndjson" => Ok(Self::StreamJson),
            other => bail!("不支持的 --output-format：{other}（可选：json | text | stream-json）"),
        }
    }
}

#[derive(Debug)]
struct CliArgs {
    workspace: PathBuf,
    prompt: Option<String>,
    prompt_file: Option<PathBuf>,
    positional_prompt: Option<String>,
    read_stdin_explicit: bool,
    system_extra: Option<PathBuf>,
    model: String,
    api_base: String,
    provider: Option<String>,
    thinking: Option<String>,
    api_key_env: Option<String>,
    api_key: Option<String>,
    profile: String,
    max_steps: u32,
    timeout_secs: u64,
    compact_percent: u8,
    no_compact: bool,
    vision: bool,
    verify_pass: bool,
    output_format: OutputFormat,
    json_out: Option<PathBuf>,
    trace_out: Option<PathBuf>,
    session_id: Option<String>,
    resume: Option<String>,
    continue_last: bool,
    persist: bool,
    list_sessions: bool,
    state_dir: Option<PathBuf>,
    sandbox_mode: String,
    persistent_shell: bool,
    verbose: bool,
}

impl Default for CliArgs {
    fn default() -> Self {
        let persistent_env = std::env::var("PAWCH_PERSISTENT_SHELL")
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        Self {
            workspace: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            prompt: None,
            prompt_file: None,
            positional_prompt: None,
            read_stdin_explicit: false,
            system_extra: None,
            model: std::env::var("PAWCH_MODEL").unwrap_or_else(|_| "deepseek-chat".to_string()),
            api_base: std::env::var("PAWCH_API_BASE")
                .unwrap_or_else(|_| "https://api.deepseek.com".to_string()),
            provider: std::env::var("PAWCH_PROVIDER")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            thinking: std::env::var("PAWCH_THINKING")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            api_key_env: None,
            api_key: None,
            profile: std::env::var("PAWCH_PROFILE").unwrap_or_else(|_| "coding".to_string()),
            max_steps: 80,
            timeout_secs: 1800,
            compact_percent: 85,
            no_compact: false,
            vision: false,
            verify_pass: false,
            output_format: OutputFormat::Json,
            json_out: None,
            trace_out: None,
            session_id: None,
            resume: None,
            continue_last: false,
            persist: false,
            list_sessions: false,
            state_dir: std::env::var("PAWCH_STATE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from),
            sandbox_mode: std::env::var("PAWCH_SANDBOX").unwrap_or_else(|_| "off".to_string()),
            persistent_shell: persistent_env,
            verbose: false,
        }
    }
}

fn print_help() {
    eprintln!(
        "用法: pawch-headless [选项] [PROMPT|-]\n\
         \n\
         输入方式（优先级：--prompt > --prompt-file > 位置参数 / stdin 管道）:\n\
           [PROMPT]                     直接传入任务提示词；传 `-` 或通过管道传入 stdin\n\
           -p, --prompt <TEXT>          任务提示词\n\
           --prompt-file <FILE>         从文件读取任务提示词\n\
           --system-extra <FILE>        附加系统提示词文件\n\
         \n\
         模型与循环选项:\n\
           -w, --workspace <DIR>        目标工作区目录（默认当前目录）\n\
           -m, --model <MODEL>          模型名（默认 env PAWCH_MODEL 或 deepseek-chat）\n\
           --api-base <URL>             OpenAI 兼容 API 地址（默认 env PAWCH_API_BASE）\n\
           --provider <ID>              供应商方言预设（如 deepseek/anthropic/gemini）\n\
           --thinking <LEVEL>           思考档位（off|low|medium|high|max）\n\
           --api-key-env <VAR>          从指定环境变量读取 API Key\n\
           --profile <coding|full>      工具集档位（默认 coding）\n\
           --max-steps <N>              最大决策步数（默认 80，0=不限）\n\
           --timeout-secs <SEC>         墙钟超时秒数（默认 1800）\n\
           --compact-percent <N>        自动压缩阈值百分比（默认 85）\n\
           --no-compact                 禁用自动上下文压缩\n\
           --vision                     主模型支持原生识图\n\
           --verify-pass                交付前启用 1 次轻量核验门禁\n\
         \n\
         输出与持久化选项:\n\
           --output-format <FMT>        输出格式：json（默认）| text | stream-json（NDJSON 实时流）\n\
           --json-out <FILE>            结果 JSON 写入文件\n\
           --trace-out <FILE>           逐步事件 JSONL 输出路径\n\
           --session-id <ID>            指定会话 ID（默认自动生成）\n\
           --persist                    将本轮会话持久化到状态目录（默认临时隔离目录）\n\
           --resume <SESSION_ID>        从状态目录恢复既有持久化会话继续对话\n\
           -c, --continue               恢复当前工作区最近一次持久化会话\n\
           --list-sessions              列出状态目录中的持久化会话并退出\n\
           --state-dir <DIR>            状态目录（默认 XDG_STATE_HOME/pawch-agent）\n\
         \n\
         Linux 执行与隔离选项:\n\
           --sandbox <MODE>             Unix 沙箱模式：off（默认）| auto | workspace-write | read-only\n\
           --persistent-shell           Unix 下启用会话级持久 Bash（保留 cd/export/venv）\n\
           -v, --verbose                打开详细日志输出\n\
           -V, --version                显示版本号\n\
           -h, --help                   显示此帮助\n\
         \n\
         退出码: 0=完成  1=错误  2=参数错误  3=步数上限  124=超时  130=SIGINT  143=SIGTERM"
    );
}

fn parse_args_from<I>(args_iter: I) -> Result<CliArgs>
where
    I: IntoIterator<Item = String>,
{
    let mut cfg = CliArgs::default();
    let mut it = args_iter.into_iter();
    let mut positional_only = false;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(arg) = it.next() {
        if positional_only {
            positionals.push(arg);
            continue;
        }
        let next_val = |flag: &str, iter: &mut std::vec::IntoIter<String>| -> Result<String> {
            iter.next().with_context(|| format!("参数 {flag} 缺少取值"))
        };
        let _ = &next_val;
        match arg.as_str() {
            "--" => positional_only = true,
            "-h" | "--help" => {
                print_help();
                std::process::exit(EXIT_OK);
            }
            "-V" | "--version" => {
                println!("pawch-headless {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(EXIT_OK);
            }
            "--workspace" | "-w" => {
                cfg.workspace = PathBuf::from(it.next().context("参数 --workspace 缺少取值")?);
            }
            "--prompt" | "-p" => {
                cfg.prompt = Some(it.next().context("参数 --prompt 缺少取值")?);
            }
            "--prompt-file" => {
                cfg.prompt_file = Some(PathBuf::from(
                    it.next().context("参数 --prompt-file 缺少取值")?,
                ));
            }
            "--system-extra" => {
                cfg.system_extra = Some(PathBuf::from(
                    it.next().context("参数 --system-extra 缺少取值")?,
                ));
            }
            "--model" | "-m" => {
                cfg.model = it.next().context("参数 --model 缺少取值")?;
            }
            "--api-base" => {
                cfg.api_base = it.next().context("参数 --api-base 缺少取值")?;
            }
            "--provider" => {
                cfg.provider = Some(it.next().context("参数 --provider 缺少取值")?);
            }
            "--thinking" => {
                cfg.thinking = Some(it.next().context("参数 --thinking 缺少取值")?);
            }
            "--api-key-env" => {
                cfg.api_key_env = Some(it.next().context("参数 --api-key-env 缺少取值")?);
            }
            "--api-key" => {
                cfg.api_key = Some(it.next().context("参数 --api-key 缺少取值")?);
            }
            "--profile" => {
                cfg.profile = it.next().context("参数 --profile 缺少取值")?;
            }
            "--max-steps" => {
                cfg.max_steps = it
                    .next()
                    .context("参数 --max-steps 缺少取值")?
                    .parse()
                    .context("--max-steps 必须是非负整数")?;
            }
            "--timeout-secs" => {
                cfg.timeout_secs = it
                    .next()
                    .context("参数 --timeout-secs 缺少取值")?
                    .parse()
                    .context("--timeout-secs 必须是非负整数")?;
            }
            "--compact-percent" => {
                cfg.compact_percent = it
                    .next()
                    .context("参数 --compact-percent 缺少取值")?
                    .parse()
                    .context("--compact-percent 必须是 0-100 整数")?;
            }
            "--no-compact" => cfg.no_compact = true,
            "--vision" => cfg.vision = true,
            "--verify-pass" => cfg.verify_pass = true,
            "--output-format" => {
                let raw = it.next().context("参数 --output-format 缺少取值")?;
                cfg.output_format = OutputFormat::parse(&raw)?;
            }
            "--json-out" => {
                cfg.json_out = Some(PathBuf::from(
                    it.next().context("参数 --json-out 缺少取值")?,
                ));
            }
            "--trace-out" => {
                cfg.trace_out = Some(PathBuf::from(
                    it.next().context("参数 --trace-out 缺少取值")?,
                ));
            }
            "--session-id" => {
                cfg.session_id = Some(it.next().context("参数 --session-id 缺少取值")?);
            }
            "--resume" => {
                cfg.resume = Some(it.next().context("参数 --resume 缺少取值")?);
                cfg.persist = true;
            }
            "--continue" | "-c" => {
                cfg.continue_last = true;
                cfg.persist = true;
            }
            "--persist" => cfg.persist = true,
            "--list-sessions" => {
                cfg.list_sessions = true;
                cfg.persist = true;
            }
            "--state-dir" => {
                cfg.state_dir = Some(PathBuf::from(
                    it.next().context("参数 --state-dir 缺少取值")?,
                ));
            }
            "--sandbox" => {
                cfg.sandbox_mode = it.next().context("参数 --sandbox 缺少取值")?;
            }
            "--persistent-shell" => cfg.persistent_shell = true,
            "--verbose" | "-v" => cfg.verbose = true,
            "-" => cfg.read_stdin_explicit = true,
            other if other.starts_with('-') => {
                bail!("未知参数: {other}（传 --help 查看用法）");
            }
            other => positionals.push(other.to_string()),
        }
    }
    if cfg.resume.is_some() && cfg.continue_last {
        bail!("--resume 与 --continue 不能同时指定");
    }
    if !positionals.is_empty() {
        cfg.positional_prompt = Some(positionals.join(" "));
    }
    Ok(cfg)
}

fn resolve_state_dir(args: &CliArgs) -> PathBuf {
    if let Some(d) = &args.state_dir {
        return d.clone();
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_STATE_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("pawch-agent");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("pawch-agent");
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("pawch-agent");
        }
    }
    std::env::temp_dir().join("pawch-agent-state")
}

fn default_session_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("headless-{}-{ts}", std::process::id())
}

fn resolve_api_key(args: &CliArgs) -> Result<String> {
    if let Some(k) = &args.api_key
        && !k.trim().is_empty()
    {
        return Ok(k.trim().to_string());
    }
    if let Some(var) = &args.api_key_env {
        let val = std::env::var(var).with_context(|| format!("环境变量 {var} 未设置"))?;
        if !val.trim().is_empty() {
            return Ok(val.trim().to_string());
        }
        bail!("环境变量 {var} 为空");
    }
    for var in [
        "PAWCH_API_KEY",
        "DEEPSEEK_API_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
    ] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Ok(val.trim().to_string());
        }
    }
    bail!(
        "未找到 API Key：请通过 --api-key-env <VAR> 指定，或设置 PAWCH_API_KEY / DEEPSEEK_API_KEY / OPENAI_API_KEY / ANTHROPIC_API_KEY"
    )
}

fn read_stdin_text() -> Result<String> {
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .context("读取 stdin 失败")?;
    Ok(buf)
}

fn resolve_prompt(args: &CliArgs) -> Result<String> {
    if let Some(p) = &args.prompt {
        if p.trim().is_empty() {
            bail!("--prompt 内容为空");
        }
        return Ok(p.clone());
    }
    if let Some(path) = &args.prompt_file {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("读取 --prompt-file 失败: {}", path.display()))?;
        if text.trim().is_empty() {
            bail!("--prompt-file 文件为空: {}", path.display());
        }
        return Ok(text);
    }
    let stdin_piped = args.read_stdin_explicit || !std::io::stdin().is_terminal();
    if let Some(pos) = &args.positional_prompt {
        if pos.trim().is_empty() {
            bail!("任务提示词为空");
        }
        // `git diff | pawch-headless "总结改动"`：位置参数 + 管道 stdin 自动拼接
        if stdin_piped {
            let piped = read_stdin_text()?;
            if !piped.trim().is_empty() {
                return Ok(format!("{}\n\n{}", pos.trim(), piped));
            }
        }
        return Ok(pos.clone());
    }
    if stdin_piped {
        let piped = read_stdin_text()?;
        if !piped.trim().is_empty() {
            return Ok(piped);
        }
        bail!("stdin 输入为空");
    }
    bail!(
        "缺少任务描述：请传入位置参数、--prompt <TEXT>、--prompt-file <FILE> 或通过 stdin 管道输入"
    )
}

fn build_system_prompt(ws: &Path, profile: &str, extra: Option<&Path>) -> Result<String> {
    let os_info = if cfg!(windows) {
        "Windows (cmd / powershell)"
    } else if cfg!(target_os = "macos") {
        "macOS (bash / sh)"
    } else {
        "Linux (bash / sh)"
    };
    let mut prompt = format!(
        "你是 Pawch Agent（无头执行模式）。\n\
         运行环境：{os_info}\n\
         工作区：{}\n\
         工具档位：{profile}\n\
         \n\
         请直接利用工具检查仓库、修改代码并运行测试验证结果，完成任务后给出简洁总结。\n\
         \n\
         执行原则：\n\
         1. 忠实复现：迁移或复刻已有模型、脚本、配置时，保持原有输入预处理、权重语义、参数含义和数值路径不变；不要为外部指标或标签擅自改动预处理或算法，除非任务明确要求。当任务或原代码未明确指定归一化/标准化公式时，不要擅自套用常见数据集的默认均值或方差，只做最基础的字面缩放。\n\
         2. 高效执行：读完关键文件后尽快写出可运行版本并验证，再按报错迭代；修改已有文件优先用 `edit_file` 局部修改，避免反复 `write_file` 整文件重写。简单批量操作尽量合并成一条命令以减少往返；脚本输出与总结保持简洁，只打印关键摘要与失败项；改完后用代表性输入跑一次端到端自检。单次 shell 的 `timeout_ms` 上限为 300000（5 分钟）；超过 5 分钟的长任务应放入后台并确认启动，不要用长 `sleep` 轮询或把后台启动与会超时的轮询写在同一条命令里。\n\
         3. 进程管理：清理或重启后台服务时只按明确 PID 或端口操作，避免 `pkill -f` / `killall` 等宽泛匹配，防止误杀自身或其他进程。\n\
         4. 独立完成：不要联网搜索或抄写题目答案、题解；不要调用外部专用求解器或第二个模型代做；只使用任务环境提供的工具、数据和本地计算，不要伪造或篡改测试结果。\n\
         5. 严格按字面交付：题目指定的文件名、路径、字段名、文案内容和输出格式须按字面精确匹配，题面或示例要求的命令与语法前缀符号按原样保留、不要省略，不要擅自增加额外包装、字段或改写措辞。",
        ws.display()
    );
    if let Some(p) = extra {
        let content = std::fs::read_to_string(p)
            .with_context(|| format!("读取 --system-extra 失败: {}", p.display()))?;
        if !content.trim().is_empty() {
            prompt.push_str("\n\n");
            prompt.push_str(content.trim());
        }
    }
    Ok(prompt)
}

/// 无头全自动审批闸门（容器/沙箱内无人工弹窗）。
struct HeadlessGate {
    session_id: String,
    sandbox_enabled: bool,
    file_tools_unconfined: bool,
}

impl ApprovalGate for HeadlessGate {
    fn needs_approval_for(&self, _tool: &str, _args_json: &str) -> bool {
        false
    }
    fn sandbox_enabled(&self) -> bool {
        self.sandbox_enabled
    }
    fn file_tools_unconfined(&self) -> bool {
        self.file_tools_unconfined
    }
    fn session_id(&self) -> &str {
        &self.session_id
    }
    fn ask(&self, _tool: &str, _args: &str) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async { true })
    }
}

#[derive(Default)]
struct Metrics {
    steps: u32,
    tool_calls: u64,
    tool_errors: u64,
    compactions: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    prompt_samples: u64,
    final_content: String,
    last_step_limit: Option<u32>,
}

fn append_trace(file: &Mutex<Option<std::fs::File>>, row: &Value) {
    if let Ok(mut guard) = file.lock()
        && let Some(f) = guard.as_mut()
    {
        let _ = writeln!(f, "{row}");
    }
}

fn emit_stream_json(row: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{row}");
    let _ = out.flush();
}

fn install_signal_handlers(cancel: Arc<CancelFlag>, cancel_reason: Arc<AtomicU8>) {
    // 第一次 SIGINT：设置优雅取消标志（核心循环整树回收子进程并落盘报告）；
    // 第二次 SIGINT：立即以 130 强制退出。
    let c_int = cancel.clone();
    let r_int = cancel_reason.clone();
    tokio::spawn(async move {
        let mut count = 0u8;
        while tokio::signal::ctrl_c().await.is_ok() {
            count = count.saturating_add(1);
            if count == 1 {
                let _ = r_int.compare_exchange(
                    CANCEL_NONE,
                    CANCEL_SIGINT,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
                c_int.set();
                eprintln!(
                    "\n[pawch-headless] 收到 SIGINT，正在优雅中止并回收子进程…（再按一次强制退出）"
                );
            } else {
                std::process::exit(EXIT_SIGINT);
            }
        }
    });

    #[cfg(unix)]
    {
        let c_term = cancel;
        let r_term = cancel_reason;
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
                if sigterm.recv().await.is_some() {
                    let _ = r_term.compare_exchange(
                        CANCEL_NONE,
                        CANCEL_SIGTERM,
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                    );
                    c_term.set();
                    eprintln!("[pawch-headless] 收到 SIGTERM，正在优雅中止并回收子进程…");
                }
                if sigterm.recv().await.is_some() {
                    std::process::exit(EXIT_SIGTERM);
                }
            }
        });
    }
}

fn classify_exit(
    outcome: LoopOutcome,
    step_limit: Option<u32>,
    cancel_reason: u8,
) -> (&'static str, &'static str, i32) {
    match outcome {
        LoopOutcome::Done if step_limit.is_some() => ("incomplete", "step_limit", EXIT_STEP_LIMIT),
        LoopOutcome::Done => ("completed", "final_answer", EXIT_OK),
        LoopOutcome::Cancelled => match cancel_reason {
            CANCEL_TIMEOUT => ("timeout", "timeout", EXIT_TIMEOUT),
            CANCEL_SIGINT => ("cancelled", "sigint", EXIT_SIGINT),
            CANCEL_SIGTERM => ("cancelled", "sigterm", EXIT_SIGTERM),
            _ => ("cancelled", "cancelled", EXIT_ERROR),
        },
    }
}

#[tokio::main]
async fn main() {
    match run_cli().await {
        Ok(code) => {
            if code != EXIT_OK {
                std::process::exit(code);
            }
        }
        Err(e) => {
            let msg = format!("{e:#}");
            eprintln!("pawch-headless: error: {msg}");
            let code = if msg.contains("未知参数")
                || msg.contains("缺少取值")
                || msg.contains("缺少任务描述")
                || msg.contains("不支持的 --")
                || msg.contains("不能同时指定")
                || msg.contains("SANDBOX_UNAVAILABLE")
            {
                EXIT_USAGE
            } else {
                EXIT_ERROR
            };
            std::process::exit(code);
        }
    }
}

async fn run_cli() -> Result<i32> {
    let args = parse_args_from(std::env::args().skip(1))?;
    let ws = std::fs::canonicalize(&args.workspace).unwrap_or_else(|_| args.workspace.clone());
    if !ws.is_dir() {
        bail!("工作区目录不存在: {}", ws.display());
    }

    // 列出持久化会话（免 API Key）
    if args.list_sessions {
        let state_dir = resolve_state_dir(&args);
        let mgr = SessionManager::new(&state_dir.join("logs"));
        let mut list = mgr.list();
        let ws_str = ws.display().to_string();
        list.retain(|m| m.workspace.is_empty() || m.workspace == ws_str);
        match args.output_format {
            OutputFormat::Json | OutputFormat::StreamJson => {
                println!("{}", serde_json::to_string_pretty(&list)?);
            }
            OutputFormat::Text => {
                if list.is_empty() {
                    println!("（当前工作区没有持久化会话）");
                } else {
                    for m in list {
                        println!(
                            "{}\t{}\t({} 条消息)\t{}",
                            m.id, m.updated_at, m.count, m.title
                        );
                    }
                }
            }
        }
        return Ok(EXIT_OK);
    }

    // Unix 沙箱模式初始化与强校验（对齐 DSH：显式要求隔离但 bwrap 不可用时绝不静默降级）
    #[cfg(unix)]
    let file_tools_unconfined = {
        let mode = sandbox::UnixSandboxMode::parse(&args.sandbox_mode)?;
        sandbox::set_unix_sandbox_mode(mode);
        if matches!(
            mode,
            sandbox::UnixSandboxMode::WorkspaceWrite | sandbox::UnixSandboxMode::ReadOnly
        ) {
            sandbox::probe_bwrap().map_err(|e| anyhow::anyhow!(e))?;
        }
        mode == sandbox::UnixSandboxMode::Off
    };
    #[cfg(not(unix))]
    let file_tools_unconfined = {
        let _ = &args.sandbox_mode;
        true
    };

    if args.persistent_shell {
        pawch_agent::tools::persistent_bash::set_enabled(true);
    }

    let prompt = resolve_prompt(&args)?;
    let api_key = resolve_api_key(&args)?;

    // 数据根目录：开启持久化/恢复时使用 XDG 状态目录；否则使用隔离临时目录（Harbor/CI 零污染）
    let persistent_mode = args.persist || args.resume.is_some() || args.continue_last;
    let temp_sid = args.session_id.clone().unwrap_or_else(default_session_id);
    let data_root = if persistent_mode {
        resolve_state_dir(&args)
    } else {
        std::env::temp_dir().join(format!("pawch-headless-{temp_sid}"))
    };
    let log_dir = data_root.join("logs");
    let _ = std::fs::create_dir_all(&log_dir);
    pawch_agent::config::init_data_root(&data_root);
    pawch_agent::observability::set_stdout_quiet(!args.verbose);
    pawch_agent::observability::init_full(
        &log_dir,
        "headless.jsonl",
        temp_sid.clone(),
        10 * 1024 * 1024,
        2,
    )?;
    pawch_agent::usage::init(&log_dir.join("usage"));

    // 持久化会话加载（--resume / --continue）
    let session_mgr = persistent_mode.then(|| Arc::new(SessionManager::new(&log_dir)));
    let (session_id, mut history, initial_compact, prior_anchor) =
        if let Some(mgr) = session_mgr.as_ref() {
            if let Some(rid) = &args.resume {
                let f = mgr.get(rid).with_context(|| {
                    format!("找不到要恢复的会话: {rid}（目录 {}）", log_dir.display())
                })?;
                let cview = f.compact.as_ref().map(CompactView::from_record);
                let anchor = f.usage.as_ref().and_then(|u| u.anchor());
                (f.id, f.messages, cview, anchor)
            } else if args.continue_last {
                let ws_str = ws.display().to_string();
                let picked = mgr
                    .list()
                    .into_iter()
                    .find(|m| m.workspace == ws_str)
                    .or_else(|| mgr.list().into_iter().next())
                    .with_context(|| {
                        format!(
                            "当前工作区没有可继续的持久化会话（目录 {}）",
                            log_dir.display()
                        )
                    })?;
                let f = mgr
                    .get(&picked.id)
                    .with_context(|| format!("读取会话失败: {}", picked.id))?;
                let cview = f.compact.as_ref().map(CompactView::from_record);
                let anchor = f.usage.as_ref().and_then(|u| u.anchor());
                (f.id, f.messages, cview, anchor)
            } else {
                let sid = args.session_id.clone().unwrap_or_else(|| mgr.new_id());
                if let Some(f) = mgr.get(&sid) {
                    let cview = f.compact.as_ref().map(CompactView::from_record);
                    let anchor = f.usage.as_ref().and_then(|u| u.anchor());
                    (f.id, f.messages, cview, anchor)
                } else {
                    (sid, Vec::new(), None, None)
                }
            }
        } else {
            (temp_sid, Vec::new(), None, None)
        };

    history.push(json!({ "role": "user", "content": prompt }));

    let system_prompt = build_system_prompt(&ws, &args.profile, args.system_extra.as_deref())?;

    let trace_file = if let Some(path) = &args.trace_out {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("打开 --trace-out 失败: {}", path.display()))?;
        Mutex::new(Some(f))
    } else {
        Mutex::new(None)
    };

    if args.output_format == OutputFormat::StreamJson {
        emit_stream_json(&json!({
            "event": "session",
            "session_id": session_id,
            "workspace": ws.display().to_string(),
            "model": args.model,
            "resumed": args.resume.is_some() || args.continue_last,
        }));
    }

    let gateway = Arc::new(Gateway::new());
    let inferred_provider = args.provider.clone().or_else(|| {
        let m = args.model.to_ascii_lowercase();
        let b = args.api_base.to_ascii_lowercase();
        if m.contains("deepseek") || b.contains("deepseek.com") {
            Some("deepseek".to_string())
        } else {
            None
        }
    });
    let params = ChatParams {
        provider_id: inferred_provider,
        thinking: args.thinking.clone(),
        vision: args.vision,
        ..ChatParams::default()
    };
    let primary = Channel::new(&args.api_base, &args.model, &api_key, params);
    let transcripts_dir = session_mgr.as_ref().map(|m| m.transcripts_dir());
    let channels = LoopChannels {
        primary,
        fallbacks: Vec::new(),
        downgrade: None,
        vision: None,
        budget_hit: Arc::new(AtomicBool::new(false)),
        subagents: None,
        prior_anchor,
        summary: None,
        compact_enabled: !args.no_compact,
        compact_percent: args.compact_percent,
        transcripts_dir,
        verify_pass: args.verify_pass,
        runtime_context: Vec::new(),
    };

    let agent_cfg = AgentConfig {
        max_steps: args.max_steps,
        ..AgentConfig::default()
    };
    let sandbox_cfg = SandboxConfig {
        timeout_ms: 120_000,
        ..SandboxConfig::default()
    };
    let ctx_cfg = ContextConfig::default();
    let rec_cfg = RecoveryConfig::default();
    let mem = Memory::open(&ws, &MemoryConfig::default());
    let gate = HeadlessGate {
        session_id: session_id.clone(),
        sandbox_enabled: cfg!(windows),
        file_tools_unconfined,
    };
    let cancel = Arc::new(CancelFlag::new());
    let cancel_reason = Arc::new(AtomicU8::new(CANCEL_NONE));
    install_signal_handlers(cancel.clone(), cancel_reason.clone());

    let cancel_timer = cancel.clone();
    let reason_timer = cancel_reason.clone();
    let timeout_secs = args.timeout_secs;
    if timeout_secs > 0 {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(timeout_secs)).await;
            let _ = reason_timer.compare_exchange(
                CANCEL_NONE,
                CANCEL_TIMEOUT,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            cancel_timer.set();
        });
    }

    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let metrics_ev = metrics.clone();
    let trace_ref = Arc::new(trace_file);
    let trace_ev = trace_ref.clone();
    let output_fmt = args.output_format;
    let session_mgr_ev = session_mgr.clone();
    let sid_ev = session_id.clone();
    let ws_ev = ws.clone();
    let text_thinking_open = Arc::new(AtomicBool::new(false));
    let text_thinking_ev = text_thinking_open.clone();

    let t0 = Instant::now();
    let ws_run = ws.clone();
    let session_run = session_id.clone();
    let coding_tools: Vec<&'static str> = vec![
        "read_file",
        "search",
        "code_index",
        "write_file",
        "edit_file",
        "shell",
        "git",
        "todo",
    ];
    let run_fut = run_task(
        &gateway,
        &channels,
        &system_prompt,
        &history,
        &cancel,
        &agent_cfg,
        &sandbox_cfg,
        sandbox::SANDBOX_CPU_PERCENT,
        &ctx_cfg,
        &rec_cfg,
        &mem,
        initial_compact,
        false,
        &gate,
        ws_run.clone(),
        move |ev| {
            let mut m = metrics_ev.lock().unwrap_or_else(|e| e.into_inner());
            match ev {
                AgentEvent::Content(chunk) => {
                    m.final_content.push_str(&chunk);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&json!({ "event": "text", "delta": chunk }));
                    }
                }
                AgentEvent::Reasoning(chunk) => {
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&json!({ "event": "thinking", "delta": chunk }));
                    } else if output_fmt == OutputFormat::Text {
                        if !text_thinking_ev.swap(true, Ordering::Relaxed) {
                            eprint!("[thinking] ");
                        }
                        eprint!("{chunk}");
                        let _ = std::io::stderr().flush();
                    }
                }
                AgentEvent::StepReset {
                    content,
                    reasoning,
                    tool_ids,
                } => {
                    truncate_utf16_suffix(&mut m.final_content, content);
                    let row = if tool_ids.is_empty() {
                        json!({
                            "event": "step_reset",
                            "content": content,
                            "reasoning": reasoning,
                        })
                    } else {
                        json!({
                            "event": "step_reset",
                            "content": content,
                            "reasoning": reasoning,
                            "tool_ids": tool_ids,
                        })
                    };
                    append_trace(&trace_ev, &row);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&row);
                    }
                }
                AgentEvent::ToolCall { id, name, args } => {
                    if output_fmt == OutputFormat::Text
                        && text_thinking_ev.swap(false, Ordering::Relaxed)
                    {
                        eprintln!();
                    }
                    m.tool_calls += 1;
                    let row = json!({ "event": "tool_call", "id": id, "name": name, "args": args });
                    append_trace(&trace_ev, &row);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&row);
                    }
                }
                AgentEvent::ToolResult {
                    id,
                    name,
                    ok,
                    preview,
                } => {
                    if !ok {
                        m.tool_errors += 1;
                    }
                    let row = json!({ "event": "tool_result", "id": id, "name": name, "ok": ok, "preview": preview });
                    append_trace(&trace_ev, &row);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&row);
                    }
                }
                AgentEvent::ApiUsage {
                    prompt_tokens,
                    cached_tokens,
                } => {
                    m.input_tokens += prompt_tokens;
                    if let Some(c) = cached_tokens {
                        m.cache_read_tokens += c;
                    }
                    m.prompt_samples += 1;
                    m.steps += 1;
                    let row = json!({ "event": "api_usage", "prompt_tokens": prompt_tokens, "cached_tokens": cached_tokens });
                    append_trace(&trace_ev, &row);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&row);
                    }
                }
                AgentEvent::TurnStats { stats } => {
                    if let Some(ct) = stats.get("completion_tokens").and_then(Value::as_u64) {
                        m.output_tokens += ct;
                    }
                    let row = json!({ "event": "turn_stats", "stats": stats });
                    append_trace(&trace_ev, &row);
                }
                AgentEvent::Snapshot { messages } => {
                    if let Some(mgr) = &session_mgr_ev {
                        let _ = mgr.save_with_workspace(&sid_ev, &messages, None, Some(&ws_ev));
                    }
                }
                AgentEvent::CompactDone {
                    id,
                    record,
                    marker,
                    pre_tokens,
                    post_tokens,
                    ..
                } => {
                    m.compactions += 1;
                    if let Some(mgr) = &session_mgr_ev {
                        let _ = mgr.apply_compaction(&sid_ev, record, marker);
                    }
                    let row = json!({ "event": "compact_done", "id": id, "pre_tokens": pre_tokens, "post_tokens": post_tokens });
                    append_trace(&trace_ev, &row);
                    if output_fmt == OutputFormat::StreamJson {
                        emit_stream_json(&row);
                    }
                }
                AgentEvent::StepLimit(n) => {
                    m.last_step_limit = Some(n);
                }
                _ => {}
            }
        },
    );

    let (outcome, schema_est_tokens) = if args.profile == "coding" {
        let est = pawch_agent::tools::with_tool_allowlist(coding_tools.clone(), async {
            let defs = pawch_agent::tools::definitions();
            serde_json::to_string(&defs)
                .map(|s| s.len() / 4)
                .unwrap_or(0)
        })
        .await;
        let out = pawch_agent::tools::with_workspace(
            ws_run,
            pawch_agent::tools::with_session(
                session_run,
                pawch_agent::tools::with_tool_allowlist(coding_tools, run_fut),
            ),
        )
        .await?;
        (out, est)
    } else {
        let defs = pawch_agent::tools::definitions();
        let est = serde_json::to_string(&defs)
            .map(|s| s.len() / 4)
            .unwrap_or(0);
        let out = pawch_agent::tools::with_workspace(
            ws_run,
            pawch_agent::tools::with_session(session_run, run_fut),
        )
        .await?;
        (out, est)
    };

    // 任务结束释放本会话的持久 Bash（如开启）
    pawch_agent::tools::persistent_bash::close_session(&session_id);

    if output_fmt == OutputFormat::Text && text_thinking_open.swap(false, Ordering::Relaxed) {
        eprintln!();
    }

    let duration_ms = t0.elapsed().as_millis() as u64;
    let m = metrics.lock().unwrap_or_else(|e| e.into_inner());
    let cache_hit_ratio = if m.input_tokens > 0 {
        (m.cache_read_tokens as f64) / (m.input_tokens as f64)
    } else {
        0.0
    };
    let (status, exit_reason, exit_code) = classify_exit(
        outcome,
        m.last_step_limit,
        cancel_reason.load(Ordering::SeqCst),
    );
    let report = json!({
        "status": status,
        "exit_reason": exit_reason,
        "exit_code": exit_code,
        "session_id": session_id,
        "duration_ms": duration_ms,
        "steps": m.steps,
        "model": args.model,
        "profile": args.profile,
        "usage": {
            "input_tokens": m.input_tokens,
            "output_tokens": m.output_tokens,
            "cache_read_tokens": m.cache_read_tokens,
            "cache_hit_ratio": (cache_hit_ratio * 1000.0).round() / 1000.0,
        },
        "efficiency": {
            "tool_calls": m.tool_calls,
            "tool_errors": m.tool_errors,
            "compactions": m.compactions,
            "base_schema_est_tokens": schema_est_tokens,
        },
        "final_message": m.final_content,
    });

    if let Some(out_path) = &args.json_out {
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(out_path, serde_json::to_string_pretty(&report)?)
            .with_context(|| format!("写入 --json-out 失败: {}", out_path.display()))?;
    } else {
        match args.output_format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            OutputFormat::Text => {
                println!("{}", m.final_content);
            }
            OutputFormat::StreamJson => {
                emit_stream_json(&json!({
                    "event": "final",
                    "report": report,
                }));
            }
        }
    }

    eprintln!(
        "[pawch-headless] status={status} reason={exit_reason} session={session_id} steps={} tools={} errs={} compacts={} in={} out={} cache_hit={:.1}% dur={}ms",
        m.steps,
        m.tool_calls,
        m.tool_errors,
        m.compactions,
        m.input_tokens,
        m.output_tokens,
        cache_hit_ratio * 100.0,
        duration_ms
    );

    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_supports_positional_formats_resume_and_sandbox() {
        let args = parse_args_from(
            [
                "--output-format",
                "stream-json",
                "--resume",
                "sess-42",
                "--sandbox",
                "workspace-write",
                "--persistent-shell",
                "fix",
                "tests",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();
        assert_eq!(args.output_format, OutputFormat::StreamJson);
        assert_eq!(args.resume.as_deref(), Some("sess-42"));
        assert!(args.persist);
        assert_eq!(args.sandbox_mode, "workspace-write");
        assert!(args.persistent_shell);
        assert_eq!(args.positional_prompt.as_deref(), Some("fix tests"));
    }

    #[test]
    fn parse_args_rejects_conflicting_resume_and_continue() {
        let err = parse_args_from(
            ["--resume", "s1", "--continue"]
                .into_iter()
                .map(String::from),
        )
        .unwrap_err();
        assert!(err.to_string().contains("不能同时指定"));
    }

    #[test]
    fn classify_exit_maps_posix_codes() {
        assert_eq!(
            classify_exit(LoopOutcome::Done, None, CANCEL_NONE),
            ("completed", "final_answer", EXIT_OK)
        );
        assert_eq!(
            classify_exit(LoopOutcome::Done, Some(80), CANCEL_NONE),
            ("incomplete", "step_limit", EXIT_STEP_LIMIT)
        );
        assert_eq!(
            classify_exit(LoopOutcome::Cancelled, None, CANCEL_TIMEOUT),
            ("timeout", "timeout", EXIT_TIMEOUT)
        );
        assert_eq!(
            classify_exit(LoopOutcome::Cancelled, None, CANCEL_SIGINT),
            ("cancelled", "sigint", EXIT_SIGINT)
        );
        assert_eq!(
            classify_exit(LoopOutcome::Cancelled, None, CANCEL_SIGTERM),
            ("cancelled", "sigterm", EXIT_SIGTERM)
        );
    }
}
