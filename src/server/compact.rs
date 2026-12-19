//! 收尾静默压缩（server 侧）：触发判定 + 后台执行。
//!
//! 触发只有一条：上下文总量（每步 ContextUsage 的 projected，实报优先）≥ 窗口 ×
//! 压缩线——**到线就压，不做事前预估拦截**。停压条件只有一条：上一次压缩的实际结果
//! （记录里的 post_tokens）仍 ≥ 线的 80%——压完还在高位说明腾不出空间，继续压只会
//! 反复烧摘要调用，于是本会话不再压（回滚/编辑使记录作废、或调整窗口/线后自然解除）。
//! 判定在 done 发出之后，任务 `tokio::spawn` 独立跑——用户切会话/切工作区
//! 都不打断；SSE 发送失败（页面已关）只影响实时行，结果照常落盘 + 广播刷新。
//! 超时 120s、失败 1 次即置为 `MAX_FAIL_STREAK` 暂停自动重试；「点停止」不取消（回答已完成，压缩是收尾动作）。

use super::*;
use crate::compact::{self, CompactRecord};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) type SseEmit = Arc<dyn Fn(Value) + Send + Sync>;

/// 正在压缩的会话（进程内）：同一会话同时只允许一个压缩 job 在飞。压缩不占
/// cancel 运行登记（不挡新一轮对话），没有这道闸时两轮收尾各起一个 job，慢的
/// 旧压缩后落地会把边界回退到更早一次压缩，标记行/圆环与真实请求视图错位
///（2026-11-08 审计 P2-2）。
static INFLIGHT: std::sync::OnceLock<std::sync::Mutex<HashSet<String>>> =
    std::sync::OnceLock::new();
fn inflight_slot() -> &'static std::sync::Mutex<HashSet<String>> {
    INFLIGHT.get_or_init(|| std::sync::Mutex::new(HashSet::new()))
}

/// 在飞登记守卫：构造时**原子**登记（`HashSet::insert` 的返回值即是否抢到），Drop 摘除
/// （含 panic 路径），随 RunJob 进任务、随任务结束释放。登记必须在构造里做——
/// 2026-12-01 审计发现只有 Drop 的 remove，`contains` 永远 false，闸形同虚设
///（同会话可并发送两个压缩 job）。只做 check-then-insert 仍有 TOCTOU，用 try_new。
struct InflightGuard(String);
impl InflightGuard {
    /// 抢到返回 Some；该会话已有 job 在飞返回 None。
    fn try_new(id: String) -> Option<Self> {
        let inserted = inflight_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone());
        inserted.then_some(Self(id))
    }
}
impl Drop for InflightGuard {
    fn drop(&mut self) {
        inflight_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// 连续失败计数（进程内；重启即清零，熔断只是防渠道挂死白烧钱）。
pub type FailStreaks = std::sync::Mutex<HashMap<String, u32>>;

fn fail_streak(state: &AppState, sid: &str) -> u32 {
    state
        .compact_fail_streak
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(sid)
        .copied()
        .unwrap_or(0)
}

/// 触发入参打包（maybe_start 只收 state + 这一个结构，避免 8 参长签名）。
pub(super) struct CompactTrigger {
    pub session_id: String,
    pub gateway: Arc<crate::gateway::Gateway>,
    pub primary: crate::gateway::Channel,
    pub summary_role: Option<crate::gateway::Channel>,
    pub emit: Option<SseEmit>,
    pub pre_tokens: u64,
    pub tools_schema_tokens: u64,
    /// 主循环实测的系统提示占用（会话文件不存 system，只能由最后一次圆环快照带入；
    /// 原先写死 2000 常量，长系统提示的会话会漏报）。
    pub system_tokens: u64,
    /// 发送侧超大工具结果的截断阈值——压缩后的估价要和主循环请求视图同样经过这道
    /// 卫生，否则标记行/圆环会比下一轮真实请求偏高。
    pub max_tool_result_chars: usize,
    /// 本轮请求生效的窗口（渠道 context_length 覆盖全局后的值）——必须与圆环
    /// 同一把尺子：真机 2026-11-07 实锤「圆环 77% 不压缩」，触发用全局 9.6 万
    /// 而圆环显示渠道 5 万，阈值差 400 tokens 永远够不着。
    pub window: u64,
}

/// done 之后调用：满足条件就发 `compact_started` 并 spawn 后台任务。返回是否触发。
pub(super) fn maybe_start(state: &AppState, t: CompactTrigger) -> bool {
    let CompactTrigger {
        session_id,
        gateway,
        primary,
        summary_role,
        emit,
        pre_tokens,
        tools_schema_tokens,
        system_tokens,
        max_tool_result_chars,
        window,
    } = t;
    let session_id = session_id.as_str();
    let (compact_enabled, percent) = {
        let s = state.settings.read().unwrap_or_else(|e| e.into_inner());
        (
            s.compact_enabled.unwrap_or(true),
            s.compact_percent.unwrap_or(85),
        )
    };
    let threshold = compact::threshold_tokens(window, percent);
    // 诊断（2026-11-07）：静默返回全部落一条 not_triggered——「为什么没压」不能再靠猜
    macro_rules! not_triggered {
        ($reason:expr) => {{
            observability::event(
                EventType::State,
                json!({ "kind": "compact.not_triggered", "session": session_id, "reason": $reason, "pre_tokens": pre_tokens, "window": window, "percent": percent, "threshold": threshold }),
            );
            return false;
        }};
    }
    if !compact_enabled {
        not_triggered!("自动压缩已关闭");
    }
    if window == 0 {
        observability::event(
            EventType::Error,
            json!({
                "kind": "compact.window_zero",
                "session": session_id,
                "reason": "context_length 未配置或为 0，自动压缩无法计算阈值",
                "pre_tokens": pre_tokens,
            }),
        );
        return false;
    }
    if pre_tokens < threshold {
        not_triggered!("占用未到线");
    }
    // 2026-11-10 用户拍板：压缩失败一次即暂停自动重试，等用户点标记行上的「重试」
    // （POST /api/compact/retry 清掉暂停标记）。不再自动冷却/累积重试。
    if fail_streak(state, session_id) >= compact::MAX_FAIL_STREAK {
        observability::event(
            EventType::State,
            json!({ "kind": "compact.paused", "session": session_id }),
        );
        return false;
    }
    // 在飞闸：原子抢登记（check-then-insert 的 TOCTOU 也堵掉），抢不到=上一轮还在跑。
    // 从这里到任务结束（含 panic 展开走 Drop）同会话不会起第二个 job。
    let Some(inflight) = InflightGuard::try_new(session_id.to_string()) else {
        not_triggered!("上一轮压缩还在跑");
    };
    let Some(f) = state.session.get(session_id) else {
        not_triggered!("会话文件读取失败")
    };
    // 停压条件（唯一）：上一次压缩的结果仍在线的 80% 以上（记录里的 post_tokens
    // 就是当时压完的估价，也是标记行/圆环上的数）——压完还在高位说明腾不出空间，
    // 再压只是反复烧摘要调用。记录作废（锚点被回滚/删除）时不看它，恢复「到线就压」。
    let record_live = f.compact.as_ref().is_some_and(|r| {
        f.messages
            .iter()
            .any(|m| m.get("id").and_then(Value::as_str) == Some(r.tail_start_id.as_str()))
    });
    if record_live
        && let Some(r) = f.compact.as_ref()
        && r.post_tokens >= threshold.saturating_mul(80) / 100
    {
        observability::event(
            EventType::State,
            json!({
                "kind": "compact.not_triggered", "session": session_id,
                "reason": "上次压完仍 ≥ 线的 80%（不再压）",
                "pre_tokens": pre_tokens, "window": window, "percent": percent,
                "threshold": threshold, "post_tokens": r.post_tokens,
            }),
        );
        return false;
    }
    // 请求视图（与核心循环同一把尺子）：旧摘要消息 + tail 起的历史
    let view = build_view(&f.messages, f.compact.as_ref());
    let Some((split, summarized_last_id, tail_start_id, after_id)) =
        compact::split_for_summary(&view)
    else {
        not_triggered!("没有可压的问答轮（被压段为空或锚点缺 id）");
    };
    if !compact::summarized_has_assistant(&view, split) {
        not_triggered!("被压段没有 assistant 回复");
    }
    let tail = &view[split..];
    // 占用估算要不要数思考：与主循环同款回放判定（主渠道为准）。标记行必须用它
    // ——写死 false 的尺子会把重发思考的渠道（DeepSeek/zai/白名单）整段漏掉
    //（真机 2026-11-07：尾段 2.7 万 thinking 全没进「压缩后上下文 29k」）。
    let count_reasoning = {
        let compat = crate::gateway::compat::resolve_with_protocol(
            primary.params.provider_id.as_deref(),
            Some(primary.base_url.trim()),
            &primary.model,
            primary.params.thinking_format,
            primary.params.protocol,
        );
        crate::gateway::replay::reasoning_count(&compat, &primary.model)
    };
    let job_id = uuid::Uuid::new_v4().to_string();
    let pre_k = pre_tokens.saturating_add(999) / 1000;
    if let Some(emit) = &emit {
        emit(
            json!({ "compact_started": { "id": job_id, "pre_k": pre_k, "text": compact::RUNNING_MARKER_TEXT } }),
        );
    }
    // 标记同步走全局 UI 总线（2026-11-08 真机：聊天流在压缩期间可能已死——用户中途
    // 刷新过页面，started 只发死流 = 「正在压缩」全程不可见，done 靠文件重建才冒出来）。
    // 圆环的 usage_changed 早已同款双发，标记补齐。
    crate::server::ui_events::emit(json!({
        "kind": "compact_started", "session": session_id, "id": job_id, "pre_k": pre_k, "text": compact::RUNNING_MARKER_TEXT
    }));
    observability::event(
        EventType::State,
        json!({ "kind": "compact.started", "session": session_id, "job": job_id, "pre_tokens": pre_tokens, "threshold": threshold, "summarized_msgs": split }),
    );

    // 占在飞登记：从判定处一直持有到任务结束
    let job = RunJob {
        session: state.session.clone(),
        fail_streaks: state.compact_fail_streak.clone(),
        _inflight: inflight,
        session_id: session_id.to_string(),
        gateway,
        primary,
        summary_role,
        emit,
        job_id,
        pre_tokens,
        tools_schema_tokens,
        system_tokens,
        max_tool_result_chars,
        count_reasoning,
        summarized: view[..split].to_vec(),
        tail: tail.to_vec(),
        summarized_last_id,
        tail_start_id,
        after_id,
        transcript_dir: state.session.transcripts_dir(),
    };
    tokio::spawn(run_job(job));
    true
}

/// POST /api/compact/retry —— 用户点标记行上的「重试」：清掉该会话的「压缩失败暂停」
/// 标记。下一次轮次收尾会重新走完整触发判定（阈值/切分/守卫照旧）；不在这里同步
/// 起 job——重试缺本轮 ContextUsage 口径，硬造数据会把「统一尺子」弄歪（2026-11-10）。
pub(super) async fn retry(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let sid = req
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if sid.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 session_id" })),
        );
    }
    state
        .compact_fail_streak
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&sid);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "note": "已恢复自动压缩：下轮结束后会再尝试" })),
    )
}

struct RunJob {
    session: Arc<crate::session::SessionManager>,
    fail_streaks: Arc<FailStreaks>,
    /// 在飞登记：随任务 Drop 摘除（同会话并发压缩闸）
    _inflight: InflightGuard,
    session_id: String,
    gateway: Arc<crate::gateway::Gateway>,
    primary: crate::gateway::Channel,
    summary_role: Option<crate::gateway::Channel>,
    emit: Option<SseEmit>,
    job_id: String,
    pre_tokens: u64,
    tools_schema_tokens: u64,
    system_tokens: u64,
    max_tool_result_chars: usize,
    /// 回放判定同款：压缩后视图的占用估算要不要数思考（与主循环同一把尺子）
    count_reasoning: crate::context::ReasoningCount,
    summarized: Vec<Value>,
    tail: Vec<Value>,
    summarized_last_id: String,
    tail_start_id: String,
    after_id: String,
    transcript_dir: std::path::PathBuf,
}

impl RunJob {
    fn send(&self, v: Value) {
        if let Some(emit) = &self.emit {
            emit(v);
        }
    }
    /// 良性作废：边界消息被回滚/删除，结果不落盘、**不计失败熔断**（用户压缩期间
    /// 回滚几次就把会话熔断到重启才能恢复，是 2026-11-08 审计抓到的错位）。
    fn void(&self, reason: &str) {
        self.send(json!({ "compact_failed": { "id": self.job_id, "text": "压缩结果作废：该段已被回滚或删除" } }));
        crate::server::ui_events::emit(json!({
            "kind": "compact_failed", "session": self.session_id, "id": self.job_id, "text": "压缩结果作废：该段已被回滚或删除"
        }));
        observability::event(
            EventType::State,
            json!({ "kind": "compact.voided", "session": self.session_id, "job": self.job_id, "reason": reason }),
        );
    }
    fn fail(&self, reason: &str) {
        // 用户拍板（2026-11-10）：失败一次即暂停自动重试（不累积、不冷却）；失败原因
        // 直接写在标记行里并落盘，旁边给「重试」按钮——选择权交给用户。
        let short = short_fail_reason(reason);
        self.fail_streaks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.session_id.clone(), crate::compact::MAX_FAIL_STREAK);
        let text = format!("————压缩失败：{short}；点右侧重试————");
        self.send(
            json!({ "compact_failed": { "id": self.job_id, "text": text, "reason": short } }),
        );
        crate::server::ui_events::emit(json!({
            "kind": "compact_failed", "session": self.session_id, "id": self.job_id, "text": text, "reason": short
        }));
        // 失败标记落盘：刷新页面后仍能看到原因与重试入口。
        // 走锁内追加——不能 get + 整份 save（读-改-写窗口会盖掉并发新消息，审计 A7）。
        match self
            .session
            .append_message(&self.session_id, compact::marker_message(&text))
        {
            Ok(true) => {}
            Ok(false) => observability::debug("压缩失败标记落盘跳过：会话不存在"),
            Err(e) => observability::debug(&format!("压缩失败标记落盘失败: {e}")),
        }
        observability::event(
            EventType::Error,
            json!({ "kind": "compact.failed", "session": self.session_id, "job": self.job_id, "reason": reason }),
        );
    }
}

/// 失败原因压成一行短句（标记行用）：常见三类归一，其余截断到 80 字符。
fn short_fail_reason(reason: &str) -> String {
    let first = reason.lines().next().unwrap_or(reason).trim();
    if first.contains("超时") {
        "渠道超时".to_string()
    } else if first.contains("摘要为空") {
        "摘要为空（模型没有输出摘要）".to_string()
    } else if first.contains("写失败") || first.contains("写盘") {
        "记录写盘失败".to_string()
    } else {
        first.chars().take(80).collect()
    }
}

async fn run_job(j: RunJob) {
    let out = match compact::execute_compaction(compact::CompactionInput {
        gateway: &j.gateway,
        session_id: &j.session_id,
        job_id: &j.job_id,
        primary: &j.primary,
        summary_role: j.summary_role.as_ref(),
        summarized: j.summarized.clone(),
        tail: j.tail.clone(),
        summarized_last_id: j.summarized_last_id.clone(),
        tail_start_id: j.tail_start_id.clone(),
        after_id: j.after_id.clone(),
        pre_tokens: j.pre_tokens,
        tools_schema_tokens: j.tools_schema_tokens,
        system_tokens: j.system_tokens,
        max_tool_result_chars: j.max_tool_result_chars,
        count_reasoning: j.count_reasoning,
        transcript_dir: Some(j.transcript_dir.clone()),
    })
    .await
    {
        Ok(o) => o,
        Err(e) => {
            j.fail(&e.to_string());
            return;
        }
    };

    let session = j.session.clone();
    let sid = j.session_id.clone();
    let record = out.record;
    let marker = out.marker;
    let apply =
        tokio::task::spawn_blocking(move || session.apply_compaction(&sid, record, marker)).await;
    match apply {
        Ok(Ok(true)) => {
            emit_compaction_done(
                &j.session,
                &j.fail_streaks,
                &j.session_id,
                &j.job_id,
                j.pre_tokens,
                out.post_tokens,
                &out.marker_text,
                &out.breakdown,
                j.emit.as_ref(),
            );
        }
        Ok(Ok(false)) => {
            // 边界消息已被回滚/删除：结果作废（不落盘），实时行收口但**不计失败**
            j.void("边界消息已不在（回滚或删除）");
        }
        Ok(Err(e)) => {
            j.fail(&e.to_string());
        }
        Err(e) => {
            j.fail(&format!("落盘任务失败: {e}"));
        }
    }
}

/// 轮中同步压缩完成后，统一落盘压缩记录并广播 `compact_done` + `usage_changed` + `context_usage`。
#[allow(clippy::too_many_arguments)]
pub(super) fn commit_from_agent(
    state: &AppState,
    session_id: &str,
    job_id: &str,
    record: CompactRecord,
    marker: Value,
    pre_tokens: u64,
    post_tokens: u64,
    breakdown: &crate::context::Breakdown,
    emit: Option<&SseEmit>,
) {
    let marker_text = marker
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    match state.session.apply_compaction(session_id, record, marker) {
        Ok(true) => emit_compaction_done(
            &state.session,
            &state.compact_fail_streak,
            session_id,
            job_id,
            pre_tokens,
            post_tokens,
            &marker_text,
            breakdown,
            emit,
        ),
        Ok(false) => {
            observability::debug("轮中压缩落盘跳过：边界消息不在");
            let text = "————压缩跳过：边界消息已变动————";
            if let Some(send) = emit {
                send(json!({
                    "compact_failed": { "id": job_id, "text": text, "reason": "边界消息不在" }
                }));
            }
            crate::server::ui_events::emit(json!({
                "kind": "compact_failed",
                "session": session_id,
                "id": job_id,
                "text": text,
                "reason": "边界消息不在",
            }));
        }
        Err(e) => {
            let reason = e.to_string();
            observability::debug(&format!("轮中压缩落盘失败: {reason}"));
            let text = "————压缩失败，下轮结束后重试————";
            if let Some(send) = emit {
                send(json!({
                    "compact_failed": { "id": job_id, "text": text, "reason": reason }
                }));
            }
            crate::server::ui_events::emit(json!({
                "kind": "compact_failed",
                "session": session_id,
                "id": job_id,
                "text": text,
                "reason": reason,
            }));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_compaction_done(
    session: &crate::session::SessionManager,
    fail_streaks: &FailStreaks,
    session_id: &str,
    job_id: &str,
    pre_tokens: u64,
    post_tokens: u64,
    marker_text: &str,
    breakdown: &crate::context::Breakdown,
    emit: Option<&SseEmit>,
) {
    fail_streaks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    if let Some(send) = emit {
        send(json!({
            "compact_done": {
                "id": job_id,
                "text": marker_text,
                "post_k": post_tokens.saturating_add(999) / 1000,
            }
        }));
    }
    crate::server::ui_events::emit(json!({
        "kind": "compact_done", "session": session_id, "id": job_id, "text": marker_text
    }));
    crate::server::ui_events::emit(json!({ "kind": "sessions_changed" }));
    let window = session
        .get(session_id)
        .and_then(|f| f.usage)
        .map(|u| u.window)
        .unwrap_or(0);
    let b = breakdown;
    let projected = post_tokens;
    let mut snap = session
        .get(session_id)
        .and_then(|f| f.usage)
        .unwrap_or_default();
    snap.apply_context(None, projected, window, b);
    crate::server::ui_events::emit(json!({
        "kind": "usage_changed",
        "session": session_id,
        "usage": snap,
    }));
    if let Err(e) = session.update_usage(session_id, snap) {
        observability::debug(&format!("压缩后用量快照落盘失败: {e}"));
    }
    if let Some(send) = emit {
        send(json!({
            "context_usage": {
                "pressure": null,
                "projected": projected,
                "window": window,
                "breakdown": {
                    "messages": b.messages,
                    "tools": b.tools,
                    "system": b.system,
                    "other": b.other,
                    "tools_schema": b.tools_schema,
                },
            }
        }));
    }
    observability::event(
        EventType::State,
        json!({ "kind": "compact.done", "session": session_id, "job": job_id, "pre": pre_tokens, "post": post_tokens }),
    );
}

/// 请求视图（无 system 头）：旧摘要消息 + tail_start 起的历史；记录作废 → 原样返回。
pub(super) fn build_view(messages: &[Value], record: Option<&CompactRecord>) -> Vec<Value> {
    let Some(r) = record else {
        return messages.to_vec();
    };
    let view = crate::compact::CompactView::from_record(r);
    let Some(i) = messages
        .iter()
        .position(|m| m.get("id").and_then(Value::as_str) == Some(&view.tail_start_id))
    else {
        return messages.to_vec();
    };
    let mut out = Vec::with_capacity(messages.len() + 1);
    out.push(crate::compact::summary_message(&view));
    out.extend_from_slice(&messages[i..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn build_view_inserts_summary_and_voids_on_missing_anchor() {
        let msgs = vec![
            json!({"id":"u1","role":"user","content":"q1"}),
            json!({"id":"a1","role":"assistant","content":"ans1"}),
            json!({"id":"u2","role":"user","content":"q2"}),
        ];
        let rec = CompactRecord {
            summary: "摘要".into(),
            summarized_last_id: "a1".into(),
            tail_start_id: "u2".into(),
            after_id: "u2".into(),
            pre_tokens: 1,
            post_tokens: 1,
            transcript_path: "t.md".into(),
            created_at: "x".into(),
        };
        let view = build_view(&msgs, Some(&rec));
        assert_eq!(view.len(), 2);
        assert!(
            view[0]["content"]
                .as_str()
                .unwrap()
                .contains("【上下文已压缩】")
        );
        assert_eq!(view[1]["id"], json!("u2"));
        // 锚点被回滚删掉 → 记录作废，视图=全量
        let broken = CompactRecord {
            tail_start_id: "gone".into(),
            ..rec.clone()
        };
        assert_eq!(build_view(&msgs, Some(&broken)), msgs);
    }

    #[test]
    fn inflight_guard_registers_and_unregisters() {
        let sid = format!("audit-a7-{}", uuid::Uuid::new_v4());
        let g = InflightGuard::try_new(sid.clone()).expect("首次必须抢到");
        assert!(
            inflight_slot().lock().unwrap().contains(&sid),
            "构造即登记，闸才真的生效"
        );
        assert!(
            InflightGuard::try_new(sid.clone()).is_none(),
            "同会话第二个 job 必须抢不到"
        );
        drop(g);
        assert!(
            !inflight_slot().lock().unwrap().contains(&sid),
            "Drop 必须摘除"
        );
        let again = InflightGuard::try_new(sid.clone()).expect("释放后可再抢");
        drop(again);
    }
}
