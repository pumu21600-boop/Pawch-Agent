//! 后台任务 HTTP 端点 + 退出事件自动唤醒调度。

use super::*;
use crate::core::steer::SteerMode;

#[derive(Debug, Deserialize)]
pub(super) struct BgTasksQuery {
    #[serde(default)]
    pub session: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct BgTaskLogsQuery {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub tail: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(super) struct BgTaskKillReq {
    pub id: String,
}

/// GET /api/bg-tasks?session=<id> —— 列出当前会话（或全局）的后台任务。
pub(super) async fn list_bg_tasks(
    axum::extract::Query(q): axum::extract::Query<BgTasksQuery>,
) -> Json<Value> {
    let sid = q.session.trim();
    let tasks = crate::bg_tasks::global().list(if sid.is_empty() { None } else { Some(sid) });
    Json(json!({ "tasks": tasks }))
}

/// GET /api/bg-tasks/logs?id=<id>&tail=80 —— 读取后台任务最新日志尾。
pub(super) async fn bg_task_logs(
    axum::extract::Query(q): axum::extract::Query<BgTaskLogsQuery>,
) -> (StatusCode, Json<Value>) {
    let id = q.id.trim();
    if id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 id 参数" })),
        );
    }
    let tail = q.tail.unwrap_or(80);
    match crate::bg_tasks::global().read_logs(id, tail) {
        Ok((task, logs)) => (StatusCode::OK, Json(json!({ "task": task, "logs": logs }))),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))),
    }
}

/// POST /api/bg-tasks/kill —— 手动终止后台任务整棵进程树（不触发自动唤醒）。
pub(super) async fn kill_bg_task(Json(req): Json<BgTaskKillReq>) -> (StatusCode, Json<Value>) {
    let id = req.id.trim();
    if id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 id 参数" })),
        );
    }
    match crate::bg_tasks::global().kill(id) {
        Ok(task) => {
            ui_events::emit(json!({
                "kind": "bg_tasks_changed",
                "session_id": task.session_id,
            }));
            (StatusCode::OK, Json(json!({ "ok": true, "task": task })))
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))),
    }
}

/// 安装后台任务完成回调（服务启动时由 `install_shared_state` 调用）：
/// - 始终推 `bg_tasks_changed` 刷新前端状态条；
/// - 非 daemon 且未被手动 kill 的任务完成时，自动唤醒所属会话继续执行：
///   1) 会话正忙 → 走 `steer` 注入到当前轮下一步；
///   2) 前端在线 → 推 `bg_task_wake` 由前端发 `model_only` 流式请求（实时可见）；
///   3) 无前端订阅 → 兜底走 `run_headless_inner` 后台跑完收尾。
pub(super) fn init_wakeup_hook(state: AppState) {
    let rt = tokio::runtime::Handle::try_current().ok();
    let log_dir = (*state.log_dir).clone();
    crate::bg_tasks::init_global(
        log_dir,
        Arc::new(move |summary, tail, was_killed| {
            ui_events::emit(json!({
                "kind": "bg_tasks_changed",
                "session_id": summary.session_id,
            }));

            if summary.is_daemon || was_killed || summary.session_id.trim().is_empty() {
                return;
            }

            let sid = summary.session_id.clone();
            let secs = (summary.duration_ms as f64) / 1000.0;
            let code_str = summary
                .exit_code
                .map(|c| format!("exit={c}"))
                .unwrap_or_else(|| "exit=-".to_string());
            let tail_body = if tail.trim().is_empty() {
                "（无输出）".to_string()
            } else {
                tail
            };
            let wake_msg = format!(
                "<system-reminder>\n后台任务已完成：{}（{}）\n命令：{}\n状态：{}（{}，耗时 {:.1}s）\n日志：{}\n--- 输出尾部 ---\n{}\n</system-reminder>\n\n请基于以上后台任务结果继续完成后续工作；若任务失败请分析报错并修复。",
                summary.id,
                summary.label,
                summary.command,
                summary.status,
                code_str,
                secs,
                summary.log_path,
                tail_body,
            );

            observability::event(
                EventType::State,
                json!({
                    "kind": "bg_task.finished",
                    "session": sid,
                    "task_id": summary.id,
                    "status": summary.status,
                    "exit_code": summary.exit_code,
                    "duration_ms": summary.duration_ms,
                }),
            );

            let state_c = state.clone();
            let summary_c = summary.clone();
            let dispatch = async move {
                // 会话已被删除则放弃唤醒
                if state_c.session.get(&sid).is_none() {
                    return;
                }
                if state_c.cancel.is_active(&sid) {
                    // 会话正在跑：直接通过 steer 注入，下一步立即可见，不撞 409
                    state_c.steer.push(&sid, wake_msg, SteerMode::Steer);
                    return;
                }
                if ui_events::has_subscribers() {
                    ui_events::emit(json!({
                        "kind": "bg_task_wake",
                        "session_id": sid,
                        "task_id": summary_c.id,
                        "label": summary_c.label,
                        "status": summary_c.status,
                        "exit_code": summary_c.exit_code,
                        "message": wake_msg,
                    }));
                    return;
                }
                // 无前端连接：兜底走无头会话完成收尾
                let req = crate::server::headless::HeadlessRequest {
                    message: wake_msg,
                    session_id: sid.clone(),
                    model: String::new(),
                    base_url: String::new(),
                    api_key: String::new(),
                    approval_mode: String::new(),
                    plan_mode: false,
                    on_approval: String::new(),
                    timeout_secs: 600,
                    budget_tokens: 0,
                    config_id: String::new(),
                    purpose: "bg_task".to_string(),
                    parent_session: String::new(),
                    workspace: summary_c.workspace,
                };
                let _ = crate::server::headless::run_headless_inner(state_c, req).await;
            };

            if let Some(h) = &rt {
                h.spawn(dispatch);
            }
        }),
    );
}
