//! 统一后台唤醒与通知合批中心（`shell(background=true)` 与异步 `subagent` 共用）。
//!
//! 设计要点：
//! 1. 统一通知头 `[系统通知 - 非用户输入]`，与真实用户输入彻底隔离；
//! 2. 并发完成合批（350ms 窗口）：同一会话内几乎同时完成的多个后台任务/子代理合并成一条唤醒，
//!    避免连续多次触发模型请求或互相撞锁；
//! 3. 会话回滚防旧分支串台：每条会话维护单调递增 `branch_epoch`；派发时捕获当前 epoch，
//!    回滚/截断/删会话时递增 epoch 并清空待发缓冲，旧分支的延迟通知在落袋前直接丢弃；
//! 4. 三级投递：会话正忙 → `SteerQueue` 注入当前轮下一步；前端在线 → `bg_task_wake` UI 事件
//!    走流式可视化唤醒；无前端订阅 → `run_headless_inner` 后台兜底收尾。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::*;
use crate::core::steer::SteerMode;

/// 统一通知前缀（前端与单测共认，严禁改动字面）。
pub const SYSTEM_NOTICE_HEADER: &str = "[系统通知 - 非用户输入]";

/// 同会话并发完成的合批窗口（毫秒）。
const COALESCE_WINDOW_MS: u64 = 350;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeKind {
    BgTask,
    Subagent,
}

impl WakeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            WakeKind::BgTask => "bg_task",
            WakeKind::Subagent => "subagent",
        }
    }

    pub(crate) fn label_cn(self) -> &'static str {
        match self {
            WakeKind::BgTask => "后台任务",
            WakeKind::Subagent => "子代理",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct WakeItem {
    pub session_id: String,
    pub workspace: String,
    pub kind: WakeKind,
    pub id: String,
    pub label: String,
    pub status: String,
    pub body: String,
    pub spawn_epoch: u64,
}

fn epoch_slot() -> &'static Mutex<HashMap<String, u64>> {
    static EPOCHS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    EPOCHS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_slot() -> &'static Mutex<HashMap<String, Vec<WakeItem>>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Vec<WakeItem>>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 读取会话当前分支代次（派发后台任务 / 子代理时捕获）。
pub fn current_branch_epoch(session_id: &str) -> u64 {
    let sid = session_id.trim();
    if sid.is_empty() {
        return 0;
    }
    epoch_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(sid)
        .copied()
        .unwrap_or(0)
}

/// 会话发生回滚/截断/删除时调用：递增分支代次并清空待发通知缓冲，
/// 确保旧分支的后台任务与子代理完成后不会把过时通知塞回新分支。
pub fn bump_branch_epoch(session_id: &str) -> u64 {
    let sid = session_id.trim();
    if sid.is_empty() {
        return 0;
    }
    let next = {
        let mut map = epoch_slot().lock().unwrap_or_else(|e| e.into_inner());
        let e = map.entry(sid.to_string()).or_insert(0);
        *e = e.saturating_add(1);
        *e
    };
    let dropped = pending_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(sid)
        .map(|v| v.len())
        .unwrap_or(0);
    observability::try_event(
        EventType::State,
        json!({
            "kind": "wakeup.branch_epoch_bumped",
            "session": sid,
            "epoch": next,
            "dropped_pending": dropped,
        }),
    );
    next
}

/// 过滤掉属于旧分支代次的通知条目。
pub(crate) fn filter_valid_items(
    items: Vec<WakeItem>,
    current_epoch: u64,
) -> (Vec<WakeItem>, usize) {
    let mut valid = Vec::with_capacity(items.len());
    let mut dropped = 0usize;
    for item in items {
        if item.spawn_epoch == current_epoch {
            valid.push(item);
        } else {
            dropped += 1;
        }
    }
    (valid, dropped)
}

/// 把一条或多条合批后的后台完成事件格式化为统一的系统唤醒消息。
pub(crate) fn format_wake_batch(items: &[WakeItem]) -> String {
    if items.is_empty() {
        return String::new();
    }
    if items.len() == 1 {
        let item = &items[0];
        return format!(
            "{SYSTEM_NOTICE_HEADER}\n{}\n\n请基于以上{}执行结果继续完成后续工作；若任务失败请分析报错并处理。",
            item.body.trim(),
            item.kind.label_cn(),
        );
    }
    let mut out = format!(
        "{SYSTEM_NOTICE_HEADER}\n以下 {} 项后台执行已同时完成（已合并通知）：\n",
        items.len()
    );
    for (idx, item) in items.iter().enumerate() {
        out.push_str(&format!(
            "\n--- [{}/{}] {}：{}（{}）---\n{}\n",
            idx + 1,
            items.len(),
            item.kind.label_cn(),
            item.label,
            item.status,
            item.body.trim()
        ));
    }
    out.push_str("\n请综合以上全部后台结果继续完成后续工作；若有失败项请分析报错并处理。");
    out
}

/// 投递一条后台完成通知（内部按会话做 350ms 并发合批 + 旧分支丢弃）。
pub(crate) fn enqueue_notification(state: AppState, item: WakeItem) {
    let sid = item.session_id.trim().to_string();
    if sid.is_empty() {
        return;
    }
    let cur_epoch = current_branch_epoch(&sid);
    if item.spawn_epoch != cur_epoch {
        observability::try_event(
            EventType::State,
            json!({
                "kind": "wakeup.stale_branch_discarded",
                "session": sid,
                "item_kind": item.kind.as_str(),
                "item_id": item.id,
                "spawn_epoch": item.spawn_epoch,
                "current_epoch": cur_epoch,
            }),
        );
        return;
    }

    let should_schedule = {
        let mut map = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
        let list = map.entry(sid.clone()).or_default();
        let first = list.is_empty();
        list.push(item);
        first
    };

    if should_schedule {
        let flush_fut = async move {
            tokio::time::sleep(Duration::from_millis(COALESCE_WINDOW_MS)).await;
            flush_session_notifications(state, &sid).await;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(flush_fut);
        }
    }
}

async fn flush_session_notifications(state: AppState, sid: &str) {
    let batch = {
        let mut map = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
        map.remove(sid).unwrap_or_default()
    };
    if batch.is_empty() {
        return;
    }
    let cur_epoch = current_branch_epoch(sid);
    let (valid, dropped) = filter_valid_items(batch, cur_epoch);
    if dropped > 0 {
        observability::try_event(
            EventType::State,
            json!({
                "kind": "wakeup.stale_branch_discarded",
                "session": sid,
                "dropped": dropped,
                "current_epoch": cur_epoch,
            }),
        );
    }
    if valid.is_empty() {
        return;
    }
    // 会话已删除则放弃唤醒
    if state.session.get(sid).is_none() {
        return;
    }

    let wake_msg = format_wake_batch(&valid);
    let workspace = valid
        .iter()
        .rev()
        .find(|x| !x.workspace.trim().is_empty())
        .map(|x| x.workspace.clone())
        .unwrap_or_default();
    let count = valid.len();
    let first = &valid[0];
    let items_meta: Vec<Value> = valid
        .iter()
        .map(|x| {
            json!({
                "kind": x.kind.as_str(),
                "id": x.id,
                "label": x.label,
                "status": x.status,
            })
        })
        .collect();

    if state.cancel.is_active(sid) {
        // 会话正在跑：通过 steer 注入，模型下一步决策立即可见，不撞 409
        state.steer.push(sid, wake_msg, SteerMode::Steer);
        observability::try_event(
            EventType::State,
            json!({
                "kind": "wakeup.delivered",
                "channel": "steer",
                "session": sid,
                "count": count,
            }),
        );
        return;
    }

    if ui_events::has_subscribers() {
        ui_events::emit(json!({
            "kind": "bg_task_wake",
            "session_id": sid,
            "task_id": first.id,
            "label": first.label,
            "status": first.status,
            "count": count,
            "items": items_meta,
            "message": wake_msg,
        }));
        observability::try_event(
            EventType::State,
            json!({
                "kind": "wakeup.delivered",
                "channel": "ui_stream",
                "session": sid,
                "count": count,
            }),
        );
        return;
    }

    // 无前端订阅：兜底走无头会话完成收尾
    observability::try_event(
        EventType::State,
        json!({
            "kind": "wakeup.delivered",
            "channel": "headless",
            "session": sid,
            "count": count,
        }),
    );
    let req = crate::server::headless::HeadlessRequest {
        message: wake_msg,
        session_id: sid.to_string(),
        model: String::new(),
        base_url: String::new(),
        api_key: String::new(),
        approval_mode: String::new(),
        plan_mode: false,
        on_approval: String::new(),
        timeout_secs: 600,
        budget_tokens: 0,
        config_id: String::new(),
        purpose: "bg_wake".to_string(),
        parent_session: String::new(),
        workspace,
    };
    let _ = crate::server::headless::run_headless_inner(state, req).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(kind: WakeKind, id: &str, label: &str, epoch: u64) -> WakeItem {
        WakeItem {
            session_id: "sess-wake-test".into(),
            workspace: String::new(),
            kind,
            id: id.into(),
            label: label.into(),
            status: "done".into(),
            body: format!("详情：{label}"),
            spawn_epoch: epoch,
        }
    }

    #[test]
    fn format_single_and_batched_notices_use_unified_header() {
        let one = format_wake_batch(&[mk_item(WakeKind::Subagent, "d1", "代码审计", 0)]);
        assert!(one.starts_with(SYSTEM_NOTICE_HEADER), "{one}");
        assert!(one.contains("详情：代码审计"), "{one}");

        let two = format_wake_batch(&[
            mk_item(WakeKind::BgTask, "bg-1", "cargo test", 0),
            mk_item(WakeKind::Subagent, "d2", "文档核对", 0),
        ]);
        assert!(two.starts_with(SYSTEM_NOTICE_HEADER), "{two}");
        assert!(two.contains("2 项后台执行已同时完成"), "{two}");
        assert!(two.contains("[1/2] 后台任务：cargo test"), "{two}");
        assert!(two.contains("[2/2] 子代理：文档核对"), "{two}");
    }

    #[test]
    fn branch_epoch_bumps_and_discards_stale_items() {
        let sid = format!("sess-epoch-{}", uuid::Uuid::new_v4().simple());
        let e0 = current_branch_epoch(&sid);
        let e1 = bump_branch_epoch(&sid);
        assert_eq!(e1, e0 + 1);
        assert_eq!(current_branch_epoch(&sid), e1);

        let (valid, dropped) = filter_valid_items(
            vec![
                mk_item(WakeKind::Subagent, "old", "旧分支", e0),
                mk_item(WakeKind::BgTask, "new", "新分支", e1),
            ],
            e1,
        );
        assert_eq!(dropped, 1);
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].id, "new");
    }
}
