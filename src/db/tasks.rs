//! 任务账本（`<log_dir>/pawch.db` 中的 `tasks` 与 `task_events` 表）。
//!
//! M1 目标：在不引入重型调度引擎的前提下，为主对话轮次（`turn`）、子代理（`subagent`）
//! 和定时任务（`schedule`）建立统一的状态机、持久化账本与关键生命周期事件流水。
//!
//! 状态机（7 态）：
//! `queued -> running <-> waiting_user -> completed | failed | cancelled | incomplete`
//!
//! 关键不变量：
//! - 每次工具调用在执行前写 `tool.started(operation_id = call_id)`，完成后写 `tool.completed`；
//! - 进程正常退出/出错走 `Drop` 守卫或显式收尾进入终态；只有进程崩溃/强杀才会把
//!   `queued`/`running`/`waiting_user` 留在库里，下次启动由 `mark_unfinished_incomplete_at`
//!   统一翻成 `incomplete`，并可按 `unconfirmed_tool_calls_at` 查出有意图无结果的副作用操作。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::open_log_db;

static TASK_LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 注册进程级 `<log_dir>`（`main.rs` 启动时调用一次）。未注册时全局快捷写接口静默空操作，
/// 避免不初始化服务端的单测意外污染磁盘。
pub fn install_log_dir(log_dir: &Path) {
    let _ = TASK_LOG_DIR.set(log_dir.to_path_buf());
}

pub fn installed_log_dir() -> Option<&'static PathBuf> {
    TASK_LOG_DIR.get()
}

/// 任务类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Turn,
    Subagent,
    Schedule,
}

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Turn => "turn",
            TaskKind::Subagent => "subagent",
            TaskKind::Schedule => "schedule",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "subagent" => TaskKind::Subagent,
            "schedule" => TaskKind::Schedule,
            _ => TaskKind::Turn,
        }
    }
}

/// 任务状态机（7 态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    WaitingUser,
    Completed,
    Failed,
    Cancelled,
    Incomplete,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Queued => "queued",
            TaskStatus::Running => "running",
            TaskStatus::WaitingUser => "waiting_user",
            TaskStatus::Completed => "completed",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
            TaskStatus::Incomplete => "incomplete",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(TaskStatus::Queued),
            "running" => Some(TaskStatus::Running),
            "waiting_user" => Some(TaskStatus::WaitingUser),
            "completed" => Some(TaskStatus::Completed),
            "failed" => Some(TaskStatus::Failed),
            "cancelled" => Some(TaskStatus::Cancelled),
            "incomplete" => Some(TaskStatus::Incomplete),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskStatus::Completed
                | TaskStatus::Failed
                | TaskStatus::Cancelled
                | TaskStatus::Incomplete
        )
    }

    /// 状态迁移合法性校验：终态不可再迁移到其它状态。
    pub fn can_transition_to(self, next: TaskStatus) -> bool {
        if self == next {
            return true;
        }
        match self {
            TaskStatus::Queued => matches!(
                next,
                TaskStatus::Running
                    | TaskStatus::Cancelled
                    | TaskStatus::Failed
                    | TaskStatus::Incomplete
            ),
            TaskStatus::Running => matches!(
                next,
                TaskStatus::WaitingUser
                    | TaskStatus::Completed
                    | TaskStatus::Failed
                    | TaskStatus::Cancelled
                    | TaskStatus::Incomplete
            ),
            TaskStatus::WaitingUser => matches!(
                next,
                TaskStatus::Running
                    | TaskStatus::Cancelled
                    | TaskStatus::Failed
                    | TaskStatus::Incomplete
            ),
            TaskStatus::Completed
            | TaskStatus::Failed
            | TaskStatus::Cancelled
            | TaskStatus::Incomplete => false,
        }
    }
}

/// 一条持久化任务记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub parent_id: Option<String>,
    pub session_id: String,
    pub child_session_id: String,
    pub kind: TaskKind,
    pub label: String,
    pub model: String,
    pub task_chars: usize,
    pub status: TaskStatus,
    pub attempt: u32,
    pub tokens: u64,
    pub duration_ms: u64,
    pub started_at: u64,
    pub updated_at: u64,
    pub finished_at: Option<u64>,
    pub error: Option<String>,
}

/// 一条任务事件记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskEventRecord {
    pub seq: i64,
    pub task_id: String,
    pub event_type: String,
    pub operation_id: Option<String>,
    pub payload: Value,
    pub created_at: u64,
}

/// 有意图（`tool.started`）但无结果（`tool.completed`）的工具调用摘要（M2 恢复确认用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnconfirmedToolCall {
    pub operation_id: String,
    pub tool_name: String,
    pub danger_level: u8,
    pub args_preview: String,
    pub started_at: u64,
}

/// 树形任务检查器节点（M4：`GET /api/tasks/tree`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskTreeNode {
    pub id: String,
    /// `turn` | `subagent` | `tool`
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub status: String,
    pub started_at: u64,
    pub duration_ms: u64,
    pub offset_ms: u64,
    pub tokens: u64,
    pub error: Option<String>,
    pub children: Vec<TaskTreeNode>,
}

/// 新建任务参数。
#[derive(Debug, Clone)]
pub struct NewTask {
    pub id: String,
    pub parent_id: Option<String>,
    pub session_id: String,
    pub child_session_id: String,
    pub kind: TaskKind,
    pub label: String,
    pub model: String,
    pub task_chars: usize,
    pub status: TaskStatus,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    let kind_s: String = r.get(4)?;
    let status_s: String = r.get(8)?;
    Ok(TaskRecord {
        id: r.get(0)?,
        parent_id: r.get(1)?,
        session_id: r.get(2)?,
        child_session_id: r.get(3)?,
        kind: TaskKind::parse(&kind_s),
        label: r.get(5)?,
        model: r.get(6)?,
        task_chars: r.get::<_, i64>(7)?.max(0) as usize,
        status: TaskStatus::parse(&status_s).unwrap_or(TaskStatus::Failed),
        attempt: r.get::<_, i64>(9)?.max(1) as u32,
        tokens: r.get::<_, i64>(10)?.max(0) as u64,
        duration_ms: r.get::<_, i64>(11)?.max(0) as u64,
        started_at: r.get::<_, i64>(12)?.max(0) as u64,
        updated_at: r.get::<_, i64>(13)?.max(0) as u64,
        finished_at: r.get::<_, Option<i64>>(14)?.map(|v| v.max(0) as u64),
        error: r.get(15)?,
    })
}

const TASK_SELECT: &str = "SELECT id, parent_id, session_id, child_session_id, kind, label, model, \
    task_chars, status, attempt, tokens, duration_ms, started_at, updated_at, finished_at, error FROM tasks";

/// 创建任务并写入首条事件。
pub fn create_task_at(log_dir: &Path, task: &NewTask) -> anyhow::Result<()> {
    let mut conn = open_log_db(log_dir)?;
    let now = now_ms() as i64;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT OR REPLACE INTO tasks \
         (id, parent_id, session_id, child_session_id, kind, label, model, task_chars, \
          status, attempt, tokens, duration_ms, started_at, updated_at, finished_at, error) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, 0, 0, ?10, ?10, NULL, NULL)",
        params![
            task.id,
            task.parent_id,
            task.session_id,
            task.child_session_id,
            task.kind.as_str(),
            task.label,
            task.model,
            task.task_chars as i64,
            task.status.as_str(),
            now,
        ],
    )?;
    let ev_type = match task.status {
        TaskStatus::Queued => "task.queued",
        TaskStatus::Running => "task.started",
        _ => "task.created",
    };
    let payload = json!({
        "kind": task.kind.as_str(),
        "session_id": task.session_id,
        "label": task.label,
    })
    .to_string();
    tx.execute(
        "INSERT INTO task_events (task_id, event_type, operation_id, payload, created_at) \
         VALUES (?1, ?2, NULL, ?3, ?4)",
        params![task.id, ev_type, payload, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// 状态流转时的可选字段补丁。
#[derive(Debug, Default, Clone, Copy)]
pub struct TaskPatch<'a> {
    pub child_session_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub tokens: Option<u64>,
    pub duration_ms: Option<u64>,
    pub error: Option<&'a str>,
}

/// 按状态机规则推进任务状态并记录对应生命周期事件。
pub fn transition_task_at(
    log_dir: &Path,
    task_id: &str,
    next: TaskStatus,
    patch: &TaskPatch<'_>,
) -> anyhow::Result<bool> {
    let mut conn = open_log_db(log_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let cur_s: Option<String> = tx
        .query_row(
            "SELECT status FROM tasks WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(cur_s) = cur_s else {
        return Ok(false);
    };
    let cur = TaskStatus::parse(&cur_s).unwrap_or(TaskStatus::Failed);
    if !cur.can_transition_to(next) {
        return Ok(false);
    }
    let now = now_ms() as i64;
    let finished_at: Option<i64> = if next.is_terminal() { Some(now) } else { None };
    tx.execute(
        "UPDATE tasks SET \
            status = ?2, \
            child_session_id = COALESCE(?3, child_session_id), \
            model = COALESCE(?4, model), \
            tokens = COALESCE(?5, tokens), \
            duration_ms = COALESCE(?6, duration_ms), \
            updated_at = ?7, \
            finished_at = COALESCE(?8, finished_at), \
            error = COALESCE(?9, error) \
         WHERE id = ?1",
        params![
            task_id,
            next.as_str(),
            patch.child_session_id,
            patch.model,
            patch.tokens.map(|v| v as i64),
            patch.duration_ms.map(|v| v as i64),
            now,
            finished_at,
            patch.error,
        ],
    )?;
    if cur != next {
        let ev_type = match next {
            TaskStatus::Queued => "task.queued",
            TaskStatus::Running => "task.started",
            TaskStatus::WaitingUser => "task.waiting_user",
            TaskStatus::Completed => "task.completed",
            TaskStatus::Failed => "task.failed",
            TaskStatus::Cancelled => "task.cancelled",
            TaskStatus::Incomplete => "task.incomplete",
        };
        let payload = json!({
            "from": cur.as_str(),
            "to": next.as_str(),
            "tokens": patch.tokens,
            "duration_ms": patch.duration_ms,
            "error": patch.error,
        })
        .to_string();
        tx.execute(
            "INSERT INTO task_events (task_id, event_type, operation_id, payload, created_at) \
             VALUES (?1, ?2, NULL, ?3, ?4)",
            params![task_id, ev_type, payload, now],
        )?;
    }
    tx.commit()?;
    Ok(true)
}

/// 追加一条任务事件（如 `tool.started` / `tool.completed`）。
pub fn record_event_at(
    log_dir: &Path,
    task_id: &str,
    event_type: &str,
    operation_id: Option<&str>,
    payload: &Value,
) -> anyhow::Result<()> {
    let conn = open_log_db(log_dir)?;
    let now = now_ms() as i64;
    conn.execute(
        "INSERT INTO task_events (task_id, event_type, operation_id, payload, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![task_id, event_type, operation_id, payload.to_string(), now],
    )?;
    conn.execute(
        "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
        params![task_id, now],
    )?;
    Ok(())
}

/// 读取单条任务。
pub fn get_task_at(log_dir: &Path, task_id: &str) -> anyhow::Result<Option<TaskRecord>> {
    let conn = open_log_db(log_dir)?;
    let sql = format!("{TASK_SELECT} WHERE id = ?1");
    conn.query_row(&sql, params![task_id], row_to_task)
        .optional()
        .map_err(Into::into)
}

/// 查询某子会话当前仍在运行的子代理任务 ID（供 `run_loop` 把子代理内工具事件挂回父派发记录）。
pub fn active_subagent_task_for_child_at(
    log_dir: &Path,
    child_session_id: &str,
) -> anyhow::Result<Option<String>> {
    let conn = open_log_db(log_dir)?;
    conn.query_row(
        "SELECT id FROM tasks WHERE kind = 'subagent' AND child_session_id = ?1 \
         AND status IN ('queued', 'running', 'waiting_user') \
         ORDER BY started_at DESC LIMIT 1",
        params![child_session_id],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

/// 列出近期任务（新→旧），可按 `session_id` 或 `kind` 过滤。
pub fn list_tasks_at(
    log_dir: &Path,
    session_id: Option<&str>,
    kind: Option<TaskKind>,
    limit: usize,
) -> anyhow::Result<Vec<TaskRecord>> {
    let conn = open_log_db(log_dir)?;
    let lim = limit.clamp(1, 500) as i64;
    let mut rows_out = Vec::new();
    match (session_id, kind) {
        (Some(sid), Some(k)) => {
            let sql = format!(
                "{TASK_SELECT} WHERE session_id = ?1 AND kind = ?2 ORDER BY started_at DESC LIMIT ?3"
            );
            let mut stmt = conn.prepare(&sql)?;
            for row in stmt.query_map(params![sid, k.as_str(), lim], row_to_task)? {
                rows_out.push(row?);
            }
        }
        (Some(sid), None) => {
            let sql =
                format!("{TASK_SELECT} WHERE session_id = ?1 ORDER BY started_at DESC LIMIT ?2");
            let mut stmt = conn.prepare(&sql)?;
            for row in stmt.query_map(params![sid, lim], row_to_task)? {
                rows_out.push(row?);
            }
        }
        (None, Some(k)) => {
            let sql = format!("{TASK_SELECT} WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2");
            let mut stmt = conn.prepare(&sql)?;
            for row in stmt.query_map(params![k.as_str(), lim], row_to_task)? {
                rows_out.push(row?);
            }
        }
        (None, None) => {
            let sql = format!("{TASK_SELECT} ORDER BY started_at DESC LIMIT ?1");
            let mut stmt = conn.prepare(&sql)?;
            for row in stmt.query_map(params![lim], row_to_task)? {
                rows_out.push(row?);
            }
        }
    }
    Ok(rows_out)
}

/// 读取某任务的全部事件（按 seq 升序）。
pub fn list_events_at(log_dir: &Path, task_id: &str) -> anyhow::Result<Vec<TaskEventRecord>> {
    let conn = open_log_db(log_dir)?;
    let mut stmt = conn.prepare(
        "SELECT seq, task_id, event_type, operation_id, payload, created_at \
         FROM task_events WHERE task_id = ?1 ORDER BY seq ASC",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![task_id], |r| {
        let payload_s: String = r.get(4)?;
        Ok(TaskEventRecord {
            seq: r.get(0)?,
            task_id: r.get(1)?,
            event_type: r.get(2)?,
            operation_id: r.get(3)?,
            payload: serde_json::from_str(&payload_s).unwrap_or_else(|_| json!({})),
            created_at: r.get::<_, i64>(5)?.max(0) as u64,
        })
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// 启动自愈：把上次进程退出时遗留的未终结任务（`queued`/`running`/`waiting_user`）
/// 统一标记为 `incomplete`，并补记 `task.incomplete` 事件。返回受影响条数。
pub fn mark_unfinished_incomplete_at(log_dir: &Path) -> anyhow::Result<usize> {
    let mut conn = open_log_db(log_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let stale_ids: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, status FROM tasks WHERE status IN ('queued', 'running', 'waiting_user')",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .collect()
    };
    if stale_ids.is_empty() {
        return Ok(0);
    }
    let now = now_ms() as i64;
    for (id, prev) in &stale_ids {
        tx.execute(
            "UPDATE tasks SET status = 'incomplete', updated_at = ?2, finished_at = ?2, \
             error = COALESCE(error, '进程重启导致任务中断') WHERE id = ?1",
            params![id, now],
        )?;
        let payload = json!({
            "from": prev,
            "to": "incomplete",
            "reason": "process_restart",
        })
        .to_string();
        tx.execute(
            "INSERT INTO task_events (task_id, event_type, operation_id, payload, created_at) \
             VALUES (?1, 'task.incomplete', NULL, ?2, ?3)",
            params![id, payload, now],
        )?;
    }
    tx.commit()?;
    Ok(stale_ids.len())
}

/// 查出某任务中「已记录 `tool.started` 但没有匹配 `tool.completed`」的工具调用（未确认副作用）。
pub fn unconfirmed_tool_calls_at(
    log_dir: &Path,
    task_id: &str,
) -> anyhow::Result<Vec<UnconfirmedToolCall>> {
    let events = list_events_at(log_dir, task_id)?;
    let completed: HashSet<String> = events
        .iter()
        .filter(|e| e.event_type == "tool.completed")
        .filter_map(|e| e.operation_id.clone())
        .collect();
    let mut pending = Vec::new();
    for e in events {
        if e.event_type != "tool.started" {
            continue;
        }
        let Some(op_id) = e.operation_id else {
            continue;
        };
        if completed.contains(&op_id) {
            continue;
        }
        pending.push(UnconfirmedToolCall {
            operation_id: op_id,
            tool_name: e
                .payload
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            danger_level: e.payload.get("danger").and_then(Value::as_u64).unwrap_or(0) as u8,
            args_preview: e
                .payload
                .get("args")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            started_at: e.created_at,
        });
    }
    Ok(pending)
}

/// 将单条任务下的 `tool.started`/`tool.completed` 事件配对为工具 Span 节点。
fn tool_spans_for_task(log_dir: &Path, task_id: &str, root_started_at: u64) -> Vec<TaskTreeNode> {
    let Ok(events) = list_events_at(log_dir, task_id) else {
        return Vec::new();
    };
    let mut completed: std::collections::HashMap<String, (bool, u64)> =
        std::collections::HashMap::new();
    for e in &events {
        if e.event_type == "tool.completed"
            && let Some(op) = e.operation_id.as_ref()
        {
            let ok = e.payload.get("ok").and_then(Value::as_bool).unwrap_or(true);
            completed.insert(op.clone(), (ok, e.created_at));
        }
    }
    let mut spans = Vec::new();
    for e in events {
        if e.event_type != "tool.started" {
            continue;
        }
        let op = e.operation_id.unwrap_or_else(|| format!("ev-{}", e.seq));
        let tool = e
            .payload
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or("tool")
            .to_string();
        let args = e
            .payload
            .get("args")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (status, dur) = match completed.get(&op) {
            Some((true, end_ms)) => ("completed".to_string(), end_ms.saturating_sub(e.created_at)),
            Some((false, end_ms)) => ("failed".to_string(), end_ms.saturating_sub(e.created_at)),
            None => ("running".to_string(), 0),
        };
        spans.push(TaskTreeNode {
            id: op,
            kind: "tool".into(),
            label: tool,
            detail: args,
            status,
            started_at: e.created_at,
            duration_ms: dur,
            offset_ms: e.created_at.saturating_sub(root_started_at),
            tokens: 0,
            error: None,
            children: Vec::new(),
        });
    }
    spans
}

/// 按会话组装最近 `limit` 轮任务的调用树（主对话 → 工具 Span + 子代理分支 → 子代理内部工具 Span）。
pub fn list_task_tree_at(
    log_dir: &Path,
    session_id: &str,
    limit: usize,
) -> anyhow::Result<Vec<TaskTreeNode>> {
    let turns = list_tasks_at(log_dir, Some(session_id), Some(TaskKind::Turn), limit)?;
    let subagents = list_tasks_at(log_dir, Some(session_id), Some(TaskKind::Subagent), 200)?;
    let now = now_ms();

    let mut trees = Vec::with_capacity(turns.len());
    for t in turns {
        let turn_end = t.finished_at.unwrap_or(now);
        let turn_dur = if t.duration_ms > 0 {
            t.duration_ms
        } else {
            turn_end.saturating_sub(t.started_at)
        };
        let mut children: Vec<TaskTreeNode> = tool_spans_for_task(log_dir, &t.id, t.started_at)
            .into_iter()
            // subagent 派发工具调用由下面的真实子代理子树替代展示，避免重复行
            .filter(|n| !matches!(n.label.as_str(), "subagent_spawn" | "subagent"))
            .collect();

        for sub in &subagents {
            // 归属到时间窗覆盖该子代理启动时刻的主任务（留 1s 容差防时钟抖动）
            if sub.started_at + 1000 >= t.started_at
                && sub.started_at <= turn_end.saturating_add(1000)
            {
                let sub_dur = if sub.duration_ms > 0 {
                    sub.duration_ms
                } else {
                    sub.finished_at
                        .unwrap_or(now)
                        .saturating_sub(sub.started_at)
                };
                let sub_tools = tool_spans_for_task(log_dir, &sub.id, t.started_at);
                children.push(TaskTreeNode {
                    id: sub.id.clone(),
                    kind: "subagent".into(),
                    label: if sub.label.is_empty() {
                        "子代理".into()
                    } else {
                        sub.label.clone()
                    },
                    detail: sub.model.clone(),
                    status: sub.status.as_str().into(),
                    started_at: sub.started_at,
                    duration_ms: sub_dur,
                    offset_ms: sub.started_at.saturating_sub(t.started_at),
                    tokens: sub.tokens,
                    error: sub.error.clone(),
                    children: sub_tools,
                });
            }
        }
        children.sort_by_key(|c| c.started_at);

        trees.push(TaskTreeNode {
            id: t.id,
            kind: "turn".into(),
            label: if t.label.is_empty() {
                "对话任务".into()
            } else {
                t.label
            },
            detail: t.model,
            status: t.status.as_str().into(),
            started_at: t.started_at,
            duration_ms: turn_dur,
            offset_ms: 0,
            tokens: t.tokens,
            error: t.error,
            children,
        });
    }
    Ok(trees)
}

// —— 进程级便捷入口（未注册 log_dir 时静默空操作；写盘失败只记 debug，不阻断主流程）——

pub fn create_task(task: &NewTask) {
    if let Some(dir) = installed_log_dir()
        && let Err(e) = create_task_at(dir, task)
    {
        crate::observability::debug(&format!("[tasks] create_task({}) 失败: {e}", task.id));
    }
}

pub fn transition_task(task_id: &str, next: TaskStatus, patch: &TaskPatch<'_>) {
    if let Some(dir) = installed_log_dir()
        && let Err(e) = transition_task_at(dir, task_id, next, patch)
    {
        crate::observability::debug(&format!("[tasks] transition_task({task_id}) 失败: {e}"));
    }
}

pub fn record_tool_started(
    task_id: &str,
    operation_id: &str,
    tool_name: &str,
    danger_level: u8,
    args_preview: &str,
) {
    if let Some(dir) = installed_log_dir()
        && let Err(e) = record_event_at(
            dir,
            task_id,
            "tool.started",
            Some(operation_id),
            &json!({
                "tool": tool_name,
                "danger": danger_level,
                "args": args_preview,
            }),
        )
    {
        crate::observability::debug(&format!("[tasks] record_tool_started({task_id}) 失败: {e}"));
    }
}

pub fn record_tool_completed(task_id: &str, operation_id: &str, tool_name: &str, ok: bool) {
    if let Some(dir) = installed_log_dir()
        && let Err(e) = record_event_at(
            dir,
            task_id,
            "tool.completed",
            Some(operation_id),
            &json!({
                "tool": tool_name,
                "ok": ok,
            }),
        )
    {
        crate::observability::debug(&format!(
            "[tasks] record_tool_completed({task_id}) 失败: {e}"
        ));
    }
}

pub fn active_subagent_task_for_child(child_session_id: &str) -> Option<String> {
    installed_log_dir()
        .and_then(|dir| active_subagent_task_for_child_at(dir, child_session_id).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log_dir() -> PathBuf {
        std::env::temp_dir().join(format!("pawch-tasks-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn state_machine_transitions_are_enforced() {
        assert!(TaskStatus::Queued.can_transition_to(TaskStatus::Running));
        assert!(TaskStatus::Queued.can_transition_to(TaskStatus::Cancelled));
        assert!(!TaskStatus::Queued.can_transition_to(TaskStatus::Completed));
        assert!(TaskStatus::Running.can_transition_to(TaskStatus::WaitingUser));
        assert!(TaskStatus::WaitingUser.can_transition_to(TaskStatus::Running));
        assert!(TaskStatus::Running.can_transition_to(TaskStatus::Completed));
        // 终态不可回退
        assert!(!TaskStatus::Completed.can_transition_to(TaskStatus::Running));
        assert!(!TaskStatus::Failed.can_transition_to(TaskStatus::Completed));
        assert!(!TaskStatus::Cancelled.can_transition_to(TaskStatus::Running));
        assert!(!TaskStatus::Incomplete.can_transition_to(TaskStatus::Running));
    }

    #[test]
    fn task_lifecycle_events_and_unconfirmed_tools_roundtrip() {
        let dir = temp_log_dir();
        create_task_at(
            &dir,
            &NewTask {
                id: "turn-1".into(),
                parent_id: None,
                session_id: "sess-a".into(),
                child_session_id: String::new(),
                kind: TaskKind::Turn,
                label: "修 bug".into(),
                model: "gpt-5".into(),
                task_chars: 42,
                status: TaskStatus::Running,
            },
        )
        .unwrap();

        // 工具 1 完整执行；工具 2 只记 started（模拟崩溃窗口）
        record_event_at(
            &dir,
            "turn-1",
            "tool.started",
            Some("call-1"),
            &json!({ "tool": "read_file", "danger": 0, "args": "src/main.rs" }),
        )
        .unwrap();
        record_event_at(
            &dir,
            "turn-1",
            "tool.completed",
            Some("call-1"),
            &json!({ "tool": "read_file", "ok": true }),
        )
        .unwrap();
        record_event_at(
            &dir,
            "turn-1",
            "tool.started",
            Some("call-2"),
            &json!({ "tool": "shell", "danger": 2, "args": "rm -rf dist" }),
        )
        .unwrap();

        // 模拟进程重启：running -> incomplete
        let marked = mark_unfinished_incomplete_at(&dir).unwrap();
        assert_eq!(marked, 1);
        let rec = get_task_at(&dir, "turn-1").unwrap().unwrap();
        assert_eq!(rec.status, TaskStatus::Incomplete);
        assert!(rec.finished_at.is_some());

        // 终态后再次尝试流转应被拒绝
        let moved =
            transition_task_at(&dir, "turn-1", TaskStatus::Completed, &TaskPatch::default())
                .unwrap();
        assert!(!moved, "终态任务不得被改回 completed");

        // 查出未确认副作用：只应包含 call-2
        let pending = unconfirmed_tool_calls_at(&dir, "turn-1").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].operation_id, "call-2");
        assert_eq!(pending[0].tool_name, "shell");
        assert_eq!(pending[0].danger_level, 2);

        let events = list_events_at(&dir, "turn-1").unwrap();
        let types: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();
        assert_eq!(
            types,
            vec![
                "task.started",
                "tool.started",
                "tool.completed",
                "tool.started",
                "task.incomplete"
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subagent_tasks_persist_and_filter_by_kind() {
        let dir = temp_log_dir();
        create_task_at(
            &dir,
            &NewTask {
                id: "disp-1".into(),
                parent_id: Some("sess-root".into()),
                session_id: "sess-root".into(),
                child_session_id: String::new(),
                kind: TaskKind::Subagent,
                label: "调研".into(),
                model: String::new(),
                task_chars: 120,
                status: TaskStatus::Queued,
            },
        )
        .unwrap();
        assert!(
            transition_task_at(
                &dir,
                "disp-1",
                TaskStatus::Running,
                &TaskPatch {
                    child_session_id: Some("sess-child-1"),
                    model: Some("claude-sonnet"),
                    ..Default::default()
                },
            )
            .unwrap()
        );
        assert_eq!(
            active_subagent_task_for_child_at(&dir, "sess-child-1")
                .unwrap()
                .as_deref(),
            Some("disp-1")
        );
        assert!(
            transition_task_at(
                &dir,
                "disp-1",
                TaskStatus::Completed,
                &TaskPatch {
                    tokens: Some(1234),
                    duration_ms: Some(5600),
                    ..Default::default()
                },
            )
            .unwrap()
        );
        assert!(
            active_subagent_task_for_child_at(&dir, "sess-child-1")
                .unwrap()
                .is_none()
        );

        let subs = list_tasks_at(&dir, None, Some(TaskKind::Subagent), 50).unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "disp-1");
        assert_eq!(subs[0].child_session_id, "sess-child-1");
        assert_eq!(subs[0].model, "claude-sonnet");
        assert_eq!(subs[0].tokens, 1234);
        assert_eq!(subs[0].duration_ms, 5600);
        assert_eq!(subs[0].status, TaskStatus::Completed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_tree_nests_subagents_and_tool_spans_under_turn() {
        let dir = temp_log_dir();
        create_task_at(
            &dir,
            &NewTask {
                id: "turn-root".into(),
                parent_id: None,
                session_id: "sess-tree".into(),
                child_session_id: String::new(),
                kind: TaskKind::Turn,
                label: "排查构建慢".into(),
                model: "claude-opus".into(),
                task_chars: 12,
                status: TaskStatus::Running,
            },
        )
        .unwrap();
        record_event_at(
            &dir,
            "turn-root",
            "tool.started",
            Some("c1"),
            &json!({ "tool": "code_index", "danger": 0, "args": "search build" }),
        )
        .unwrap();
        record_event_at(
            &dir,
            "turn-root",
            "tool.completed",
            Some("c1"),
            &json!({ "tool": "code_index", "ok": true }),
        )
        .unwrap();
        create_task_at(
            &dir,
            &NewTask {
                id: "disp-sub".into(),
                parent_id: Some("sess-tree".into()),
                session_id: "sess-tree".into(),
                child_session_id: "sess-child".into(),
                kind: TaskKind::Subagent,
                label: "检查前端体积".into(),
                model: "claude-sonnet".into(),
                task_chars: 20,
                status: TaskStatus::Running,
            },
        )
        .unwrap();
        record_event_at(
            &dir,
            "disp-sub",
            "tool.started",
            Some("sc1"),
            &json!({ "tool": "shell", "danger": 2, "args": "npm run build" }),
        )
        .unwrap();
        record_event_at(
            &dir,
            "disp-sub",
            "tool.completed",
            Some("sc1"),
            &json!({ "tool": "shell", "ok": false }),
        )
        .unwrap();
        transition_task_at(
            &dir,
            "disp-sub",
            TaskStatus::Failed,
            &TaskPatch {
                tokens: Some(500),
                duration_ms: Some(1200),
                error: Some("timeout"),
                ..Default::default()
            },
        )
        .unwrap();
        transition_task_at(
            &dir,
            "turn-root",
            TaskStatus::Completed,
            &TaskPatch {
                tokens: Some(1500),
                duration_ms: Some(3000),
                ..Default::default()
            },
        )
        .unwrap();

        let trees = list_task_tree_at(&dir, "sess-tree", 10).unwrap();
        assert_eq!(trees.len(), 1);
        let root = &trees[0];
        assert_eq!(root.kind, "turn");
        assert_eq!(root.children.len(), 2, "主任务下应挂 1 个工具 + 1 个子代理");
        let sub = root
            .children
            .iter()
            .find(|c| c.kind == "subagent")
            .expect("应包含子代理子树");
        assert_eq!(sub.label, "检查前端体积");
        assert_eq!(sub.status, "failed");
        assert_eq!(sub.children.len(), 1, "子代理下应挂内部工具 span");
        assert_eq!(sub.children[0].label, "shell");
        assert_eq!(sub.children[0].status, "failed");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
