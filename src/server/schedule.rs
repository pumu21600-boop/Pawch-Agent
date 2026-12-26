//! 定时任务接口：清单（含下次运行/通知）/ 新建改 / 删 / 立即运行
//!
//! 数据落 settings.json `schedules`（用户数据，随设置持久化）；运行时态
//! （上次状态/通知）由服务维护。档位/高危策略透传给无头会话，语义与无头会话一致。

use super::*;
use crate::schedule::{self, ScheduleTask};

#[derive(Debug, Deserialize)]
pub(super) struct ScheduleIdQuery {
    #[serde(default)]
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct CronQuery {
    pub cron: String,
}

/// GET /api/schedules —— 任务清单（带下次运行时间与人话描述）+ 最近完成通知。
pub(super) async fn list_schedules(State(state): State<AppState>) -> Json<Value> {
    let schedules: Vec<Value> = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .schedules
        .iter()
        .map(|t| {
            let next = schedule::next_run_ts(t);
            let cron_text = if t.once_ts > 0 {
                chrono::DateTime::from_timestamp(t.once_ts, 0)
                    .map(|d| d.with_timezone(&chrono::Local))
                    .map(|d| format!("单次 · {}", d.format("%Y-%m-%d %H:%M")))
                    .unwrap_or_default()
            } else {
                schedule::parse_cron(&t.cron).map(|c| c.describe()).unwrap_or_default()
            };
            json!({
                "id": t.id,
                "name": t.name,
                "kind": t.kind(),
                "cron": t.cron,
                "once_ts": t.once_ts,
                "cron_text": cron_text,
                "message": t.message,
                "memory_days": t.memory_days,
                "session_mode": if t.session_mode.is_empty() { "new".to_string() } else { t.session_mode.clone() },
                "session_id": t.session_id,
                "workspace": t.workspace,
                "approval_mode": t.approval_mode,
                "on_approval": if t.on_approval.is_empty() { "deny".to_string() } else { t.on_approval.clone() },
                "enabled": t.enabled,
                "timeout_secs": t.timeout_secs,
                // 这三个字段必须回显：保存是整条覆盖，清单漏了哪个，编辑→保存就把哪个清空
                "config_id": t.config_id,
                "model": t.model,
                "budget_tokens": t.budget_tokens,
                "created_ts": t.created_ts,
                "last_run_ts": t.last_run_ts,
                "last_manual_ts": t.last_manual_ts,
                "last_status": t.last_status,
                "last_error": t.last_error,
                "last_session_id": t.last_session_id,
                "next_run_ts": next,
            })
        })
        .collect();
    Json(json!({
        "schedules": schedules,
        "notices": schedule::visible_notices(&state),
    }))
}

/// DELETE /api/schedules/notice?id=<notice_key> —— × 掉一条完成记录（落盘，
/// 壳重启/弹窗重开都不复活）。id 是 notice_key（ts+task_id，界面每行一个 ×）。
pub(super) async fn dismiss_schedule_notice(
    State(state): State<AppState>,
    Query(q): Query<ScheduleIdQuery>,
) -> (StatusCode, Json<Value>) {
    match schedule::dismiss_notice(&state, q.id.trim()) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

/// 编辑既有定时任务后同步排期基准：
/// 1. 单次任务（`once_ts > 0`）重新启用时，把 `last_run_ts` 归零，否则调度器永远判「已跑过」；
/// 2. 周期任务（`once_ts == 0`）从停用重新启用，或修改了 `cron` 表达式时，把排期基准推进到
///    `now`（从当前时刻往后算下一次严格未来触发），避免停用几天后重开或修改 cron 时瞬间补跑历史旧槽；
///    仅修改名称/消息且保持启用与 cron 不变时不动基准，防止意外推迟即将到点的任务。
fn sync_edited_schedule_basis(
    t: &mut ScheduleTask,
    was_enabled: bool,
    old_cron: &str,
    now_ts: i64,
) {
    if t.once_ts > 0 {
        if t.enabled {
            t.last_run_ts = None;
        }
        return;
    }
    let reenabled = !was_enabled && t.enabled;
    let cron_changed = old_cron.trim() != t.cron.trim();
    if t.enabled && (reenabled || cron_changed) {
        t.last_run_ts = Some(now_ts);
    }
}

/// 兼容旧单测名称的薄包装。
#[cfg(test)]
fn reset_reactivated_once(t: &mut ScheduleTask) {
    sync_edited_schedule_basis(
        t,
        t.enabled,
        &t.cron.clone(),
        chrono::Local::now().timestamp(),
    );
}

/// POST /api/schedules —— 新建（id 空）或修改（带 id）。校验不过返回人话错误。
pub(super) async fn save_schedule(
    State(state): State<AppState>,
    Json(mut req): Json<ScheduleTask>,
) -> (StatusCode, Json<Value>) {
    req.name = req.name.trim().to_string();
    req.cron = req.cron.trim().to_string();
    req.message = req.message.trim().to_string();
    req.session_id = req.session_id.trim().to_string();
    if let Err(e) = req.validate() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": e })));
    }
    let is_new = req.id.trim().is_empty();
    if is_new {
        req.id = uuid::Uuid::new_v4().to_string();
        req.created_ts = chrono::Local::now().timestamp();
    }
    {
        // 2026-10-08 修：settings 写互斥——schedules 也住 settings.json，只持
        // settings RwLock 挡不住持 settings_write 的写者（工具/其它 handler），
        // 并发时后写者拿陈旧基线整份覆盘。锁序：settings_write → settings RwLock。
        let _w = state
            .settings_write
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut s = state.settings.write().unwrap_or_else(|e| e.into_inner());
        if is_new {
            s.schedules.push(req.clone());
        } else if let Some(t) = s.schedules.iter_mut().find(|x| x.id == req.id) {
            // created_ts / 运行态以旧值为准（防客户端篡改排期基准）
            let created = t.created_ts;
            let was_enabled = t.enabled;
            let old_cron = t.cron.clone();
            let last_run = t.last_run_ts;
            let last_manual = t.last_manual_ts;
            let last_status = t.last_status.clone();
            let last_error = t.last_error.clone();
            let last_session = t.last_session_id.clone();
            // 已结束的单次任务（无论上次是 done / error / timeout / cancelled）被编辑并重新启用：
            // 清掉旧完成态与错误，卡片回到「待运行」。
            let reactivated_once = t.once_ts > 0 && !was_enabled && req.enabled
                || (t.once_ts > 0
                    && last_status.is_some()
                    && req.enabled
                    && req.once_ts != t.once_ts);
            *t = req.clone();
            t.created_ts = created;
            t.last_run_ts = last_run;
            t.last_manual_ts = last_manual;
            if reactivated_once {
                t.last_status = None;
                t.last_error = None;
            } else {
                t.last_status = last_status;
                t.last_error = last_error;
            }
            t.last_session_id = last_session;
            sync_edited_schedule_basis(t, was_enabled, &old_cron, chrono::Local::now().timestamp());
        } else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("任务不存在: {}", req.id) })),
            );
        }
        let snapshot = s.clone();
        drop(s);
        if let Err(e) = snapshot.save() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("保存失败: {e}") })),
            );
        }
    }
    observability::event(
        EventType::State,
        json!({ "kind": "schedule.saved", "task": req.id, "name": req.name, "new": is_new }),
    );
    (StatusCode::OK, Json(json!({ "ok": true, "id": req.id })))
}

/// DELETE /api/schedules?id= —— 删除任务（正在跑的照常跑完，只是不再触发）。
pub(super) async fn delete_schedule(
    State(state): State<AppState>,
    Query(q): Query<ScheduleIdQuery>,
) -> (StatusCode, Json<Value>) {
    let id = q.id.trim().to_string();
    if id.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "缺少 id" })));
    }
    // 2026-10-08 修：settings 写互斥（同 save_schedule；锁序：settings_write → settings RwLock）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state.settings.write().unwrap_or_else(|e| e.into_inner());
    let before = s.schedules.len();
    s.schedules.retain(|t| t.id != id);
    let removed = s.schedules.len() != before;
    let snapshot = s.clone();
    drop(s);
    if !removed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "任务不存在" })),
        );
    }
    if let Err(e) = snapshot.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("删除落盘失败: {e}") })),
        );
    }
    observability::event(
        EventType::State,
        json!({ "kind": "schedule.deleted", "task": id }),
    );
    (StatusCode::OK, Json(json!({ "ok": true })))
}

/// POST /api/schedules/run?id= —— 立即运行一次（不改排期基准；结果走通知）。
pub(super) async fn run_schedule_now(
    State(state): State<AppState>,
    Query(q): Query<ScheduleIdQuery>,
) -> (StatusCode, Json<Value>) {
    let id = q.id.trim().to_string();
    match schedule::run_now(&state, &id) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "fired": true }))),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "error": e }))),
    }
}

/// GET /api/schedules/cron-text?cron=... —— 编辑器的即时人话预览（解析失败 ok=false，落盘校验仍以 validate 为准）。
pub(super) async fn cron_text(Query(q): Query<CronQuery>) -> Json<Value> {
    match schedule::parse_cron(q.cron.trim()) {
        Ok(c) => Json(json!({ "ok": true, "text": c.describe() })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(once_ts: i64, enabled: bool, last_run_ts: Option<i64>) -> ScheduleTask {
        serde_json::from_value(serde_json::json!({
            "once_ts": once_ts,
            "enabled": enabled,
            "last_run_ts": last_run_ts,
        }))
        .expect("ScheduleTask 反序列化")
    }

    /// 2026-12-01 审计：单次任务跑过 → 自动停用；编辑改期并重新启用时 last_run_ts
    /// 必须归零，否则 is_due 永远认为「已跑过」。
    #[test]
    fn reactivated_once_resets_schedule_basis() {
        let mut t = task(1_800_000_000, true, Some(1_700_000_000));
        reset_reactivated_once(&mut t);
        assert!(
            t.last_run_ts.is_none(),
            "重新启用的一次性任务必须清掉排期基准"
        );
    }

    #[test]
    fn cron_or_disabled_task_keeps_schedule_basis() {
        let mut cron = task(0, true, Some(1));
        reset_reactivated_once(&mut cron);
        assert_eq!(cron.last_run_ts, Some(1), "周期任务的排期基准不能被编辑动");

        let mut disabled = task(1_800_000_000, false, Some(1));
        reset_reactivated_once(&mut disabled);
        assert_eq!(disabled.last_run_ts, Some(1), "没重新启用就不能重置");
    }

    #[test]
    fn reenabling_or_editing_cron_advances_basis_to_now() {
        let now = 1_800_000_000i64;
        // 停用期间错过历史周期，重新启用时基准推进到 now，防瞬间误补跑
        let mut t = task(0, true, Some(1_700_000_000));
        t.cron = "0 9 * * *".into();
        sync_edited_schedule_basis(&mut t, false, "0 9 * * *", now);
        assert_eq!(t.last_run_ts, Some(now));

        // 启用中修改 cron 表达式 → 同样推进基准到 now
        let mut t2 = task(0, true, Some(1_700_000_000));
        t2.cron = "0 18 * * *".into();
        sync_edited_schedule_basis(&mut t2, true, "0 9 * * *", now);
        assert_eq!(t2.last_run_ts, Some(now));

        // 启用中仅改名/改消息（cron 未变）→ 保留原排期基准
        let mut t3 = task(0, true, Some(1_700_000_000));
        t3.cron = "0 9 * * *".into();
        sync_edited_schedule_basis(&mut t3, true, "0 9 * * *", now);
        assert_eq!(t3.last_run_ts, Some(1_700_000_000));
    }
}
