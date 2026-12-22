//! `pawch-headless` —— 跨平台无头 Agent 执行与评测 CLI（Linux / WSL2 / Docker / Harbor / Windows 通用）。
//!
//! 直接复用 `pawch_agent::core::agent::run_task` 与共享核心模块，不启 HTTP 服务、不启桌面壳、
//! 结束时输出结构化 JSON 报告（含 token / cache / cost_usd / tool_calls / compactions / duration_ms）
//! 与可选 JSONL 轨迹文件。

use std::{
    fs::OpenOptions,
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pawch_agent::{
    config::{AgentConfig, ContextConfig, MemoryConfig, RecoveryConfig, SandboxConfig},
    core::{
        agent::{AgentEvent, ApprovalGate, LoopChannels, LoopOutcome, run_task},
        cancel::CancelFlag,
    },
    gateway::{Channel, ChatParams, Gateway},
    memory::Memory,
    sandbox,
};
use serde_json::{Value, json};

#[derive(Debug)]
struct CliArgs {
    workspace: PathBuf,
    prompt: Option<String>,
    prompt_file: Option<PathBuf>,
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
    json_out: Option<PathBuf>,
    trace_out: Option<PathBuf>,
    session_id: String,
    verbose: bool,
}

impl Default for CliArgs {
    fn default() -> Self {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        Self {
            workspace: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            prompt: None,
            prompt_file: None,
            system_extra: None,
            model: std::env::var("PAWCH_MODEL").unwrap_or_else(|_| "deepseek-chat".to_string()),
            api_base: std::env::var("PAWCH_API_BASE")
                .unwrap_or_else(|_| "https://api.deepseek.com".to_string()),
            provider: None,
            thinking: None,
            api_key_env: None,
            api_key: None,
            profile: "coding".to_string(),
            max_steps: 80,
            timeout_secs: 1800,
            compact_percent: 85,
            no_compact: false,
            vision: false,
            json_out: None,
            trace_out: None,
            session_id: format!("headless-{}-{ts}", std::process::id()),
            verbose: false,
        }
    }
}

fn print_help() {
    eprintln!(
        "用法: pawch-headless [选项]\n\
         \n\
         选项:\n\
           --workspace <DIR>       目标工作区目录（默认当前目录）\n\
           --prompt <TEXT>         任务提示词\n\
           --prompt-file <FILE>    从文件读取任务提示词\n\
           --system-extra <FILE>   附加系统提示词文件\n\
           --model <MODEL>         模型名（默认 env PAWCH_MODEL 或 deepseek-chat）\n\
           --api-base <URL>        OpenAI 兼容 API 地址（默认 env PAWCH_API_BASE）\n\
           --provider <ID>         供应商方言预设（如 deepseek；未指定时按 model/api-base 自动识别）\n\
           --thinking <LEVEL>      思考档位（off|low|high|max；未指定用端点默认）\n\
           --api-key-env <VAR>     从指定环境变量读取 API Key\n\
           --profile <coding|full> 工具集档位（默认 coding）\n\
           --max-steps <N>         最大决策步数（默认 80）\n\
           --timeout-secs <SEC>    墙钟超时秒数（默认 1800）\n\
           --compact-percent <N>   自动压缩阈值百分比（默认 85）\n\
           --no-compact            禁用自动上下文压缩\n\
           --vision                主模型支持原生识图（read_file 读图片直接传给主模型）\n\
           --json-out <FILE>       结果 JSON 输出路径（同时输出简要摘要到 stderr）\n\
           --trace-out <FILE>      逐步事件 JSONL 输出路径\n\
           --session-id <ID>       会话 ID（默认自动生成）\n\
           -h, --help              显示此帮助"
    );
}

fn parse_args() -> Result<CliArgs> {
    let mut cfg = CliArgs::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let next_val = |flag: &str, iter: &mut std::iter::Skip<std::env::Args>| -> Result<String> {
            iter.next()
                .with_context(|| format!("参数 {flag} 缺少取值"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--workspace" | "-w" => cfg.workspace = PathBuf::from(next_val(&arg, &mut it)?),
            "--prompt" | "-p" => cfg.prompt = Some(next_val(&arg, &mut it)?),
            "--prompt-file" => cfg.prompt_file = Some(PathBuf::from(next_val(&arg, &mut it)?)),
            "--system-extra" => cfg.system_extra = Some(PathBuf::from(next_val(&arg, &mut it)?)),
            "--model" | "-m" => cfg.model = next_val(&arg, &mut it)?,
            "--api-base" => cfg.api_base = next_val(&arg, &mut it)?,
            "--provider" => cfg.provider = Some(next_val(&arg, &mut it)?),
            "--thinking" => cfg.thinking = Some(next_val(&arg, &mut it)?),
            "--api-key-env" => cfg.api_key_env = Some(next_val(&arg, &mut it)?),
            "--api-key" => cfg.api_key = Some(next_val(&arg, &mut it)?),
            "--profile" => cfg.profile = next_val(&arg, &mut it)?,
            "--max-steps" => cfg.max_steps = next_val(&arg, &mut it)?.parse()?,
            "--timeout-secs" => cfg.timeout_secs = next_val(&arg, &mut it)?.parse()?,
            "--compact-percent" => cfg.compact_percent = next_val(&arg, &mut it)?.parse()?,
            "--no-compact" => cfg.no_compact = true,
            "--vision" => cfg.vision = true,
            "--json-out" => cfg.json_out = Some(PathBuf::from(next_val(&arg, &mut it)?)),
            "--trace-out" => cfg.trace_out = Some(PathBuf::from(next_val(&arg, &mut it)?)),
            "--session-id" => cfg.session_id = next_val(&arg, &mut it)?,
            "--verbose" | "-v" => cfg.verbose = true,
            other => bail!("未知参数: {other}（传 --help 查看用法）"),
        }
    }
    Ok(cfg)
}

fn resolve_api_key(args: &CliArgs) -> Result<String> {
    if let Some(k) = &args.api_key
        && !k.trim().is_empty()
    {
        return Ok(k.trim().to_string());
    }
    if let Some(var) = &args.api_key_env {
        let val = std::env::var(var)
            .with_context(|| format!("环境变量 {var} 未设置"))?;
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

fn resolve_prompt(args: &CliArgs) -> Result<String> {
    if let Some(p) = &args.prompt {
        return Ok(p.clone());
    }
    if let Some(path) = &args.prompt_file {
        return std::fs::read_to_string(path)
            .with_context(|| format!("读取 --prompt-file 失败: {}", path.display()));
    }
    bail!("缺少任务描述：请传入 --prompt <TEXT> 或 --prompt-file <FILE>")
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
}

impl ApprovalGate for HeadlessGate {
    fn needs_approval_for(&self, _tool: &str, _args_json: &str) -> bool {
        false
    }
    fn sandbox_enabled(&self) -> bool {
        self.sandbox_enabled
    }
    fn file_tools_unconfined(&self) -> bool {
        true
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

fn append_trace(file: &Mutex<Option<std::fs::File>>, row: Value) {
    if let Ok(mut guard) = file.lock()
        && let Some(f) = guard.as_mut()
    {
        let _ = writeln!(f, "{row}");
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = parse_args()?;
    let prompt = resolve_prompt(&args)?;
    let api_key = resolve_api_key(&args)?;
    let ws = std::fs::canonicalize(&args.workspace).unwrap_or_else(|_| args.workspace.clone());
    if !ws.is_dir() {
        bail!("工作区目录不存在: {}", ws.display());
    }

    // 隔离的临时数据根目录（每次无头运行互不污染日志/用量/数据库）
    let data_root = std::env::temp_dir().join(format!("pawch-headless-{}", args.session_id));
    let log_dir = data_root.join("logs");
    let _ = std::fs::create_dir_all(&log_dir);
    pawch_agent::config::init_data_root(&data_root);
    pawch_agent::observability::set_stdout_quiet(!args.verbose);
    pawch_agent::observability::init_full(
        &log_dir,
        "headless.jsonl",
        args.session_id.clone(),
        10 * 1024 * 1024,
        2,
    )?;
    pawch_agent::usage::init(&log_dir.join("usage"));

    let system_prompt =
        build_system_prompt(&ws, &args.profile, args.system_extra.as_deref())?;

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
    let channels = LoopChannels {
        primary,
        fallbacks: Vec::new(),
        downgrade: None,
        vision: None,
        budget_hit: Arc::new(AtomicBool::new(false)),
        subagents: None,
        prior_anchor: None,
        summary: None,
        compact_enabled: !args.no_compact,
        compact_percent: args.compact_percent,
        transcripts_dir: None,
    };

    let agent_cfg = AgentConfig {
        max_steps: args.max_steps,
        ..AgentConfig::default()
    };
    // 无头环境里模型常把编译/安装/sleep 轮询直接交给 shell；桌面默认 10s 太短，
    // 容易把后台 nohup 任务随进程组一起杀掉。给 120s 兜底，长命令仍可显式传 timeout_ms。
    let sandbox_cfg = SandboxConfig {
        timeout_ms: 120_000,
        ..SandboxConfig::default()
    };
    let ctx_cfg = ContextConfig::default();
    let rec_cfg = RecoveryConfig::default();
    let mem = Memory::open(&ws, &MemoryConfig::default());
    let gate = HeadlessGate {
        session_id: args.session_id.clone(),
        sandbox_enabled: cfg!(windows),
    };
    let cancel = Arc::new(CancelFlag::new());
    let cancel_timer = cancel.clone();
    let timeout_secs = args.timeout_secs;
    if timeout_secs > 0 {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(timeout_secs)).await;
            cancel_timer.set();
        });
    }

    let messages = vec![json!({ "role": "user", "content": prompt })];
    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let metrics_ev = metrics.clone();
    let trace_ref = Arc::new(trace_file);
    let trace_ev = trace_ref.clone();

    let t0 = Instant::now();
    let ws_run = ws.clone();
    let session_run = args.session_id.clone();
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
        &messages,
        &cancel,
        &agent_cfg,
        &sandbox_cfg,
        sandbox::SANDBOX_CPU_PERCENT,
        &ctx_cfg,
        &rec_cfg,
        &mem,
        None,
        false,
        &gate,
        ws_run.clone(),
        move |ev| {
            let mut m = metrics_ev.lock().unwrap_or_else(|e| e.into_inner());
            match ev {
                AgentEvent::Content(chunk) => {
                    m.final_content.push_str(&chunk);
                }
                AgentEvent::ToolCall { id, name, args } => {
                    m.tool_calls += 1;
                    append_trace(
                        &trace_ev,
                        json!({ "event": "tool_call", "id": id, "name": name, "args": args }),
                    );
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
                    append_trace(
                        &trace_ev,
                        json!({ "event": "tool_result", "id": id, "name": name, "ok": ok, "preview": preview }),
                    );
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
                    append_trace(
                        &trace_ev,
                        json!({ "event": "api_usage", "prompt_tokens": prompt_tokens, "cached_tokens": cached_tokens }),
                    );
                }
                AgentEvent::TurnStats { stats } => {
                    if let Some(ct) = stats.get("completion_tokens").and_then(Value::as_u64) {
                        m.output_tokens += ct;
                    }
                    append_trace(
                        &trace_ev,
                        json!({ "event": "turn_stats", "stats": stats }),
                    );
                }
                AgentEvent::CompactDone {
                    id,
                    pre_tokens,
                    post_tokens,
                    ..
                } => {
                    m.compactions += 1;
                    append_trace(
                        &trace_ev,
                        json!({ "event": "compact_done", "id": id, "pre_tokens": pre_tokens, "post_tokens": post_tokens }),
                    );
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
            serde_json::to_string(&defs).map(|s| s.len() / 4).unwrap_or(0)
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
        let est = serde_json::to_string(&defs).map(|s| s.len() / 4).unwrap_or(0);
        let out = pawch_agent::tools::with_workspace(
            ws_run,
            pawch_agent::tools::with_session(session_run, run_fut),
        )
        .await?;
        (out, est)
    };

    let duration_ms = t0.elapsed().as_millis() as u64;
    let m = metrics.lock().unwrap_or_else(|e| e.into_inner());
    let cache_hit_ratio = if m.input_tokens > 0 {
        (m.cache_read_tokens as f64) / (m.input_tokens as f64)
    } else {
        0.0
    };
    let (status, exit_reason) = match outcome {
        LoopOutcome::Done if m.last_step_limit.is_some() => ("incomplete", "step_limit"),
        LoopOutcome::Done => ("completed", "final_answer"),
        LoopOutcome::Cancelled => ("cancelled", "timeout_or_cancel"),
    };
    let report = json!({
        "status": status,
        "exit_reason": exit_reason,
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
        println!("{}", serde_json::to_string_pretty(&report)?);
    }

    eprintln!(
        "[pawch-headless] status={status} reason={exit_reason} steps={} tools={} errs={} compacts={} in={} out={} cache_hit={:.1}% dur={}ms",
        m.steps,
        m.tool_calls,
        m.tool_errors,
        m.compactions,
        m.input_tokens,
        m.output_tokens,
        cache_hit_ratio * 100.0,
        duration_ms
    );

    if status == "completed" {
        Ok(())
    } else {
        std::process::exit(1);
    }
}
