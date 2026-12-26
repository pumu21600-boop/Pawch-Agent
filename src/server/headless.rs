//! 无头会话（程序化唤醒）：不依赖 UI 的一问一答整轮
//!
//! 子代理结果合并、定时任务、CLI 一次性唤醒的共同底座（docs/subagent-draft.md 第 3 节：
//! 「无头是子代理、定时任务、Webhook、主动提醒的共同前提，顺序不能反」）。
//! 会话能被程序化唤醒、跑完整轮核心循环，最终回答与过程摘要结构化返回。
//!
//! 与 /api/chat 的关系：渠道组装（B2/B3）、档位归一、系统提示注入全部复用同一批函数
//! （assemble_turn_channels / normalize_mode / turn_system_prompt）——两路只有「事件去哪」不同：
//! chat 转 SSE 给前端，无头汇进收集器给调用方。审批判定同样复用 ChatGate（同一把尺子），
//! 只有 ask() 按无人值守策略自动决定（默认拒绝，显式 approve 才放行）。

use super::chat::{
    CancelRun, assemble_turn_channels, first_turn_brief, inject_brief_into_first_user,
    normalize_mode, turn_prompt_parts,
};
use super::gate::ChatGate;
use super::subagent;
use super::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// 无头轮最后一次 ContextUsage 槽：(projected, window, system_tokens, tools_schema_tokens)
type LastCtxSlot = std::sync::Arc<std::sync::Mutex<Option<(u64, u64, u64, u64)>>>;

#[derive(Debug, Deserialize)]
pub(crate) struct HeadlessRequest {
    /// 要唤醒的消息（必填）
    #[serde(default)]
    pub message: String,
    /// 唤醒哪条会话；缺省新建（返回的 session_id 即新会话）
    #[serde(default)]
    pub session_id: String,
    /// 请求级覆盖：非空优先于已保存设置（与 /api/chat 同义）
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    /// 审批档位（缺省 = config 默认档）；无人值守时命中审批的动作按 on_approval 处理
    #[serde(default)]
    pub approval_mode: String,
    /// Plan 档（只读 + 先出计划）
    #[serde(default)]
    pub plan_mode: bool,
    /// 需要审批的操作怎么办：deny（缺省，安全默认）= 一律拒绝并回喂模型；
    /// approve = 一律批准（调用方明确要对高危操作放行时才传）
    #[serde(default)]
    pub on_approval: String,
    /// 整轮超时（秒）；0 = 不限。超时即取消本轮，已产出的部分回答照常返回
    #[serde(default)]
    pub timeout_secs: u64,
    /// 本任务的上下文 token 预算覆盖（0 = 全局/模型口径；>0 = 本任务硬覆盖）
    #[serde(default)]
    pub budget_tokens: u64,
    /// 用哪套渠道配置跑（config id；空 = 当前激活配置）。定时任务高级选项选模型用——
    /// 选中后模型/base_url/key/context_length 全跟随该配置
    #[serde(default)]
    pub config_id: String,
    /// 唤醒来源（cli / schedule / subagent / webhook…），只进审计与台账口径
    #[serde(default)]
    pub purpose: String,
    /// 父任务会话 id（子代理派发时填）——台账按父任务聚合 + 取消级联
    #[serde(default)]
    pub parent_session: String,
    /// 任务执行所在工作区（目录路径；空 = 跟随当前全局工作区）。
    /// 非空时整轮切到该目录跑，跑完（含取消/超时后台收尾）还原全局根；
    /// 完成会话也记在这个项目下，侧栏按项目可见。
    #[serde(default)]
    pub workspace: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct HeadlessResult {
    pub session_id: String,
    /// done（正常跑完）/ cancelled（被停止）/ timeout（超时取消）/ error（出错）
    pub status: String,
    /// 本轮最终回答（模型正文全部拼接；超时/取消时为已产出的部分）
    pub answer: String,
    pub reasoning: String,
    /// 过程摘要：每次工具结果一条 {name, ok, preview}
    pub tool_calls: Vec<Value>,
    /// 模型请求次数（主动手数，不含摘要/标题等辅助调用）
    pub requests: u32,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    /// 角色解析失败、审批策略等提示（不静默）
    pub notices: Vec<String>,
    pub duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 无头一轮的过程收集器（没有 SSE，事件汇到这里）。
#[derive(Default)]
struct Collectors {
    answer: std::sync::Mutex<String>,
    reasoning: std::sync::Mutex<String>,
    tool_calls: std::sync::Mutex<Vec<Value>>,
    requests: AtomicU32,
    prompt_tokens: AtomicU64,
    cached_tokens: AtomicU64,
    last_snapshot: std::sync::Mutex<Vec<Value>>,
    /// 会话用量快照（与 /api/chat 同一份口径）：无头轮过去完全不落盘，导致
    /// `pawch-agent.exe run` / 定时任务 / 子代理跑过的会话切回去圆环是空的——现在同样维护。
    usage: std::sync::Mutex<crate::session::SessionUsage>,
}

/// 无人值守审批门：档位语义全部复用 ChatGate（同一把尺子），只有 ask() 按策略自动决定。
struct HeadlessGate {
    inner: ChatGate,
    auto_approve: bool,
    session_id: String,
    /// 父任务会话 id（子代理派发；主任务为空）
    parent_session: String,
}

impl agent::ApprovalGate for HeadlessGate {
    fn needs_approval_for(&self, tool: &str, args_json: &str) -> bool {
        self.inner.needs_approval_for(tool, args_json)
    }
    fn plan_block_reason(&self, tool: &str, args_json: &str) -> Option<String> {
        self.inner.plan_block_reason(tool, args_json)
    }
    fn sandbox_enabled(&self) -> bool {
        self.inner.sandbox_enabled()
    }
    fn file_tools_unconfined(&self) -> bool {
        self.inner.file_tools_unconfined()
    }
    fn session_id(&self) -> &str {
        &self.session_id
    }
    /// 子代理会话的模型调用记父任务 id（台账按父任务聚合）
    fn usage_parent_session(&self) -> Option<&str> {
        if self.parent_session.is_empty() {
            None
        } else {
            Some(&self.parent_session)
        }
    }
    /// 无头不吃「立即发送」引导消息：UI 给这条会话发的追加消息进排队队列，
    /// 由本轮收尾处的有界续跑处理（见 run_headless 尾部）。
    fn take_steering(&self) -> Vec<crate::core::steer::SteerMsg> {
        Vec::new()
    }
    /// 无人值守：没有 UI 来回答审批。按 on_approval 策略决定并留审计。
    fn ask(
        &self,
        tool: &str,
        _args: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        let approved = self.auto_approve;
        observability::event(
            EventType::State,
            json!({
                "kind": "headless.approval_auto",
                "session": self.session_id,
                "tool": tool,
                "approved": approved,
            }),
        );
        Box::pin(async move { approved })
    }
}

/// POST /api/headless/run —— 程序化唤醒一条会话，跑完整轮，返回结构化结果。
/// 会话已在跑（UI 聊着 / 另一个无头任务）→ 409，同一会话文件不并发写。
pub(super) async fn run_headless(
    State(state): State<AppState>,
    Json(req): Json<HeadlessRequest>,
) -> Response {
    match run_headless_inner(state, req).await {
        Ok(r) => Json(r).into_response(),
        Err((code, msg)) => (code, Json(json!({ "error": msg }))).into_response(),
    }
}

/// 无头会话主体（进程内入口）：HTTP handler 与调度器（定时任务）共用。
/// Err = (HTTP 状态, 人话错误)。
pub(crate) async fn run_headless_inner(
    state: AppState,
    req: HeadlessRequest,
) -> Result<HeadlessResult, (StatusCode, String)> {
    let message = req.message.trim().to_string();
    if message.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "消息为空".to_string()));
    }
    // 任务指定工作区校验必须在 try_begin **之前**：登记「会话在跑」后再因目录不存在
    // 提前 return，会漏掉 CancelRun 守卫，该会话从此永远 409（2026-12-01 审计）。
    let ws_override = req.workspace.trim().to_string();
    if !ws_override.is_empty() && !std::path::Path::new(&ws_override).is_dir() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("任务工作区目录不存在: {ws_override}"),
        ));
    }
    // 会话 id：带合法 id 就复用（UI 里正聊着的会话也能被程序化唤醒），否则新建
    let session_id = {
        let sid = req.session_id.trim().to_string();
        let valid = !sid.is_empty()
            && sid.len() <= 64
            && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if valid { sid } else { state.session.new_id() }
    };
    let Some(run_flag) = state.cancel.try_begin(&session_id) else {
        observability::event(
            EventType::State,
            json!({ "kind": "headless.rejected", "reason": "session_busy", "session": session_id }),
        );
        return Err((
            StatusCode::CONFLICT,
            format!("会话 {session_id} 正在运行中：等这一轮结束后再唤醒"),
        ));
    };

    let started = std::time::Instant::now();
    let s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    // 按 config_id 选配置跑（定时任务选模型）；没传 = 当前激活配置。
    // 2026-11-10：配置被删了不再静默错配——旧实现回落激活配置却继续用旧模型名，
    // 请求 404 或花在错误端点上且无任何提示。
    let (active_cfg, cfg_missing) = if req.config_id.trim().is_empty() {
        (s.active_or_default().clone(), None)
    } else {
        match s.configs.iter().find(|c| c.id == req.config_id) {
            Some(c) => (c.clone(), None),
            None => (
                s.active_or_default().clone(),
                Some(req.config_id.trim().to_string()),
            ),
        }
    };
    // 配置已失效时请求级模型名也可能属于旧配置，一并忽略（用激活配置的默认模型）
    let eff_model = if cfg_missing.is_some() {
        ""
    } else {
        &req.model
    };
    let cfg = (*state.agent_cfg).clone();
    let sandbox_cfg = (*state.sandbox_cfg).clone();
    // 上下文预算：当前模型设了上下文长度就用它（覆盖全局 [context].budget_tokens）
    let ctx_cfg = {
        let mut c = (*state.context_cfg).clone();
        let target_model = if eff_model.trim().is_empty() {
            active_cfg.effective_model()
        } else {
            eff_model.trim().to_string()
        };
        if let Some(cl) = active_cfg.params_for(&target_model).context_length {
            c.budget_tokens = cl;
        }
        // 任务级显式覆盖最优先（定时任务高级选项填的）
        if req.budget_tokens > 0 {
            c.budget_tokens = req.budget_tokens;
        }
        c
    };
    let rec_cfg = (*state.recovery_cfg).clone();
    let allow_unsandboxed = cfg.allow_unsandboxed;
    let (mode, mode_notice) = normalize_mode(&cfg, &req.approval_mode);
    // M1：档位写进本会话（与 /api/chat 同一张表，UI 切档对进行中的无头轮同样即时生效）。
    // 跑完要还原（见任务收尾处）：只插不删会把定时任务跑过的固定会话钉死在任务当时
    // 的档位上——之后在界面里聊天也沿用旧档，改全局默认、删任务都无效。
    let prev_approval = state
        .session_approval
        .read()
        .ok()
        .and_then(|m| m.get(&session_id).cloned());
    if let Ok(mut m) = state.session_approval.write() {
        m.insert(session_id.clone(), mode.clone());
    }
    let auto_approve = req.on_approval.trim().eq_ignore_ascii_case("approve");
    let purpose = {
        let p = req.purpose.trim().to_string();
        if p.is_empty() {
            "headless".to_string()
        } else {
            p
        }
    };
    let timeout_secs = req.timeout_secs.min(86_400);
    observability::event(
        EventType::State,
        json!({
            "kind": "headless.run",
            "session": session_id,
            "purpose": purpose,
            "mode": mode,
            "auto_approve": auto_approve,
            "timeout_secs": timeout_secs,
        }),
    );

    // 任务指定工作区：显式钉住本轮的工作目录——提示词、项目 brief、文件工具与
    // 会话归属全用它，**不再改进程全局工作区根**（旧实现跑任务期间会把同时在聊
    // 的前台会话也拽进任务目录；两个任务同 tick 还会把全局根恢复乱，2026-11-10
    // 审查 P1）。目录存在性已在 try_begin 之前校验过。
    let pinned_ws = if ws_override.is_empty() {
        crate::tools::workspace_root()
    } else {
        std::path::PathBuf::from(&ws_override)
    };
    // 历史：被唤醒的已有会话接着自己的上下文跑；新会话就是这一条消息。
    // 文件一次读出：消息 + 首轮 brief 的持久副本（2026-11-30 缓存前缀修复）
    let session_file = state.session.get(&session_id);
    let mut history = session_file
        .as_ref()
        .map(|f| f.messages.clone())
        .unwrap_or_default();
    let stored_brief = session_file.as_ref().and_then(|f| f.brief.clone());
    history.push(json!({ "role": "user", "content": message }));
    let ch = assemble_turn_channels(
        &state,
        &s,
        &active_cfg,
        eff_model,
        &req.base_url,
        &req.api_key,
    );
    let (system_prompt, runtime_context) = turn_prompt_parts(&state, &ch.primary, &pinned_ws).await;
    // 首轮「项目现状」brief：首次算出后随会话落盘持久化；后续唤醒从存储重放同一段
    //（与 /api/chat 同一路径，见 turn.rs 的 inject_brief_into_first_user 纪律注释）
    let brief = match stored_brief.filter(|b| !b.trim().is_empty()) {
        Some(b) => b,
        None => first_turn_brief(&state, &session_id, &pinned_ws).await,
    };
    inject_brief_into_first_user(&mut history, &brief);

    let mut notices = ch.notices.clone();
    if let Some(id) = &cfg_missing {
        notices.push(format!(
            "任务指定的配置「{id}」已不存在，本轮改用当前激活配置（旧模型名也已忽略）"
        ));
    }
    if let Some(n) = mode_notice {
        notices.push(n);
    }
    if !auto_approve {
        notices.push(
            "无人值守会话：遇到需要审批的操作按拒绝处理并回喂模型（要放行高危操作，调用时显式 on_approval=approve）"
                .to_string(),
        );
    }

    let col = Arc::new(Collectors::default());
    // 用量快照种子：接着会话文件里上次落盘的那份（跨轮/跨重启延续累计与锚点）
    if let Some(u) = state.session.get(&session_id).and_then(|f| f.usage) {
        *col.usage.lock().unwrap_or_else(|e| e.into_inner()) = u;
    }
    let notices_cell = Arc::new(std::sync::Mutex::new(notices));
    let (gtx, _grx) = mpsc::unbounded_channel();
    let gate = HeadlessGate {
        inner: ChatGate {
            mode: state.approval_mode.clone(),
            session_modes: state.session_approval.clone(),
            allow_unsandboxed,
            unsandboxed_approval: cfg.unsandboxed_approval,
            pending: state.approvals.clone(),
            session_id: session_id.clone(),
            meta: state.approval_meta.clone(),
            approved: state.approved_scopes.clone(),
            plan_mode: req.plan_mode,
            tx: gtx,
            cancel: run_flag.clone(),
            steer: state.steer.clone(),
        },
        auto_approve,
        session_id: session_id.clone(),
        parent_session: req.parent_session.clone(),
    };
    let mem = state.memory_for(&pinned_ws);
    let gateway = state.gateway.clone();
    let cancel_registry = state.cancel.clone();
    let steer_queue = state.steer.clone();
    let session_mgr = state.session.clone();
    let plan_mode = req.plan_mode;
    let sid = session_id.clone();
    let col_task = col.clone();
    let notices_task = notices_cell.clone();
    let task_tokens = AtomicU64::new(0);
    // 档位登记的还原件：跑完在任务收尾处把会话档位放回跑前的值
    let approval_modes = state.session_approval.clone();
    let inserted_mode = mode.clone();
    // 子代理 token 并入本任务预算的水印（无头父任务同样防拆解绕过预算）
    let subagent_seen = AtomicU64::new(subagent::subagent_tokens(&session_id));
    let budget_fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // 派发器：主任务（CLI/定时/脚本唤醒）才挂；**子代理自己的轮不挂**——
    // 靠 parent_session 识别（v1 禁嵌套，深度表是第二道闸）。
    let subagents: Option<Arc<dyn crate::core::subagent::SubagentRunner>> =
        if req.parent_session.trim().is_empty() {
            Some(Arc::new(subagent::SubagentDispatcher {
                state: state.clone(),
                limits: (*state.subagent_cfg).clone(),
                // 「跟随父对话」：无头主任务同样带本轮三元组（空=激活配置）
                parent_model: req.model.clone(),
                parent_base_url: req.base_url.clone(),
                parent_api_key: req.api_key.clone(),
                parent_workspace: pinned_ws.clone(),
            }))
        } else {
            None
        };

    // 子代理子会话首次落盘就通知侧栏刷新：原来子代理轮一律不推 sessions_changed，
    // 新会话要手动刷新页面才看得见（要刷新才看得见）。
    let is_child = !req.parent_session.trim().is_empty();
    let child_announced = AtomicBool::new(false);
    // 收尾压缩用（2026-11-10 用户拍板启用）：spawn 内需要 AppState 调 maybe_start
    let state_for_compact = state.clone();

    // 整轮（含排队追加消息的有界续跑）跑在独立任务里：取消守卫随任务生命周期，
    // 超时后任务仍在后台收尾也保持着「会话在跑」的登记——不会出现双写会话文件。
    let handle = tokio::spawn(crate::tools::with_workspace(
        pinned_ws.clone(),
        crate::tools::with_session(sid.clone(), async move {
            let mut run = Some(CancelRun::from_flag(
                cancel_registry.clone(),
                &sid,
                run_flag,
            ));
            let mut cancel = run.as_ref().unwrap().flag.clone();
            // 本轮最后一次 ContextUsage（pre/window/system/tools_schema）——收尾压缩
            // 与前台同一把尺子，不能用别处估出来的数
            let last_ctx: LastCtxSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
            let mut status = "done".to_string();
            let mut error: Option<String> = None;
            let mut followups = 0u32;
            loop {
                // 每轮现读最新压缩视图（防止续跑沿用轮中压缩前的陈旧视图）
                let compact_view = session_mgr
                    .get(&sid)
                    .and_then(|f| f.compact.clone())
                    .map(|r| crate::compact::CompactView::from_record(&r));
                // 跨轮沿用锚点：上一轮结束时的 (基线占用, 配对估价)，与 /api/chat 同源
                let prior_anchor = col_task
                    .usage
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .anchor();
                let (compact_enabled, compact_percent) = {
                    let s = state.settings.read().unwrap_or_else(|e| e.into_inner());
                    (
                        s.compact_enabled.unwrap_or(true),
                        s.compact_percent.unwrap_or(85),
                    )
                };
                let outcome = agent::run_task(
                    &gateway,
                    &agent::LoopChannels {
                        primary: ch.primary.clone(),
                        fallbacks: ch.fallbacks.clone(),
                        downgrade: ch.downgrade.clone(),
                        // 视觉转写渠道（主模型没勾图片解析时，给截图当眼睛）
                        vision: ch.vision.clone(),
                        budget_hit: budget_fired.clone(),
                        // 主任务挂派发器；子代理轮不挂（禁嵌套）
                        subagents: subagents.clone(),
                        prior_anchor,
                        summary: ch.summary.clone(),
                        compact_enabled,
                        compact_percent,
                        transcripts_dir: Some(state.session.transcripts_dir()),
                        verify_pass: false,
                        runtime_context: runtime_context.clone(),
                    },
                    &system_prompt,
                    &history,
                    &cancel,
                    &cfg,
                    &sandbox_cfg,
                    crate::sandbox::SANDBOX_CPU_PERCENT, // 固定值（2026-10-06 撤可调项）
                    &ctx_cfg,
                    &rec_cfg,
                    &mem,
                    compact_view.clone(),
                    plan_mode,
                    &gate,
                    pinned_ws.clone(),
                    |ev| match ev {
                        agent::AgentEvent::Content(c) => {
                            if is_child {
                                crate::server::ui_events::emit(json!({
                                    "kind": "subagent.stream.content",
                                    "child": sid,
                                    "text": c,
                                }));
                            }
                            col_task
                                .answer
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push_str(&c)
                        }
                        agent::AgentEvent::Reasoning(r) => {
                            // 思考=关时不收 reasoning（渠道可能仍自行思考，用户关了就不显示）
                            if ch.primary.params.thinking.as_deref() != Some("off") {
                                if is_child {
                                    crate::server::ui_events::emit(json!({
                                        "kind": "subagent.stream.reasoning",
                                        "child": sid,
                                        "text": r,
                                    }));
                                }
                                col_task
                                    .reasoning
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push_str(&r)
                            }
                        }
                        agent::AgentEvent::ToolCall { id, name, args } => {
                            if is_child {
                                crate::server::ui_events::emit(json!({
                                    "kind": "subagent.stream.tool_call",
                                    "child": sid,
                                    "id": id,
                                    "name": name,
                                    "args": args,
                                }));
                            }
                        }
                        agent::AgentEvent::ToolCallArgs { id, name, args } => {
                            if is_child {
                                crate::server::ui_events::emit(json!({
                                    "kind": "subagent.stream.tool_args",
                                    "child": sid,
                                    "id": id,
                                    "name": name,
                                    "args": args,
                                }));
                            }
                        }
                        agent::AgentEvent::ToolResult {
                            id,
                            name,
                            ok,
                            preview,
                        } => {
                            if is_child {
                                crate::server::ui_events::emit(json!({
                                    "kind": "subagent.stream.tool_result",
                                    "child": sid,
                                    "id": id,
                                    "name": name,
                                    "ok": ok,
                                    "preview": preview,
                                }));
                            }
                            col_task
                                .tool_calls
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(json!({ "name": name, "ok": ok, "preview": preview }));
                        }
                        agent::AgentEvent::StepReset {
                            content,
                            reasoning,
                            tool_ids,
                        } => {
                            if content > 0 {
                                let mut ans =
                                    col_task.answer.lock().unwrap_or_else(|e| e.into_inner());
                                agent::truncate_utf16_suffix(&mut ans, content);
                            }
                            if reasoning > 0 {
                                let mut r =
                                    col_task.reasoning.lock().unwrap_or_else(|e| e.into_inner());
                                agent::truncate_utf16_suffix(&mut r, reasoning);
                            }
                            if is_child {
                                crate::server::ui_events::emit(json!({
                                    "kind": "subagent.stream.step_reset",
                                    "child": sid,
                                    "content": content,
                                    "reasoning": reasoning,
                                    "tool_ids": tool_ids,
                                }));
                            }
                        }
                        agent::AgentEvent::ApiUsage {
                            prompt_tokens,
                            cached_tokens,
                        } => {
                            // 钩子 +  预算降级：与 /api/chat 同一套记账
                            // 子代理花销并进本任务预算（水印增量）
                            let sub_total = subagent::subagent_tokens(&sid);
                            let sub_fresh = sub_total
                                .saturating_sub(subagent_seen.swap(sub_total, Ordering::Relaxed));
                            let total = task_tokens
                                .fetch_add(prompt_tokens + sub_fresh, Ordering::Relaxed)
                                + prompt_tokens
                                + sub_fresh;
                            let budget = crate::hooks::budget_tokens();
                            if crate::hooks::budget_exceeded(total, budget)
                                && !budget_fired.swap(true, Ordering::Relaxed)
                            {
                                crate::hooks::notify_budget_exceeded(&sid, total, budget);
                            }
                            col_task.requests.fetch_add(1, Ordering::Relaxed);
                            col_task
                                .prompt_tokens
                                .fetch_add(prompt_tokens, Ordering::Relaxed);
                            col_task
                                .cached_tokens
                                .fetch_add(cached_tokens.unwrap_or(0), Ordering::Relaxed);
                            // 累计并入用量快照（缓存行）；落盘搭 ContextUsage 的车（见下）
                            let mut u = col_task.usage.lock().unwrap_or_else(|e| e.into_inner());
                            u.apply_api(prompt_tokens, cached_tokens);
                        }
                        // 上下文占用：与 /api/chat 同一条落盘路径（无头轮也续圆环快照）
                        agent::AgentEvent::ContextUsage {
                            pressure,
                            projected,
                            window,
                            breakdown,
                        } => {
                            // 收尾压缩的尺子（2026-11-10）：只记录最后一次，与前台同口径
                            *last_ctx.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((projected, window, breakdown.system, breakdown.tools_schema));
                            let snap = {
                                let mut u =
                                    col_task.usage.lock().unwrap_or_else(|e| e.into_inner());
                                u.apply_context(pressure, projected, window, &breakdown);
                                u.clone()
                            };
                            if let Err(e) = session_mgr.update_usage(&sid, snap) {
                                observability::debug(&format!("无头轮用量快照落盘失败: {e}"));
                            }
                        }
                        // 会话落盘：与 /api/chat 同一落点（无头轮也续命会话文件）。
                        // brief 在落盘边界剥掉（与 chat/mod.rs 同一纪律）：落盘内容=界面回显，
                        // 用户的原话不许被系统注入污染
                        agent::AgentEvent::Snapshot { messages } => {
                            let mut messages = messages;
                            crate::server::chat::strip_brief_from_first_user(&mut messages, &brief);
                            *col_task
                                .last_snapshot
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) = messages.clone();
                            // 会话归属用本轮钉住的工作区（不再依赖被抢改的全局根）；
                            // brief 一起持久化（后续唤醒重放同一段，保缓存前缀）
                            if let Err(e) = session_mgr.save_with_workspace_brief(
                                &sid,
                                &messages,
                                None,
                                Some(&pinned_ws),
                                Some(&brief),
                            ) {
                                observability::event(
                                    EventType::Error,
                                    json!({ "message": format!("会话落盘失败: {e}") }),
                                );
                            } else if is_child && !child_announced.swap(true, Ordering::Relaxed) {
                                // 子代理子会话第一次落盘 → 侧栏立即刷新，新会话不用手动刷新才出现
                                crate::server::ui_events::emit(
                                    json!({ "kind": "sessions_changed" }),
                                );
                            }
                        }
                        agent::AgentEvent::Notice(n) => {
                            notices_task
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(n);
                        }
                        agent::AgentEvent::CompactStarted { id, pre_k, text } => {
                            crate::server::ui_events::emit(json!({
                                "kind": "compact_started",
                                "session": sid,
                                "id": id,
                                "pre_k": pre_k,
                                "text": text,
                            }));
                        }
                        agent::AgentEvent::CompactDone {
                            id,
                            record,
                            marker,
                            pre_tokens,
                            post_tokens,
                            breakdown,
                        } => {
                            crate::server::compact::commit_from_agent(
                                &state_for_compact,
                                &sid,
                                &id,
                                record,
                                marker,
                                pre_tokens,
                                post_tokens,
                                &breakdown,
                                None,
                            );
                        }
                        agent::AgentEvent::CompactFailed { id, text, reason } => {
                            crate::server::ui_events::emit(json!({
                                "kind": "compact_failed",
                                "session": sid,
                                "id": id,
                                "text": text,
                                "reason": reason,
                            }));
                        }
                        _ => {}
                    },
                )
                .await;
                match outcome {
                    Ok(agent::LoopOutcome::Done) => {}
                    Ok(agent::LoopOutcome::Cancelled) => {
                        status = "cancelled".into();
                        break;
                    }
                    Err(e) => {
                        observability::event(
                            EventType::Error,
                            json!({ "message": format!("无头会话出错: {e}"), "session": sid }),
                        );
                        status = "error".into();
                        error = Some(e.to_string());
                        break;
                    }
                }
                // 收尾（与 /api/chat 同一 M2 协议）：**先注销占位、再取队列**，杜绝
                // 「drain 后 drop 前入队消息悬空」窗口；有消息再抢占位续跑，抢不到或超 3 轮
                // 按原序插回队首并保真多模态 content。
                drop(run.take());
                steer_queue.take_restart(&sid);
                let extra = steer_queue.drain_all(&sid);
                if extra.is_empty() {
                    break;
                }
                followups += 1;
                if followups > 3 {
                    steer_queue.prepend_front(&sid, extra);
                    observability::event(
                        EventType::State,
                        json!({ "kind": "headless.leftover", "session": sid, "count": steer_queue.pending(&sid), "note": "续跑轮数用尽，消息按原序还回队首等下一轮" }),
                    );
                    break;
                }
                let Some(f) = cancel_registry.try_begin(&sid) else {
                    steer_queue.prepend_front(&sid, extra);
                    break;
                };
                run = Some(CancelRun::from_flag(cancel_registry.clone(), &sid, f));
                cancel = run.as_ref().unwrap().flag.clone();
                let mut next = col_task
                    .last_snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if next.is_empty() {
                    next = history.clone();
                }
                // 续跑轮的第一条用户消息：不标 steered（没并进上一轮，见 SteerMsg::to_turn_message）
                let turn_msgs: Vec<Value> = extra.iter().map(|s| s.to_turn_message()).collect();
                next.extend(turn_msgs);
                history = next;
            }
            // 确保 Cancelled / Err 退出路径也在收尾压缩前注销占位
            drop(run.take());
            // 静默压缩：无头轮（定时任务/CLI）收尾同样触发（2026-11-10 用户拍板启用）——
            // fixed 会话长跑不再无限增长。取消/出错的轮不压（与前台同纪律）；尺子用本轮
            // 最后一次 ContextUsage，与圆环/前台触发同源。
            if status == "done"
                && let Some((pre, window, sys, tools_schema)) =
                    *last_ctx.lock().unwrap_or_else(|e| e.into_inner())
            {
                crate::server::compact::maybe_start(
                    &state_for_compact,
                    crate::server::compact::CompactTrigger {
                        session_id: sid.clone(),
                        gateway: gateway.clone(),
                        primary: ch.primary.clone(),
                        summary_role: ch.summary.clone(),
                        emit: None,
                        pre_tokens: pre,
                        tools_schema_tokens: tools_schema,
                        system_tokens: sys,
                        max_tool_result_chars: ctx_cfg.max_tool_result_chars,
                        window,
                    },
                );
            }
            // 钩子（027）：任务结束挂点（Done / Cancelled / 出错都算结束；含续跑轮）
            crate::hooks::session_end(&sid).await;
            // 档位登记只属于这一轮：跑完还原成跑前的值（跑前没有就摘掉，新会话不留
            // 隐性档位）。用户中途在界面切过档（当前值不再是本轮写入的）就以用户为准。
            if let Ok(mut m) = approval_modes.write()
                && m.get(&sid).map(String::as_str) == Some(inserted_mode.as_str())
            {
                match &prev_approval {
                    Some(v) => {
                        m.insert(sid.clone(), v.clone());
                    }
                    None => {
                        m.remove(&sid);
                    }
                }
            }
            (status, error)
        }),
    ));

    // 等整轮跑完（超时 = 取消本轮 + 返回已产出的部分；任务自己在后台收尾）
    let (mut status, mut error) = if timeout_secs == 0 {
        match handle.await {
            Ok(r) => r,
            Err(e) => ("error".to_string(), Some(format!("无头任务异常退出: {e}"))),
        }
    } else {
        match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), handle).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => ("error".to_string(), Some(format!("无头任务异常退出: {e}"))),
            Err(_) => {
                state.cancel.cancel(&session_id);
                // 父任务超时取消 → 级联取消它的活跃子代理
                subagent::cancel_children(&session_id);
                observability::event(
                    EventType::State,
                    json!({ "kind": "headless.timeout", "session": session_id, "secs": timeout_secs }),
                );
                ("timeout".to_string(), None)
            }
        }
    };
    if status == "timeout" {
        error = Some(format!(
            "整轮超过 {timeout_secs} 秒已取消；任务在后台收尾，回答为已产出的部分"
        ));
    }

    let answer = std::mem::take(&mut *col.answer.lock().unwrap_or_else(|e| e.into_inner()));
    let reasoning = std::mem::take(&mut *col.reasoning.lock().unwrap_or_else(|e| e.into_inner()));
    let tool_calls = std::mem::take(&mut *col.tool_calls.lock().unwrap_or_else(|e| e.into_inner()));
    let requests = col.requests.load(Ordering::Relaxed);
    let prompt_tokens = col.prompt_tokens.load(Ordering::Relaxed);
    let cached_tokens = col.cached_tokens.load(Ordering::Relaxed);
    let notices = std::mem::take(&mut *notices_cell.lock().unwrap_or_else(|e| e.into_inner()));
    let duration_ms = started.elapsed().as_millis();
    // 兜底：带了 error 就必须是 error 态（调用方按 status 判退出码，不能「done + error」）
    if error.is_some() && status == "done" {
        status = "error".into();
    }
    observability::event(
        EventType::State,
        json!({
            "kind": "headless.done",
            "session": session_id,
            "status": status,
            "purpose": purpose,
            "duration_ms": duration_ms,
            "requests": requests,
            "prompt_tokens": prompt_tokens,
        }),
    );
    // 顶层无头轮（定时任务/CLI/脚本唤醒，非子代理）跑完 → 通知打开中的页面刷新会话列表：
    // 新建的会话即时进侧栏，不用重启/手动刷新（2026-10-05 真机实测「重启软件才能看到」）。
    // 子代理轮在子会话首次落盘时已推过一次（见上方 Snapshot 分支），这里不重复推。
    if req.parent_session.trim().is_empty() {
        crate::server::ui_events::emit(json!({ "kind": "sessions_changed" }));
    }
    Ok(HeadlessResult {
        session_id,
        status,
        answer,
        reasoning,
        tool_calls,
        requests,
        prompt_tokens,
        cached_tokens,
        notices,
        duration_ms,
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent::ApprovalGate;

    /// 无人值守的审批策略：默认拒绝；只有显式 approve 才放行（安全默认不可反）。
    #[test]
    fn headless_approval_policy_defaults_to_deny() {
        // ask() 会落审批事件；单独跑这条（不并发别的用例）时 logger 还没人初始化。
        // 用临时目录装一个，避免依赖测试执行顺序。
        let logs = std::env::temp_dir().join(format!("agent-headless-{}", uuid::Uuid::new_v4()));
        let _ = observability::init(&logs, "agent.jsonl", "headless-test".into());
        let (tx, _rx) = mpsc::unbounded_channel();
        let gate = |approve: bool| HeadlessGate {
            inner: ChatGate {
                mode: Arc::new(std::sync::RwLock::new("auto".to_string())),
                session_modes: Arc::new(std::sync::RwLock::new(std::collections::HashMap::new())),
                allow_unsandboxed: false,
                unsandboxed_approval: false,
                pending: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                session_id: "s1".into(),
                meta: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                approved: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                plan_mode: false,
                tx: tx.clone(),
                cancel: Arc::new(CancelFlag::new()),
                steer: Arc::new(crate::core::steer::SteerQueue::new()),
            },
            auto_approve: approve,
            session_id: "s1".into(),
            parent_session: String::new(),
        };
        let deny = gate(false);
        // auto 档下高危操作（删文件类）才需要审批——判定尺子与 /api/chat 同一把
        assert!(deny.needs_approval_for("shell", r#"{"command":"del /f /q important.txt"}"#));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(!rt.block_on(deny.ask("shell", r#"{"command":"del /f /q important.txt"}"#)));
        let approve = gate(true);
        assert!(rt.block_on(approve.ask("shell", r#"{"command":"del /f /q important.txt"}"#)));
        // 无头不吃引导消息
        assert!(deny.take_steering().is_empty());
        // 档位语义仍走 ChatGate 同一把尺子（auto 档 shell 在沙箱内、文件可越界）
        assert!(deny.sandbox_enabled());
        assert!(deny.file_tools_unconfined());
        // 父任务归属（子代理轮填、主任务空）
        assert_eq!(deny.usage_parent_session(), None);
        let with_parent = gate(false);
        assert_eq!(with_parent.parent_session, "");
    }

    /// 请求反序列化：缺省值 = 安全侧（deny / 600s / purpose=headless 由 handler 补）。
    #[test]
    fn headless_request_defaults() {
        let req: HeadlessRequest = serde_json::from_str(r#"{"message":" 干活 "}"#).unwrap();
        assert_eq!(req.message, " 干活 ");
        assert!(req.session_id.is_empty());
        assert!(req.on_approval.is_empty(), "缺省不是 approve");
        assert_eq!(req.timeout_secs, 0, "缺省 0 = 不限时由 handler 解释");
        let req: HeadlessRequest =
            serde_json::from_str(r#"{"message":"m","on_approval":"approve","timeout_secs":30}"#)
                .unwrap();
        assert!(req.on_approval.eq_ignore_ascii_case("approve"));
        assert_eq!(req.timeout_secs, 30);
    }
}
