//! 工具调用自动配对修复（借鉴 DeepSeek Harness `ToolCallRecovery`）。
//!
//! 解决两类会导致严格协议端点（Anthropic / OpenAI Responses / DeepSeek）400 的悬空
//! `assistant(tool_calls)` 场景：
//! 1. **步内取消 / 中断**：精确区分「派发前取消 (`ABORTED_BEFORE_DISPATCH`)」、
//!    「未记录启动 (`TOOL_NOT_STARTED`)」与「已启动但结果未知 (`TOOL_OUTCOME_UNKNOWN`)」，
//!    已完成的保留真实结果，未完成的按精确语义补齐 `tool` 回执，避免模型对已有副作用
//!    的写/执行工具盲目重试。
//! 2. **会话恢复自愈**：进程崩溃或异常落盘后重开会话时，`repair_dangling_tool_calls`
//!    在 `run_task` 入口自动为历史中缺失 `tool` 回执的 `assistant(tool_calls)` 原位补回
//!    `TOOL_OUTCOME_UNKNOWN` 结果，防止单次崩溃永久损坏整条会话。

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::gateway::ToolCall;

/// 取消发生在该工具调用派发之前：工具从未启动，后续按需可安全重跑。
pub(crate) const CODE_ABORTED_BEFORE_DISPATCH: &str = "ABORTED_BEFORE_DISPATCH";
/// 步内异常终止且工具未记录启动：未执行，按需可安全重试。
pub(crate) const CODE_TOOL_NOT_STARTED: &str = "TOOL_NOT_STARTED";
/// 工具已记录启动（或从崩溃历史恢复），执行结果未知：仅只读/幂等可重试，有副作用须先核验。
pub(crate) const CODE_TOOL_OUTCOME_UNKNOWN: &str = "TOOL_OUTCOME_UNKNOWN";

pub(crate) fn msg_aborted_before_dispatch() -> String {
    format!(
        "已取消 [{CODE_ABORTED_BEFORE_DISPATCH}]：用户终止了本轮任务，该工具在派发前已中止、未执行。"
    )
}

pub(crate) fn msg_tool_not_started() -> String {
    format!(
        "执行中断 [{CODE_TOOL_NOT_STARTED}]：该工具在记录启动前即被中断、未执行。如仍需要可安全重试。"
    )
}

pub(crate) fn msg_tool_outcome_unknown() -> String {
    format!(
        "执行中断 [{CODE_TOOL_OUTCOME_UNKNOWN}]：该工具已开始执行但中途被中断/失败，结果未知。仅在操作为只读或幂等时才可直接重试；若可能产生副作用（写文件、改状态、发请求等），请先核验外部状态或询问用户。"
    )
}

/// 步内单条工具调用的生命周期状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallLifecycle {
    /// 尚未派发执行（排队/等待审批/等待信号量）。
    Pending,
    /// 已开始执行（已越过派发门槛进入 `exec_tool_call`），尚未拿到结果。
    Started,
    /// 已正常拿到结果（包含工具自身返回的业务错误、审批拒绝、Plan/Hook 拦截等）。
    Completed { content: String, ok: bool },
    /// 在执行中途被取消信号打断（已启动、结果未知）。
    AbortedInFlight,
}

/// 步内工具调用状态追踪器：与 `turn.tool_calls` 一一对应。
#[derive(Debug, Clone)]
pub(crate) struct ToolCallTracker {
    states: Vec<CallLifecycle>,
}

impl ToolCallTracker {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            states: vec![CallLifecycle::Pending; len],
        }
    }

    pub(crate) fn mark_started(&mut self, idx: usize) {
        if let Some(s) = self.states.get_mut(idx)
            && matches!(s, CallLifecycle::Pending)
        {
            *s = CallLifecycle::Started;
        }
    }

    pub(crate) fn mark_completed(&mut self, idx: usize, content: String, ok: bool) {
        if let Some(s) = self.states.get_mut(idx) {
            *s = CallLifecycle::Completed { content, ok };
        }
    }

    pub(crate) fn mark_aborted_in_flight(&mut self, idx: usize) {
        if let Some(s) = self.states.get_mut(idx) {
            *s = CallLifecycle::AbortedInFlight;
        }
    }

    /// 取消或异常收尾时补齐所有尚未写入 `msgs` 的 `tool` 回执（幂等、保模型原顺序）。
    ///
    /// - `cancelled == true`：`Pending` 标 `ABORTED_BEFORE_DISPATCH`；
    /// - `cancelled == false`：`Pending` 标 `TOOL_NOT_STARTED`；
    /// - `Started` / `AbortedInFlight`：一律标 `TOOL_OUTCOME_UNKNOWN`；
    /// - `Completed`：补回真实结果，不丢已完成工具的输出。
    pub(crate) fn backfill(&self, msgs: &mut Vec<Value>, calls: &[ToolCall], cancelled: bool) {
        let have: HashSet<String> = msgs
            .iter()
            .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
            .filter_map(|m| {
                m.get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();

        for (i, call) in calls.iter().enumerate() {
            if have.contains(&call.id) {
                continue;
            }
            match self.states.get(i) {
                Some(CallLifecycle::Completed { content, .. }) => {
                    msgs.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": content,
                    }));
                }
                Some(CallLifecycle::Started | CallLifecycle::AbortedInFlight) => {
                    msgs.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": msg_tool_outcome_unknown(),
                        "recovery_code": CODE_TOOL_OUTCOME_UNKNOWN,
                    }));
                }
                Some(CallLifecycle::Pending) | None => {
                    let (content, code) = if cancelled {
                        (msg_aborted_before_dispatch(), CODE_ABORTED_BEFORE_DISPATCH)
                    } else {
                        (msg_tool_not_started(), CODE_TOOL_NOT_STARTED)
                    };
                    msgs.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": content,
                        "recovery_code": code,
                    }));
                }
            }
        }
    }
}

/// 入口历史自愈：扫描 `msgs` 中所有含 `tool_calls` 的 `assistant` 消息，
/// 若其后缺少对应 `tool_call_id` 的 `tool` 回执，紧跟该条 `assistant` 已有连续 `tool`
/// 消息之后按原顺序补齐 `TOOL_OUTCOME_UNKNOWN` 结果。
///
/// 返回本次补齐的悬空调用数；历史完整时零修改、返回 `0`。
pub(crate) fn repair_dangling_tool_calls(msgs: &mut Vec<Value>) -> usize {
    // 收集全历史中所有已存在的 tool_call_id
    let existing_results: HashSet<String> = msgs
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        .filter_map(|m| {
            m.get("tool_call_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .collect();

    // 找出每条含悬空 tool_calls 的 assistant 消息及其插入位置
    let mut insertions: Vec<(usize, Vec<Value>)> = Vec::new();
    let mut repaired = 0usize;

    for (idx, msg) in msgs.iter().enumerate() {
        if msg.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) else {
            continue;
        };
        if calls.is_empty() {
            continue;
        }
        let mut missing: Vec<Value> = Vec::new();
        for c in calls {
            let Some(cid) = c
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !existing_results.contains(cid) {
                missing.push(json!({
                    "role": "tool",
                    "tool_call_id": cid,
                    "content": msg_tool_outcome_unknown(),
                    "recovery_code": CODE_TOOL_OUTCOME_UNKNOWN,
                }));
            }
        }
        if missing.is_empty() {
            continue;
        }
        // 插在该 assistant 后面已有的连续 tool 消息末尾，保持协议相邻配对
        let mut insert_at = idx + 1;
        while insert_at < msgs.len()
            && msgs[insert_at].get("role").and_then(Value::as_str) == Some("tool")
        {
            insert_at += 1;
        }
        repaired += missing.len();
        insertions.push((insert_at, missing));
    }

    // 倒序插入，避免索引漂移
    for (pos, items) in insertions.into_iter().rev() {
        msgs.splice(pos..pos, items);
    }

    repaired
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_call(id: &str, name: &str) -> ToolCall {
        ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments: "{}".to_string(),
            thought_signature: None,
        }
    }

    #[test]
    fn tracker_distinguishes_completed_started_and_pending_on_cancel() {
        let calls = vec![
            mk_call("c1", "read_file"),
            mk_call("c2", "shell"),
            mk_call("c3", "write_file"),
        ];
        let mut tracker = ToolCallTracker::new(calls.len());
        tracker.mark_started(0);
        tracker.mark_completed(0, "文件内容".into(), true);
        tracker.mark_started(1);
        tracker.mark_aborted_in_flight(1);
        // c3 保持 Pending（派发前取消）

        let mut msgs = vec![json!({ "role": "assistant", "content": null, "tool_calls": [] })];
        tracker.backfill(&mut msgs, &calls, true);

        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[1]["tool_call_id"], "c1");
        assert_eq!(msgs[1]["content"], "文件内容");

        assert_eq!(msgs[2]["tool_call_id"], "c2");
        assert_eq!(msgs[2]["recovery_code"], CODE_TOOL_OUTCOME_UNKNOWN);
        assert!(
            msgs[2]["content"]
                .as_str()
                .unwrap()
                .contains(CODE_TOOL_OUTCOME_UNKNOWN)
        );

        assert_eq!(msgs[3]["tool_call_id"], "c3");
        assert_eq!(msgs[3]["recovery_code"], CODE_ABORTED_BEFORE_DISPATCH);
        assert!(
            msgs[3]["content"]
                .as_str()
                .unwrap()
                .contains(CODE_ABORTED_BEFORE_DISPATCH)
        );

        // 幂等：再次调用不重复插入
        let before = msgs.len();
        tracker.backfill(&mut msgs, &calls, true);
        assert_eq!(msgs.len(), before);
    }

    #[test]
    fn tracker_marks_pending_as_not_started_on_error() {
        let calls = vec![mk_call("c1", "read_file")];
        let tracker = ToolCallTracker::new(1);
        let mut msgs = vec![json!({ "role": "assistant", "content": null, "tool_calls": [] })];
        tracker.backfill(&mut msgs, &calls, false);

        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["recovery_code"], CODE_TOOL_NOT_STARTED);
        assert!(
            msgs[1]["content"]
                .as_str()
                .unwrap()
                .contains(CODE_TOOL_NOT_STARTED)
        );
    }

    #[test]
    fn repair_dangling_inserts_adjacent_and_preserves_order() {
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "帮我跑测试" }),
            json!({
                "role": "assistant",
                "content": null,
                "tool_calls": [
                    { "id": "t1", "type": "function", "function": { "name": "read_file", "arguments": "{}" } },
                    { "id": "t2", "type": "function", "function": { "name": "shell", "arguments": "{}" } }
                ]
            }),
            json!({ "role": "tool", "tool_call_id": "t1", "content": "ok" }),
            // t2 缺失（模拟崩溃）
            json!({ "role": "user", "content": "继续" }),
        ];

        let repaired = repair_dangling_tool_calls(&mut msgs);
        assert_eq!(repaired, 1);
        assert_eq!(msgs.len(), 6);
        assert_eq!(msgs[3]["tool_call_id"], "t1");
        assert_eq!(msgs[4]["role"], "tool");
        assert_eq!(msgs[4]["tool_call_id"], "t2");
        assert_eq!(msgs[4]["recovery_code"], CODE_TOOL_OUTCOME_UNKNOWN);
        assert_eq!(msgs[5]["role"], "user");
        assert_eq!(msgs[5]["content"], "继续");

        // 幂等
        assert_eq!(repair_dangling_tool_calls(&mut msgs), 0);
    }
}
