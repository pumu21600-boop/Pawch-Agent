//! 子代理派发：SubagentRunner 的实现（并发度 / 取消级联 / 成本归属都在这层）
//!
//! 对齐 docs/subagent-draft.md：
//! - 子代理 = 独立会话（无头会话跑整轮），主会话「一会话一轮」不变量不碰；
//! - 并发度：全局 `[subagent] max_concurrent` + 单父任务 `per_parent`，满员等待
//!   （`Notify` 唤醒 + 2s 兜底，非 200ms 轮询）；
//! - 取消：父任务被取消 → 级联取消它的全部活跃子代理；
//! - 成本：子代理的模型调用在台账里记 `parent_session` = 父任务 id（按父任务聚合），
//!   且 token 增量并进父任务的预算计数（防拆子代理绕过 budget_tokens）；
//! - 上下文隔离：子代理只看到派发指令，看不到父会话历史；审批门用无头策略
//!   （默认拒绝，派发时可显式放行）。
//! - v1 不支持嵌套派发（子代理不能再派子代理）——防递归烧额度。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

use super::*;
use crate::core::subagent::SubagentRunner;
use crate::server::chat::find_channel;

/// 全局活跃派发表：dispatch_id → 记录（并发度核算 + 取消级联 + 嵌套深度都查它）。
fn running_slot() -> &'static Mutex<HashMap<String, Dispatch>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Dispatch>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 会话 → 派发深度（根会话不在表里 = 0；子代理会话 = 1）。仅内存，重启即失。
fn depth_slot() -> &'static Mutex<HashMap<String, u32>> {
    static DEPTH: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    DEPTH.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 父任务 → 子代理已耗 token 累计（预算并入用水印记账）。
fn tokens_slot() -> &'static Mutex<HashMap<String, u64>> {
    static TOKENS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    TOKENS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 排队中的派发 → 已收到停止请求。排队循环还没进 running_slot，取消按钮/tool
/// 先打标记，事件唤醒后立刻退出。
fn stop_slot() -> &'static Mutex<HashSet<String>> {
    static STOP: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    STOP.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 排队事件唤醒器：有子代理结束或被取消时立刻唤醒所有等待槽位的派发。
fn queue_notify() -> &'static tokio::sync::Notify {
    static N: OnceLock<tokio::sync::Notify> = OnceLock::new();
    N.get_or_init(tokio::sync::Notify::new)
}

/// 派发历史（UI「子代理」面板的数据源；有界环形，新→旧）。
/// 为什么不在前端攒：SSE 事件只推给当时开着的页面，重开/刷新就没了；
/// 跑完的派发要能回看（状态/耗时/token/跳子会话），必须服务端着账。
fn history_slot() -> &'static Mutex<VecDeque<SubagentRecord>> {
    static HISTORY: OnceLock<Mutex<VecDeque<SubagentRecord>>> = OnceLock::new();
    HISTORY.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// 历史容量（条）。子代理是高频操作（一轮可以派好几个），200 条够回看最近若干轮。
const HISTORY_CAP: usize = 200;

/// 一条派发记录（status: queued / running / done / cancelled / timeout / error）。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SubagentRecord {
    pub dispatch: String,
    pub parent: String,
    pub child: String,
    pub label: String,
    pub model: String,
    pub task_chars: usize,
    pub status: String,
    pub tokens: u64,
    pub duration_ms: u128,
    /// 派发时刻（Unix ms）；finished_at 同理，未结束为 None
    pub started_at: u64,
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub isolation: String,
    #[serde(default)]
    pub branch: String,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 推一条 UI 事件（子代理生命周期 → 前端实时条；无人订阅即丢弃，等历史接口兜底）。
/// 审计事件（observability）照旧另发，两路各司其职。
fn ui_push(v: Value) {
    crate::server::ui_events::emit(v);
}

/// 近期派发历史（新→旧；UI 面板拉全量自己按 parent 过滤）。
/// 优先从 `<log_dir>/pawch.db` 任务账本读取（重启后仍可回看历史）；单测未注册 log_dir 时回落内存环形缓冲。
pub(crate) fn recent_dispatches() -> Vec<SubagentRecord> {
    if let Some(dir) = crate::db::tasks::installed_log_dir()
        && let Ok(rows) = crate::db::tasks::list_tasks_at(
            dir,
            None,
            Some(crate::db::tasks::TaskKind::Subagent),
            HISTORY_CAP,
        )
    {
        return rows.into_iter().map(task_to_subagent_record).collect();
    }
    history_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect()
}

fn task_to_subagent_record(t: crate::db::tasks::TaskRecord) -> SubagentRecord {
    use crate::db::tasks::TaskStatus;
    let status = match t.status {
        TaskStatus::Queued => "queued",
        TaskStatus::Running | TaskStatus::WaitingUser => "running",
        TaskStatus::Completed => "done",
        TaskStatus::Cancelled => "cancelled",
        TaskStatus::Failed => {
            if t.error.as_deref() == Some("timeout") {
                "timeout"
            } else {
                "error"
            }
        }
        TaskStatus::Incomplete => "error",
    };
    SubagentRecord {
        dispatch: t.id,
        parent: t.session_id,
        child: t.child_session_id,
        label: t.label,
        model: t.model,
        task_chars: t.task_chars,
        status: status.into(),
        tokens: t.tokens,
        duration_ms: t.duration_ms as u128,
        started_at: t.started_at,
        finished_at: t.finished_at,
        isolation: String::new(),
        branch: String::new(),
    }
}

fn sync_subagent_create(rec: &SubagentRecord) {
    use crate::db::tasks::{NewTask, TaskKind, TaskStatus};
    crate::db::tasks::create_task(&NewTask {
        id: rec.dispatch.clone(),
        parent_id: Some(rec.parent.clone()),
        session_id: rec.parent.clone(),
        child_session_id: rec.child.clone(),
        kind: TaskKind::Subagent,
        label: rec.label.clone(),
        model: rec.model.clone(),
        task_chars: rec.task_chars,
        status: TaskStatus::Queued,
    });
}

fn sync_subagent_update(rec: &SubagentRecord) {
    use crate::db::tasks::TaskStatus;
    let (next, err) = match rec.status.as_str() {
        "queued" => (TaskStatus::Queued, None),
        "running" => (TaskStatus::Running, None),
        "done" => (TaskStatus::Completed, None),
        "cancelled" => (TaskStatus::Cancelled, None),
        "timeout" => (TaskStatus::Failed, Some("timeout")),
        other => (TaskStatus::Failed, Some(other)),
    };
    let child = if rec.child.is_empty() {
        None
    } else {
        Some(rec.child.as_str())
    };
    let model = if rec.model.is_empty() {
        None
    } else {
        Some(rec.model.as_str())
    };
    let tokens = if next.is_terminal() {
        Some(rec.tokens)
    } else {
        None
    };
    let dur = if next.is_terminal() {
        Some(rec.duration_ms.min(u64::MAX as u128) as u64)
    } else {
        None
    };
    let patch = crate::db::tasks::TaskPatch {
        child_session_id: child,
        model,
        tokens,
        duration_ms: dur,
        error: err,
    };
    if let Some(dir) = crate::db::tasks::installed_log_dir() {
        match crate::db::tasks::transition_task_at(dir, &rec.dispatch, next, &patch) {
            Ok(true) => {}
            Ok(false) if next.is_terminal() => {
                // 若此前 queued->running 因瞬态并发未落盘，先补推到 running 再落终态，
                // 避免已完成子代理停留在 queued、重启后被误判为 incomplete（红点）。
                let _ = crate::db::tasks::transition_task_at(
                    dir,
                    &rec.dispatch,
                    TaskStatus::Running,
                    &crate::db::tasks::TaskPatch {
                        child_session_id: child,
                        model,
                        tokens: None,
                        duration_ms: None,
                        error: None,
                    },
                );
                let _ = crate::db::tasks::transition_task_at(dir, &rec.dispatch, next, &patch);
            }
            Ok(false) => {}
            Err(e) => {
                crate::observability::debug(&format!(
                    "[tasks] transition_task({}) 失败: {e}",
                    rec.dispatch
                ));
            }
        }
    }
}

/// 按 dispatch id 取消一个活跃子代理（UI「取消」按钮 / `subagent_stop` 工具）。
/// 返回是否找到并受理：执行中的立即置取消位；排队中的打 stop 标记，由排队循环退出。
pub(crate) fn cancel_dispatch(dispatch_id: &str) -> bool {
    let dispatch_id = dispatch_id.trim();
    if dispatch_id.is_empty() {
        return false;
    }
    let hit = {
        let mut running = running_slot().lock().unwrap_or_else(|e| e.into_inner());
        let removed = running.remove(dispatch_id);
        // 同步历史状态：排队/执行中的记录翻成 cancelled
        let mut updated_snap: Option<SubagentRecord> = None;
        if removed.is_some() {
            let mut hist = history_slot().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = hist.iter_mut().find(|r| r.dispatch == dispatch_id) {
                rec.status = "cancelled".into();
                rec.finished_at = Some(now_ms());
                updated_snap = Some(rec.clone());
            }
        }
        (removed, updated_snap)
    };
    if let Some(snap) = hit.1 {
        sync_subagent_update(&snap);
    }
    if let Some(d) = hit.0 {
        d.registry.cancel(&d.child);
        queue_notify().notify_waiters();
        ui_push(json!({
            "kind": "subagent.cancelled",
            "dispatch": dispatch_id,
            "parent": d.parent,
            "child": d.child,
        }));
        return true;
    }
    // 还没进 running_slot：可能还在排队。只对「排队中」受理，跑完的不追认。
    let queued = history_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|r| r.dispatch == dispatch_id && r.status == "queued");
    if queued {
        stop_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(dispatch_id.to_string());
        queue_notify().notify_waiters();
        return true;
    }
    false
}

/// 把一条派发记录翻成 cancelled 并广播（排队取消 / 启动前取消共用）。
fn mark_dispatch_cancelled(dispatch_id: &str, parent: &str, child: &str) {
    history_update(dispatch_id, |r| {
        if !child.is_empty() {
            r.child = child.to_string();
        }
        r.status = "cancelled".into();
        r.finished_at = Some(now_ms());
    });
    ui_push(json!({
        "kind": "subagent.cancelled",
        "dispatch": dispatch_id,
        "parent": parent,
        "child": child,
    }));
}

struct Dispatch {
    parent: String,
    child: String,
    /// 派发时给的标签（`subagent_stop` 按 label 匹配用）
    label: String,
    registry: Arc<crate::core::cancel::CancelRegistry>,
}

/// 子代理派发器（每请求一个，挂进 LoopChannels::subagents）。
pub(super) struct SubagentDispatcher {
    pub state: AppState,
    pub limits: crate::config::SubagentConfig,
    /// 父任务当前轮正在用的渠道三元组（2026-10-25「跟随父对话」模式的依据）：
    /// 请求级覆盖原样带过来（空 = 父任务也没覆盖、用激活配置）。构造点：chat 轮与
    /// 无头轮各传自己的 req 三元组；子代理自己的轮不挂派发器（禁嵌套）。
    pub parent_model: String,
    pub parent_base_url: String,
    pub parent_api_key: String,
    /// 父会话绑定的工作区根路径（并发切工作区时子代理仍钉在父工作区）
    pub parent_workspace: std::path::PathBuf,
}

#[derive(Debug, Deserialize)]
struct SubagentArgs {
    task: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    timeout_secs: u64,
    #[serde(default)]
    isolation: String,
}

#[derive(Debug, Deserialize, Default)]
struct StopArgs {
    /// 精确 dispatch id
    #[serde(default)]
    dispatch: String,
    /// 按派发时的 label 匹配（包含匹配）
    #[serde(default)]
    label: String,
    /// 停本任务派出的全部子代理（不填 dispatch/label 时默认就是全部）
    #[serde(default)]
    all: bool,
    /// 先等这么久再停（毫秒；配合同一批 subagent_spawn 做「跑一会儿再掐」）
    #[serde(default)]
    after_ms: u64,
}

impl StopArgs {
    fn selector(&self) -> &str {
        let d = self.dispatch.trim();
        if !d.is_empty() { d } else { self.label.trim() }
    }

    fn matches(&self, dispatch: &str, label: &str) -> bool {
        if !self.dispatch.trim().is_empty() {
            return dispatch == self.dispatch.trim();
        }
        if self.all || self.label.trim().is_empty() {
            return true;
        }
        label == self.label.trim() || label.contains(self.label.trim())
    }
}

/// 本父任务名下、匹配选择器的「排队中 / 执行中」派发（id, label）。
fn active_matches(parent: &str, args: &StopArgs) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    {
        let running = running_slot().lock().unwrap_or_else(|e| e.into_inner());
        for (id, d) in running.iter() {
            if d.parent == parent && args.matches(id, &d.label) {
                out.push((id.clone(), d.label.clone()));
            }
        }
    }
    {
        let hist = history_slot().lock().unwrap_or_else(|e| e.into_inner());
        for r in hist.iter() {
            if r.parent == parent
                && (r.status == "queued" || r.status == "running")
                && args.matches(&r.dispatch, &r.label)
                && !out.iter().any(|(id, _)| id == &r.dispatch)
            {
                out.push((r.dispatch.clone(), r.label.clone()));
            }
        }
    }
    out
}

// 子代理审批档位一律跟随主对话当前档：模型在派发参数里
// 自选档位的入口已移除——模型常出于谨慎传 read-only，导致主对话明明是「完全访问」，
// 子代理的复合 shell 却被审批卡住。无人值守仍没有用户点审批，命中审批的操作按
// 拒绝回喂（最严的 undo_checkpoint 红线也一样）。

/// 某父任务当前活跃的子代理数。
#[cfg(test)]
fn running_for(parent: &str) -> usize {
    running_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter(|d| d.parent == parent)
        .count()
}

#[cfg(test)]
fn running_total() -> usize {
    running_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
}

fn depth_of(session: &str) -> u32 {
    depth_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session)
        .copied()
        .unwrap_or(0)
}

/// 父任务被取消 → 取消它的全部活跃子代理。返回取消数。
pub fn cancel_children(parent: &str) -> usize {
    let children: Vec<(String, Dispatch)> = {
        let mut running = running_slot().lock().unwrap_or_else(|e| e.into_inner());
        let hit: Vec<(String, Dispatch)> = running
            .iter()
            .filter(|(_, d)| d.parent == parent)
            .map(|(k, d)| {
                (
                    k.clone(),
                    Dispatch {
                        parent: d.parent.clone(),
                        child: d.child.clone(),
                        label: d.label.clone(),
                        registry: d.registry.clone(),
                    },
                )
            })
            .collect();
        for (k, _) in &hit {
            running.remove(k);
        }
        hit
    };
    let mut n = 0;
    let mut cancelled_ids = std::collections::HashSet::new();
    for (dispatch_id, d) in &children {
        d.registry.cancel(&d.child);
        mark_dispatch_cancelled(dispatch_id, &d.parent, &d.child);
        cancelled_ids.insert(dispatch_id.clone());
        n += 1;
    }
    // 排队阶段还没进 running_slot 的同父派发一并标成 cancelled，防弹窗残留蓝灯
    let extra: Vec<(String, String)> = {
        let h = history_slot().lock().unwrap_or_else(|e| e.into_inner());
        h.iter()
            .filter(|r| {
                r.parent == parent
                    && (r.status == "queued" || r.status == "running")
                    && !cancelled_ids.contains(&r.dispatch)
            })
            .map(|r| (r.dispatch.clone(), r.child.clone()))
            .collect()
    };
    for (dispatch_id, child) in extra {
        stop_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(dispatch_id.clone());
        mark_dispatch_cancelled(&dispatch_id, parent, &child);
        n += 1;
    }
    if n > 0 {
        queue_notify().notify_waiters();
        // try_event：单测会直跑这条路径，logger 未初始化时不该 panic（生产环境必已初始化）
        observability::try_event(
            EventType::State,
            json!({ "kind": "subagent.cascade_cancel", "parent": parent, "count": n }),
        );
    }
    n
}

/// 子代理为父任务累计的 token（预算并入用；调用方持水印只取增量）。
pub fn subagent_tokens(parent: &str) -> u64 {
    tokens_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(parent)
        .copied()
        .unwrap_or(0)
}

fn add_tokens(parent: &str, n: u64) {
    if n == 0 {
        return;
    }
    let mut t = tokens_slot().lock().unwrap_or_else(|e| e.into_inner());
    *t.entry(parent.to_string()).or_insert(0) += n;
}

/// 历史入队（新→旧，超容 pop_back），并同步落盘到 pawch.db 任务账本。
fn history_push(rec: SubagentRecord) {
    sync_subagent_create(&rec);
    let mut h = history_slot().lock().unwrap_or_else(|e| e.into_inner());
    h.push_front(rec);
    while h.len() > HISTORY_CAP {
        h.pop_back();
    }
}

/// 按 dispatch id 更新历史记录（queued→running→终态 全生命周期同一段），并同步更新 pawch.db。
fn history_update(dispatch: &str, f: impl FnOnce(&mut SubagentRecord)) {
    let snap = {
        let mut h = history_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = h.iter_mut().find(|r| r.dispatch == dispatch) {
            f(rec);
            Some(rec.clone())
        } else {
            None
        }
    };
    if let Some(rec) = snap {
        sync_subagent_update(&rec);
    }
}

impl SubagentRunner for SubagentDispatcher {
    fn run(
        &self,
        parent_session: &str,
        args_json: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send + '_>> {
        let parent = parent_session.to_string();
        let args = args_json.to_string();
        Box::pin(async move { self.dispatch(&parent, &args).await })
    }

    /// 停止本任务派出的子代理（工具 `subagent(action="stop")`）。
    fn stop(
        &self,
        parent_session: &str,
        args_json: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send + '_>> {
        let parent = parent_session.to_string();
        let args = args_json.to_string();
        Box::pin(async move { self.stop_dispatches(&parent, &args).await })
    }

    /// 列出本任务派出的子代理状态（工具 `subagent(action="list")`）。
    fn list(
        &self,
        parent_session: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send + '_>> {
        let parent = parent_session.to_string();
        Box::pin(async move { self.list_dispatches(&parent) })
    }

    /// 子代理全异步独立运行：父轮取消/打断不再级联取消子代理。
    fn cancel_children(&self, _parent: &str) {}
}

impl SubagentDispatcher {
    fn list_dispatches(&self, parent: &str) -> String {
        let rows: Vec<SubagentRecord> = recent_dispatches()
            .into_iter()
            .filter(|r| r.parent == parent)
            .take(20)
            .collect();
        if rows.is_empty() {
            return "当前会话暂无派发过的子代理。".to_string();
        }
        let mut lines = Vec::with_capacity(rows.len() + 1);
        lines.push(format!(
            "当前会话近期子代理（共 {} 条，新→旧）：",
            rows.len()
        ));
        for r in rows {
            let mut extra = Vec::new();
            if !r.isolation.is_empty() && r.isolation != "none" {
                extra.push(format!("隔离={}", r.isolation));
            }
            if !r.branch.is_empty() {
                extra.push(format!("分支={}", r.branch));
            }
            if r.duration_ms > 0 {
                extra.push(format!("{:.1}s", r.duration_ms as f64 / 1000.0));
            }
            let suffix = if extra.is_empty() {
                String::new()
            } else {
                format!("（{}）", extra.join("，"))
            };
            lines.push(format!(
                "- [{}] {} · dispatch={}{}",
                r.status, r.label, r.dispatch, suffix
            ));
        }
        lines.join("\n")
    }

    /// 停止本任务派出的子代理：按 dispatch id / label / 全部。
    async fn stop_dispatches(&self, parent: &str, args_json: &str) -> String {
        // 空参数 = 停本任务全部
        let args: StopArgs = if args_json.trim().is_empty() {
            StopArgs::default()
        } else {
            match serde_json::from_str(args_json) {
                Ok(a) => a,
                Err(e) => return format!("停止失败：参数不是合法 JSON（{e}）。"),
            }
        };
        let after = args.after_ms.min(300_000);
        if after > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(after)).await;
        }
        // 同批并行调用时 spawn 可能刚在登记，给 400ms 短宽限
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(400);
        loop {
            let hits = active_matches(parent, &args);
            if !hits.is_empty() {
                let mut stopped: Vec<(String, String)> = Vec::new();
                for (id, label) in hits {
                    if cancel_dispatch(&id) {
                        stopped.push((id, label));
                    }
                }
                if !stopped.is_empty() {
                    let lines = stopped
                        .iter()
                        .map(|(id, label)| format!("- {label}（{id}）"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    return format!("已停止 {} 个子代理：\n{lines}", stopped.len());
                }
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        }
        let what = if args.dispatch.trim().is_empty() && args.label.trim().is_empty() {
            "本任务名下".to_string()
        } else {
            format!("匹配「{}」的", args.selector())
        };
        format!(
            "没有{what}正在排队/执行的子代理可停：可能已经跑完（跑完的结果不能撤销），或不是本任务派出的。"
        )
    }

    /// 全异步派发子代理：校验参数/隔离环境后立即投递到后台独立运行并返回 dispatch id，
    /// 不阻塞父轮；子代理完成后通过统一 `wakeup::enqueue_notification` 自动唤醒父会话。
    async fn dispatch(&self, parent: &str, args_json: &str) -> String {
        let args: SubagentArgs = match serde_json::from_str(args_json) {
            Ok(a) => a,
            Err(e) => return format!("派发失败：参数不是合法 JSON（{e}）。请按工具说明重发。"),
        };
        let task = args.task.trim().to_string();
        if task.is_empty() {
            return "派发失败：task 不能为空。".to_string();
        }
        let isolation = match args.isolation.trim().to_ascii_lowercase().as_str() {
            "" | "none" => "none".to_string(),
            "worktree" => "worktree".to_string(),
            other => {
                return format!("派发失败：未知 isolation={other:?}（可选：none / worktree）。");
            }
        };
        // 不支持嵌套：父任务自己就是子代理时拒绝
        if depth_of(parent) >= 1 {
            observability::event(
                EventType::State,
                json!({ "kind": "subagent.rejected", "parent": parent, "reason": "nested" }),
            );
            return "派发失败：子代理不能再派子代理（不支持嵌套）。请直接完成任务。".to_string();
        }
        let (eff_max_concurrent, eff_per_parent, default_timeout_secs, dispatch_mode) = {
            let s = self
                .state
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let (mc, pp) = match s.subagent_max_concurrent {
                Some(n) => (n, n),
                None => (self.limits.max_concurrent, self.limits.per_parent.max(1)),
            };
            let to = s.subagent_timeout_secs.unwrap_or(0);
            let mode = if !s.features.roles {
                "parent".to_string()
            } else {
                s.roles
                    .as_ref()
                    .and_then(|r| r.subagent_mode.as_deref())
                    .unwrap_or("parent")
                    .to_string()
            };
            (mc, pp, to, mode)
        };
        if eff_max_concurrent == 0 {
            return "派发失败：子代理派发已禁用（可在「设置 → 通用 → 子代理」调整派发数量上限）。"
                .to_string();
        }

        let dispatch_id = uuid::Uuid::new_v4().simple().to_string();
        let child = self.state.session.new_id();
        let label = if args.label.trim().is_empty() {
            task.chars().take(20).collect::<String>()
        } else {
            args.label.trim().to_string()
        };
        let task_preview = task.chars().take(80).collect::<String>();
        let spawn_epoch = crate::server::wakeup::current_branch_epoch(parent);

        // 若请求 worktree 隔离，同步创建并校验失败即报（避免后台静默失败）
        let worktree_info: Option<crate::worktree::WorktreeInfo> = if isolation == "worktree" {
            let ws_for_wt = self.parent_workspace.clone();
            let wt_id = format!("sub-{}", &dispatch_id[..8]);
            match tokio::task::spawn_blocking(move || {
                crate::worktree::create_worktree(&ws_for_wt, &wt_id)
            })
            .await
            {
                Ok(Ok(info)) => Some(info),
                Ok(Err(e)) => return format!("派发失败：创建 worktree 隔离失败（{e}）。"),
                Err(e) => return format!("派发失败：worktree 线程异常（{e}）。"),
            }
        } else {
            None
        };
        let wt_branch = worktree_info
            .as_ref()
            .map(|w| w.branch.clone())
            .unwrap_or_default();

        // 模型解析：派发级 model 覆盖 > subagent_mode（parent / custom）
        let (mut model, mut base_url, mut api_key) = (String::new(), String::new(), String::new());
        let mut seat_notice: Option<String> = None;
        if !args.model.trim().is_empty() {
            model = args.model.trim().to_string();
        } else if dispatch_mode == "custom" {
            let s = self
                .state
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let role_name = if s.features.roles {
                s.roles
                    .as_ref()
                    .and_then(|r| r.subagent.as_deref())
                    .or_else(|| self.state.roles_cfg.subagent.as_deref())
            } else {
                None
            };
            if let Some(name) = role_name {
                match find_channel(&s, name) {
                    Some(ch) => {
                        model = ch.model.clone();
                        base_url = ch.base_url.clone();
                        api_key = ch.api_key.clone();
                    }
                    None => {
                        seat_notice = Some(format!(
                            "子代理席位配置「{name}」解析失败（配置名不存在或地址为空），本轮回落主渠道"
                        ));
                    }
                }
            }
        } else {
            model = self.parent_model.clone();
            base_url = self.parent_base_url.clone();
            api_key = self.parent_api_key.clone();
        }

        // 审批档位跟随主对话当前档
        let child_mode = self
            .state
            .session_approval
            .read()
            .ok()
            .and_then(|m| m.get(parent).cloned())
            .or_else(|| self.state.approval_mode.read().ok().map(|m| m.clone()))
            .unwrap_or_default();
        let effective_timeout = match (args.timeout_secs, default_timeout_secs) {
            (0, d) => d,
            (a, 0) => a,
            (a, d) => a.min(d),
        };

        // 登记初始 queued 状态并推送前端胶囊事件
        history_push(SubagentRecord {
            dispatch: dispatch_id.clone(),
            parent: parent.to_string(),
            child: child.clone(),
            label: label.clone(),
            model: model.clone(),
            task_chars: task.chars().count(),
            status: "queued".into(),
            tokens: 0,
            duration_ms: 0,
            started_at: now_ms(),
            finished_at: None,
            isolation: isolation.clone(),
            branch: wt_branch.clone(),
        });
        ui_push(json!({
            "kind": "subagent.queued",
            "dispatch": dispatch_id,
            "parent": parent,
            "child": child,
            "label": label,
            "task": task_preview,
            "isolation": isolation,
            "branch": wt_branch,
        }));

        // 异步投递到独立后台任务，不阻塞父轮
        let state_bg = self.state.clone();
        let parent_bg = parent.to_string();
        let dispatch_bg = dispatch_id.clone();
        let child_bg = child.clone();
        let label_bg = label.clone();
        let label_raw_empty = args.label.trim().is_empty();
        let task_bg = task.clone();
        let task_preview_bg = task_preview.clone();
        let isolation_bg = isolation.clone();
        let wt_bg = worktree_info.clone();
        let parent_ws_bg = self.parent_workspace.clone();
        let seat_notice_bg = seat_notice.clone();

        tokio::spawn(async move {
            // 1) 等待并发槽位（只响应显式 stop_slot，父轮取消不级联）
            loop {
                let notified = queue_notify().notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                if stop_slot()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&dispatch_bg)
                {
                    if let Some(wt) = wt_bg.as_ref() {
                        let wt_c = wt.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            crate::worktree::remove_worktree(&wt_c, true)
                        })
                        .await;
                    }
                    mark_dispatch_cancelled(&dispatch_bg, &parent_bg, &child_bg);
                    return;
                }
                let acquired = {
                    let mut running = running_slot().lock().unwrap_or_else(|e| e.into_inner());
                    let cur_total = running.len();
                    let cur_parent = running.values().filter(|d| d.parent == parent_bg).count();
                    if cur_total < eff_max_concurrent && cur_parent < eff_per_parent.max(1) {
                        running.insert(
                            dispatch_bg.clone(),
                            Dispatch {
                                parent: parent_bg.clone(),
                                child: child_bg.clone(),
                                label: label_bg.clone(),
                                registry: state_bg.cancel.clone(),
                            },
                        );
                        true
                    } else {
                        false
                    }
                };
                if acquired {
                    break;
                }
                tokio::select! {
                    () = &mut notified => {}
                    () = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
                }
            }

            let child_depth = depth_of(&parent_bg) + 1;
            depth_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(child_bg.clone(), child_depth);

            // 占坑瞬间被显式 stop
            if stop_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&dispatch_bg)
            {
                running_slot()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&dispatch_bg);
                depth_slot()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&child_bg);
                queue_notify().notify_waiters();
                if let Some(wt) = wt_bg.as_ref() {
                    let wt_c = wt.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::worktree::remove_worktree(&wt_c, true)
                    })
                    .await;
                }
                mark_dispatch_cancelled(&dispatch_bg, &parent_bg, &child_bg);
                return;
            }

            let wt_branch_bg = wt_bg.as_ref().map(|w| w.branch.clone()).unwrap_or_default();
            history_update(&dispatch_bg, |r| {
                r.child = child_bg.clone();
                r.model = model.clone();
                r.status = "running".into();
                r.isolation = isolation_bg.clone();
                r.branch = wt_branch_bg.clone();
            });
            ui_push(json!({
                "kind": "subagent.spawned",
                "dispatch": dispatch_bg,
                "parent": parent_bg,
                "child": child_bg,
                "model": model,
                "label": label_bg,
                "task": task_preview_bg,
                "isolation": isolation_bg,
                "branch": wt_branch_bg,
            }));
            observability::event(
                EventType::State,
                json!({
                    "kind": "subagent.spawned",
                    "task_id": dispatch_bg,
                    "span_id": dispatch_bg,
                    "parent": parent_bg,
                    "child": child_bg,
                    "model": model,
                    "label": label_bg,
                    "isolation": isolation_bg,
                    "branch": wt_branch_bg,
                    "task_chars": task_bg.chars().count(),
                }),
            );

            // 子代理提示词补丁：明确无 ask 工具 + 必须执行父任务给出的完整验证命令 + worktree 说明
            let wt_note = if let Some(wt) = wt_bg.as_ref() {
                format!(
                    "\n- 隔离环境：你当前工作在独立 Git worktree 目录（分支 `{}`，基线 `{}`），可放心修改文件并运行构建/测试；结束后系统会自动提交保留你的改动分支（无改动自动清理），绝不会强行合并主工作区。",
                    wt.branch, wt.base_branch
                )
            } else {
                String::new()
            };
            let message = format!(
                "【子代理任务{}】{task_bg}\n\n（你是被主任务异步派发的独立子代理，请遵守以下纪律：\n\
                 - 你没有 `ask` 工具，无法向用户提问；遇到非致命细节按合理默认推进，并在最终结论中明确说明你的假设或需要主任务确认的点。\n\
                 - 你看不到主任务的对话历史，只依据本任务说明与当前工作区实情工作；审批档位跟随主任务，无人值守，命中审批的操作会被拒绝——优先用无需审批的方式完成，确实受阻请在结论里说明。\n\
                 - **完整验证纪律**：若上面任务中给出了验证命令（测试、构建、检查等），必须在收尾前完整执行并如实汇报验证命令与结果，不得跳过或口头声称通过。{}\n\
                 - 用简洁清晰的中文给出最终结论与关键产出路径。）",
                if label_raw_empty {
                    String::new()
                } else {
                    format!("：{label_bg}")
                },
                wt_note
            );

            let run_workspace = wt_bg
                .as_ref()
                .map(|w| w.path.clone())
                .unwrap_or_else(|| parent_ws_bg.display().to_string());

            let result = crate::server::run_headless_inner(
                state_bg.clone(),
                crate::server::HeadlessRequest {
                    message,
                    session_id: child_bg.clone(),
                    model,
                    base_url,
                    api_key,
                    approval_mode: child_mode,
                    plan_mode: false,
                    on_approval: "deny".to_string(),
                    timeout_secs: effective_timeout,
                    budget_tokens: 0,
                    config_id: String::new(),
                    purpose: "subagent".into(),
                    parent_session: parent_bg.clone(),
                    workspace: run_workspace,
                },
            )
            .await;

            // 回收并发槽与深度
            running_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&dispatch_bg);
            depth_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&child_bg);
            queue_notify().notify_waiters();
            stop_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&dispatch_bg);

            let (status_kind, tokens, ms) = match &result {
                Ok(r) => (r.status.clone(), r.prompt_tokens, r.duration_ms),
                Err(_) => ("error".to_string(), 0, 0),
            };

            // 收尾 worktree：无改动自动清理；有改动自动提交并保留分支 + diff_stat，绝不强行合并主工作区
            let wt_report = if let Some(wt) = wt_bg.as_ref() {
                let wt_c = wt.clone();
                let lbl_c = label_bg.clone();
                match tokio::task::spawn_blocking(move || {
                    crate::worktree::finalize_subagent_worktree(&wt_c, &lbl_c)
                })
                .await
                {
                    Ok(Ok(crate::worktree::SubagentWorktreeOutcome::Clean)) => {
                        Some("工作区隔离：无代码改动，已自动清理临时 worktree 与分支。".to_string())
                    }
                    Ok(Ok(crate::worktree::SubagentWorktreeOutcome::Committed {
                        branch,
                        base_branch,
                        commits,
                        diff_stat,
                    })) => Some(format!(
                        "工作区隔离：改动已自动提交到分支 `{branch}`（相对 `{base_branch}` 领先 {commits} 个提交，未合并主工作区；审阅后可按需 `git merge {branch}` 或 `git diff {base_branch}..{branch}`）。\n--- diff --stat ---\n{}",
                        if diff_stat.trim().is_empty() {
                            "（无 diff 摘要）"
                        } else {
                            diff_stat.trim()
                        }
                    )),
                    Ok(Err(e)) => Some(format!(
                        "工作区隔离收尾失败（分支 `{}` 已保留）：{e}",
                        wt.branch
                    )),
                    Err(e) => Some(format!("工作区隔离收尾线程异常：{e}")),
                }
            } else {
                None
            };

            add_tokens(&parent_bg, tokens);
            history_update(&dispatch_bg, |r| {
                r.status = status_kind.clone();
                r.tokens = tokens;
                r.duration_ms = ms;
                r.finished_at = Some(now_ms());
            });
            ui_push(json!({
                "kind": "subagent.done",
                "dispatch": dispatch_bg,
                "parent": parent_bg,
                "child": child_bg,
                "label": label_bg,
                "status": status_kind,
                "tokens": tokens,
                "duration_ms": ms,
                "isolation": isolation_bg,
                "branch": wt_branch_bg,
            }));
            observability::event(
                EventType::State,
                json!({
                    "kind": "subagent.done",
                    "task_id": dispatch_bg,
                    "span_id": dispatch_bg,
                    "parent": parent_bg,
                    "child": child_bg,
                    "status": status_kind,
                    "tokens": tokens,
                    "duration_ms": ms,
                    "isolation": isolation_bg,
                    "branch": wt_branch_bg,
                }),
            );

            // 被显式停止的子代理不再反向唤醒主会话
            if status_kind == "cancelled" {
                return;
            }

            let answer_body = match result {
                Ok(r) => {
                    let err_detail = r.error.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    let body = if !r.answer.trim().is_empty() {
                        if let Some(e) = err_detail {
                            format!("{}\n[错误] {e}", r.answer.trim())
                        } else {
                            r.answer.trim().to_string()
                        }
                    } else if let Some(e) = err_detail {
                        format!("[错误] {e}")
                    } else {
                        "（子代理没有产出文字）".to_string()
                    };
                    format!(
                        "{}子代理已完成：{}（dispatch={}，状态={}，耗时={:.1}s，输入 token={}）{}{}\n--- 子代理结论 ---\n{}",
                        seat_notice_bg
                            .as_deref()
                            .map(|n| format!("（{n}）\n"))
                            .unwrap_or_default(),
                        label_bg,
                        dispatch_bg,
                        r.status,
                        r.duration_ms as f64 / 1000.0,
                        r.prompt_tokens,
                        wt_report
                            .as_deref()
                            .map(|w| format!("\n{w}"))
                            .unwrap_or_default(),
                        "",
                        body
                    )
                }
                Err((_c, m)) => format!(
                    "子代理执行失败：{}（dispatch={}）{}\n[错误] {m}",
                    label_bg,
                    dispatch_bg,
                    wt_report
                        .as_deref()
                        .map(|w| format!("\n{w}"))
                        .unwrap_or_default(),
                ),
            };

            crate::server::wakeup::enqueue_notification(
                state_bg,
                crate::server::wakeup::WakeItem {
                    session_id: parent_bg,
                    workspace: parent_ws_bg.display().to_string(),
                    kind: crate::server::wakeup::WakeKind::Subagent,
                    id: dispatch_bg,
                    label: label_bg,
                    status: status_kind,
                    body: answer_body,
                    spawn_epoch,
                },
            );
        });

        let iso_note = if !wt_branch.is_empty() {
            format!("worktree（独立分支 `{wt_branch}`）")
        } else {
            "none（共享主工作区）".to_string()
        };
        format!(
            "{}已异步派发子代理「{label}」（dispatch={dispatch_id}，child={child}，隔离={iso_note}）。子代理正在后台独立运行，不会阻塞当前对话；完成后系统会自动发 `[系统通知 - 非用户输入]` 唤醒你并汇报结果，切勿轮询。如需中止可调用 subagent(action=\"stop\", dispatch=\"{dispatch_id}\")。",
            seat_notice
                .as_deref()
                .map(|n| format!("（{n}）\n"))
                .unwrap_or_default(),
        )
    }
}

/// GET /api/subagents — 近期派发历史（新→旧；UI 面板按 parent 会话过滤自己那份）。
pub(super) async fn list_subagents() -> Json<Value> {
    Json(json!({ "dispatches": recent_dispatches() }))
}

#[derive(Deserialize, Default)]
pub(super) struct TasksQuery {
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// GET /api/tasks — 查询持久化任务账本（可按 session_id / kind 过滤）。
pub(super) async fn list_tasks(
    State(state): State<AppState>,
    Query(q): Query<TasksQuery>,
) -> Json<Value> {
    let sid = q.session_id.trim();
    let sid = if sid.is_empty() { None } else { Some(sid) };
    let kind = match q.kind.trim() {
        "turn" => Some(crate::db::tasks::TaskKind::Turn),
        "subagent" => Some(crate::db::tasks::TaskKind::Subagent),
        "schedule" => Some(crate::db::tasks::TaskKind::Schedule),
        _ => None,
    };
    let limit = q.limit.unwrap_or(100);
    let tasks =
        crate::db::tasks::list_tasks_at(&state.log_dir, sid, kind, limit).unwrap_or_default();
    Json(json!({ "tasks": tasks }))
}

#[derive(Deserialize, Default)]
pub(super) struct TaskEventsQuery {
    #[serde(default)]
    id: String,
}

/// GET /api/tasks/events?id=<task_id> — 查询单条任务的详情、生命周期事件与未确认副作用清单。
pub(super) async fn task_events(
    State(state): State<AppState>,
    Query(q): Query<TaskEventsQuery>,
) -> Json<Value> {
    let id = q.id.trim();
    if id.is_empty() {
        return Json(json!({ "task": null, "events": [], "unconfirmed_tools": [] }));
    }
    let task = crate::db::tasks::get_task_at(&state.log_dir, id)
        .ok()
        .flatten();
    let events = crate::db::tasks::list_events_at(&state.log_dir, id).unwrap_or_default();
    let unconfirmed =
        crate::db::tasks::unconfirmed_tool_calls_at(&state.log_dir, id).unwrap_or_default();
    Json(json!({
        "task": task,
        "events": events,
        "unconfirmed_tools": unconfirmed,
    }))
}

#[derive(Deserialize)]
pub(super) struct CancelSubagentReq {
    dispatch: String,
}

#[derive(Deserialize, Default)]
pub(super) struct TaskTreeQuery {
    #[serde(default)]
    session: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// GET /api/tasks/tree?session=<sid>&limit=10 — 按会话返回任务调用树（主任务 → 工具 + 子代理子树）。
pub(super) async fn task_tree(
    State(state): State<AppState>,
    Query(q): Query<TaskTreeQuery>,
) -> Json<Value> {
    let sid = q.session.trim();
    if sid.is_empty() {
        return Json(json!({ "trees": [] }));
    }
    let limit = q.limit.unwrap_or(10).clamp(1, 50);
    let trees = crate::db::tasks::list_task_tree_at(&state.log_dir, sid, limit).unwrap_or_default();
    Json(json!({ "trees": trees }))
}

/// POST /api/subagents/cancel — 取消一个活跃子代理（UI「取消」按钮；
/// 级联取消整组的场景走父任务停止键，这里是单发精确取消）。
pub(super) async fn cancel_subagent(Json(req): Json<CancelSubagentReq>) -> Json<Value> {
    let ok = cancel_dispatch(req.dispatch.trim());
    Json(json!({ "ok": ok }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 沾共享静态（running/history/tokens/depth 都是进程级）的测试全部串行——
    /// 并行会互相清场/插队，断言时灵时不灵（本轮实测：容量测试被并行测试的
    /// clear() 打出一个偏差）。范式同 plugin::REGISTRY_TEST_LOCK。
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn lock() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 清场（本文件静态跨用例共享）。
    fn clear_all() {
        running_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        history_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        tokens_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        depth_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        stop_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
    /// 并发度核算：全局上限 + 单父任务上限都是硬闸；0 = 不许派发。
    #[test]
    fn concurrency_accounting() {
        let _g = lock();
        // 清场（本文件静态跨用例共享）
        clear_all();
        let reg = Arc::new(crate::core::cancel::CancelRegistry::new());
        // 三个会话都「在跑」：注册表里有标志，取消才落得下（try_begin 即登记）
        for sid in ["c1", "c2", "c3"] {
            let f = reg.try_begin(sid).expect("新会话应能占位");
            assert!(!f.is_set());
        }
        let mut running = running_slot().lock().unwrap_or_else(|e| e.into_inner());
        running.insert(
            "d1".into(),
            Dispatch {
                parent: "p1".into(),
                child: "c1".into(),
                label: "L1".into(),
                registry: reg.clone(),
            },
        );
        running.insert(
            "d2".into(),
            Dispatch {
                parent: "p1".into(),
                child: "c2".into(),
                label: "L2".into(),
                registry: reg.clone(),
            },
        );
        running.insert(
            "d3".into(),
            Dispatch {
                parent: "p2".into(),
                child: "c3".into(),
                label: "L3".into(),
                registry: reg.clone(),
            },
        );
        drop(running);
        assert_eq!(running_total(), 3);
        assert_eq!(running_for("p1"), 2);
        assert_eq!(running_for("p2"), 1);
        assert_eq!(running_for("p3"), 0);
        // 取消级联：只取消 p1 的两个子代理
        assert_eq!(cancel_children("p1"), 2);
        assert_eq!(running_for("p1"), 0);
        assert_eq!(running_for("p2"), 1, "别的父任务的子代理不受影响");
        assert!(reg.is_set("c1") && reg.is_set("c2") && !reg.is_set("c3"));
        clear_all();
    }

    /// token 并入：水印式增量（调用方只认自己没计过的那部分）。
    #[test]
    fn token_attribution_accumulates() {
        let _g = lock();
        clear_all();
        assert_eq!(subagent_tokens("p"), 0);
        add_tokens("p", 100);
        add_tokens("p", 0); // 0 不入账
        add_tokens("p", 50);
        assert_eq!(subagent_tokens("p"), 150);
        assert_eq!(subagent_tokens("q"), 0, "父任务之间互不串");
        clear_all();
    }

    /// 嵌套深度：根=0，子代理=1；深度表决定「子代理不能再派」。
    #[test]
    fn depth_guard() {
        let _g = lock();
        clear_all();
        assert_eq!(depth_of("root"), 0);
        // 先算再锁：depth_of 也要锁同一把锁，持锁调用会自锁死
        let child_depth = depth_of("root") + 1;
        depth_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("child".into(), child_depth);
        assert_eq!(depth_of("child"), 1);
        clear_all();
    }

    /// 参数解析：task 必填，其余全缺省。
    #[test]
    fn args_defaults() {
        let a: SubagentArgs = serde_json::from_str(r#"{"task":"调研"}"#).unwrap();
        assert_eq!(a.task, "调研");
        assert!(a.model.is_empty());
        assert_eq!(a.timeout_secs, 0);
        assert!(
            serde_json::from_str::<SubagentArgs>(r#"{"label":"x"}"#).is_err(),
            "缺 task 必须报错"
        );
    }

    /// 历史生命周期：queued → running → 终态，同一段记录就地更新（不堆多条）。
    #[test]
    fn history_lifecycle_updates_in_place() {
        let _g = lock();
        clear_all();
        history_push(SubagentRecord {
            dispatch: "d1".into(),
            parent: "p1".into(),
            child: String::new(),
            label: "调研".into(),
            model: String::new(),
            task_chars: 10,
            status: "queued".into(),
            tokens: 0,
            duration_ms: 0,
            started_at: 1000,
            finished_at: None,
            isolation: String::new(),
            branch: String::new(),
        });
        history_update("d1", |r| {
            r.child = "c1".into();
            r.model = "m1".into();
            r.status = "running".into();
        });
        history_update("d1", |r| {
            r.status = "done".into();
            r.tokens = 4321;
            r.duration_ms = 1500;
            r.finished_at = Some(2500);
        });
        // 更新不存在的 dispatch：静默无操作（不 panic、不插队）
        history_update("nope", |r| r.status = "x".into());
        let all = recent_dispatches();
        assert_eq!(all.len(), 1, "全生命周期只应有一段记录");
        let r = &all[0];
        assert_eq!(r.child, "c1");
        assert_eq!(r.model, "m1");
        assert_eq!(r.status, "done");
        assert_eq!(r.tokens, 4321);
        assert_eq!(r.duration_ms, 1500);
        assert_eq!(r.finished_at, Some(2500));
        clear_all();
    }

    /// 容量边界：超容丢最旧，新的永远在队首。
    #[test]
    fn history_cap_drops_oldest() {
        let _g = lock();
        clear_all();
        for i in 0..HISTORY_CAP + 5 {
            history_push(SubagentRecord {
                dispatch: format!("d{i}"),
                parent: "p".into(),
                child: format!("c{i}"),
                label: format!("L{i}"),
                model: String::new(),
                task_chars: 0,
                status: "done".into(),
                tokens: 0,
                duration_ms: 0,
                started_at: i as u64,
                finished_at: Some(i as u64),
                isolation: String::new(),
                branch: String::new(),
            });
        }
        let all = recent_dispatches();
        assert_eq!(all.len(), HISTORY_CAP, "超容必须截到容量");
        assert_eq!(
            all[0].dispatch,
            format!("d{}", HISTORY_CAP + 4),
            "队首是最新"
        );
        assert_eq!(
            all[HISTORY_CAP - 1].dispatch,
            "d5",
            "队尾是第 6 新（前 5 条被丢）"
        );
        clear_all();
    }

    /// 取消：命中活跃派发（子会话取消标志置位 + 历史翻 cancelled + UI 推一条）；
    /// 未命中（不存在/已结束）返回 false，不误伤。
    #[test]
    fn cancel_dispatch_precise() {
        let _g = lock();
        clear_all();
        clear_all();
        let reg = Arc::new(crate::core::cancel::CancelRegistry::new());
        let _f = reg.try_begin("child-1").expect("占位");
        running_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                "disp-1".into(),
                Dispatch {
                    parent: "p1".into(),
                    child: "child-1".into(),
                    label: "L".into(),
                    registry: reg.clone(),
                },
            );
        history_push(SubagentRecord {
            dispatch: "disp-1".into(),
            parent: "p1".into(),
            child: "child-1".into(),
            label: "L".into(),
            model: String::new(),
            task_chars: 0,
            status: "running".into(),
            tokens: 0,
            duration_ms: 0,
            started_at: 1,
            finished_at: None,
            isolation: String::new(),
            branch: String::new(),
        });
        // UI 总线：取消要推得到（无人订阅时丢弃，这里订一条验真推了）
        let mut rx = crate::server::ui_events::test_subscribe();
        assert!(cancel_dispatch("disp-1"), "活跃派发应取消成功");
        assert!(reg.is_set("child-1"), "子会话取消标志必须置位");
        let rec = recent_dispatches()
            .into_iter()
            .find(|r| r.dispatch == "disp-1")
            .expect("历史在");
        assert_eq!(rec.status, "cancelled");
        assert!(rec.finished_at.is_some(), "取消也要落终态时刻");
        let ev = rx.try_recv().expect("UI 事件应推得到");
        assert_eq!(ev["kind"], "subagent.cancelled");
        assert_eq!(ev["dispatch"], "disp-1");
        assert!(!cancel_dispatch("disp-1"), "重复取消返回 false");
        assert!(!cancel_dispatch("disp-404"), "不存在的 dispatch 返回 false");
        assert!(!reg.is_set("other"), "不相干的会话不许被误伤");
        clear_all();
        clear_all();
    }

    /// subagent_stop 的选择器：dispatch 精确优先，label 包含匹配，全缺省 = 全部。
    #[test]
    fn stop_args_selector() {
        let all = StopArgs::default();
        assert!(all.matches("d1", "任意标签"), "不填选择器 = 停本任务全部");

        let by_label = StopArgs {
            label: "调研".into(),
            ..Default::default()
        };
        assert!(by_label.matches("d1", "深度调研"), "label 支持包含匹配");
        assert!(!by_label.matches("d2", "写代码"));

        let by_id = StopArgs {
            dispatch: "d1".into(),
            label: "调研".into(),
            ..Default::default()
        };
        assert!(
            by_id.matches("d1", "写代码"),
            "dispatch 精确命中优先于 label"
        );
        assert!(
            !by_id.matches("d2", "深度调研"),
            "给了 dispatch 就不再按 label 兜"
        );

        let all_true = StopArgs {
            all: true,
            label: "调研".into(),
            ..Default::default()
        };
        assert!(all_true.matches("d2", "写代码"), "all=true 覆盖 label");
    }

    /// 排队中的派发也能取消：打 stop 标记，由排队循环退出（UI 取消按钮同样受益）。
    #[test]
    fn cancel_queued_dispatch_sets_stop_marker() {
        let _g = lock();
        clear_all();
        history_push(SubagentRecord {
            dispatch: "queued-1".into(),
            parent: "p1".into(),
            child: String::new(),
            label: "排队任务".into(),
            model: String::new(),
            task_chars: 0,
            status: "queued".into(),
            tokens: 0,
            duration_ms: 0,
            started_at: 1,
            finished_at: None,
            isolation: String::new(),
            branch: String::new(),
        });
        assert!(cancel_dispatch("queued-1"), "排队中的派发应受理取消");
        assert!(
            stop_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains("queued-1"),
            "排队中的派发要留下 stop 标记，循环下一拍退出"
        );
        assert!(!cancel_dispatch("done-404"), "不存在的 dispatch 仍是 false");
        clear_all();
    }

    /// 级联取消父会话时，必须同步把历史记录里该派发标为 cancelled，不能让弹窗继续挂蓝灯。
    #[test]
    fn cancel_children_marks_history_cancelled() {
        let _g = lock();
        clear_all();
        let reg = Arc::new(crate::core::cancel::CancelRegistry::new());
        let _flag = reg.try_begin("c-run").unwrap();
        running_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                "d-run".into(),
                Dispatch {
                    parent: "p-cas".into(),
                    child: "c-run".into(),
                    label: "write-f".into(),
                    registry: reg.clone(),
                },
            );
        history_push(SubagentRecord {
            dispatch: "d-run".into(),
            parent: "p-cas".into(),
            child: "c-run".into(),
            label: "write-f".into(),
            model: String::new(),
            task_chars: 10,
            status: "running".into(),
            tokens: 0,
            duration_ms: 0,
            started_at: 1,
            finished_at: None,
            isolation: String::new(),
            branch: String::new(),
        });
        assert_eq!(cancel_children("p-cas"), 1);
        assert!(reg.is_set("c-run"));
        let rec = history_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|r| r.dispatch == "d-run")
            .cloned()
            .unwrap();
        assert_eq!(
            rec.status, "cancelled",
            "级联取消后历史状态必须立刻变成 cancelled"
        );
        clear_all();
    }
}
