//! 任务清单（todo）进度提醒器：防止模型建单后埋头干活、等到收尾才一次性打勾。
//!
//! 设计要点（与 `repeat_guard` 同一套克制原则：只提醒、不中断、不污染用户气泡）：
//! 1. **实时追踪最新清单**：每当本步成功调用 `todo`，立即解析最新清单并清零距上次更新的步数；
//!    新开一轮时也可从会话历史 `msgs` 恢复上一轮未完结的清单。
//! 2. **温和节奏提醒**：只要清单中仍有 `in_progress` 或 `pending` 项，且连续
//!    第 `3`、`7`、`11`... 步（首次 3 步，之后每 4 步）没有更新 `todo`，就在本步工具结果
//!    之后追加一条 `model_only: true` 的 `<system-reminder>` 消息，列出当前未完成项并提醒
//!    模型「做完一个小目标就立刻打勾」。
//! 3. **零噪声**：无清单、已清空、或全部 `completed` 时零开销、零注入。

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::gateway::ToolCall;

/// 持久化消息中的 `kind` 标记：标识 todo 进度提醒（前端隐藏，模型可见）。
pub const KIND_TODO_REMINDER: &str = "todo_reminder";

/// 首次触发提醒前允许未更新 `todo` 的步数。
pub(crate) const FIRST_REMIND_STEPS: usize = 3;
/// 后续重复提醒的步数间隔（3, 7, 11, ...）。
pub(crate) const REPEAT_INTERVAL_STEPS: usize = 4;
/// 提醒正文最多展示的未完成项数量，避免长清单占满上下文。
const MAX_PREVIEW_ITEMS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TodoItem {
    content: String,
    status: String,
}

/// 会话级 `todo` 进度提醒状态机。
#[derive(Debug, Default, Clone)]
pub(crate) struct TodoReminder {
    items: Vec<TodoItem>,
    steps_since_update: usize,
}

impl TodoReminder {
    /// 从已有会话历史恢复最近一次成功更新的 `todo` 清单（步数从 0 重新计）。
    pub(crate) fn restore(msgs: &[Value]) -> Self {
        let mut pending: HashMap<String, String> = HashMap::new();
        let mut latest_items: Vec<TodoItem> = Vec::new();

        for m in msgs {
            match m.get("role").and_then(Value::as_str) {
                Some("assistant") => {
                    if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                        for c in calls {
                            let name = c
                                .pointer("/function/name")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if name != "todo" {
                                continue;
                            }
                            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
                            let args = c
                                .pointer("/function/arguments")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if !id.is_empty() {
                                pending.insert(id.to_string(), args.to_string());
                            }
                        }
                    }
                }
                Some("tool") => {
                    let Some(id) = m.get("tool_call_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(args) = pending.remove(id) else {
                        continue;
                    };
                    let content = m.get("content").and_then(Value::as_str).unwrap_or("");
                    if (content.starts_with("任务清单已更新")
                        || content.starts_with("任务清单已清空"))
                        && let Some(parsed) = parse_todos(&args)
                    {
                        latest_items = parsed;
                    }
                }
                _ => {}
            }
        }

        Self {
            items: latest_items,
            steps_since_update: 0,
        }
    }

    /// 观察本步所有工具调用与结果；若达到提醒节奏则返回待追加的 `model_only` 消息。
    pub(crate) fn observe_step(
        &mut self,
        calls: &[ToolCall],
        results: &[(String, bool)],
    ) -> Option<Value> {
        let mut updated = false;
        for (i, call) in calls.iter().enumerate() {
            if call.name != "todo" {
                continue;
            }
            let ok = results.get(i).map(|(_, ok)| *ok).unwrap_or(false);
            if !ok {
                continue;
            }
            if let Some(parsed) = parse_todos(&call.arguments) {
                self.items = parsed;
                self.steps_since_update = 0;
                updated = true;
            }
        }
        if updated {
            return None;
        }
        if !self.has_unfinished() {
            self.steps_since_update = 0;
            return None;
        }

        self.steps_since_update += 1;
        if self.should_remind() {
            Some(self.build_reminder_msg())
        } else {
            None
        }
    }

    pub(crate) fn steps_since_update(&self) -> usize {
        self.steps_since_update
    }

    pub(crate) fn remaining_count(&self) -> usize {
        self.items
            .iter()
            .filter(|it| it.status != "completed")
            .count()
    }

    fn has_unfinished(&self) -> bool {
        self.items.iter().any(|it| it.status != "completed")
    }

    fn should_remind(&self) -> bool {
        let s = self.steps_since_update;
        s == FIRST_REMIND_STEPS
            || (s > FIRST_REMIND_STEPS
                && (s - FIRST_REMIND_STEPS).is_multiple_of(REPEAT_INTERVAL_STEPS))
    }

    fn build_reminder_msg(&self) -> Value {
        let mut doing = 0usize;
        let mut pending = 0usize;
        let mut unfinished = Vec::new();
        for it in &self.items {
            if it.status == "completed" {
                continue;
            }
            if it.status == "in_progress" {
                doing += 1;
            } else {
                pending += 1;
            }
            unfinished.push(it);
        }
        let total_remaining = unfinished.len();
        let mut lines: Vec<String> = unfinished
            .iter()
            .take(MAX_PREVIEW_ITEMS)
            .map(|it| format!("- [{}] {}", it.status, it.content))
            .collect();
        if total_remaining > MAX_PREVIEW_ITEMS {
            lines.push(format!(
                "- …还有 {} 项未完成",
                total_remaining - MAX_PREVIEW_ITEMS
            ));
        }

        let content = format!(
            "<system-reminder>\n你已连续 {} 步未更新任务清单（todo），当前仍有 {total_remaining} 项未完成（进行中 {doing} / 待办 {pending}）：\n{}\n\n请核对当前进度：每完成一个小目标就**立即**调用 `todo` 将对应项标为 `completed`，并把下一步标为 `in_progress`；不要等到所有任务都做完才一次性打勾。若计划已变化，请同步更新清单。\n</system-reminder>",
            self.steps_since_update,
            lines.join("\n"),
        );

        json!({
            "role": "user",
            "content": content,
            "model_only": true,
            "kind": KIND_TODO_REMINDER,
        })
    }
}

fn parse_todos(args: &str) -> Option<Vec<TodoItem>> {
    let v: Value = serde_json::from_str(args).ok()?;
    let arr = v.get("todos")?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for it in arr {
        let content = it
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if content.is_empty() {
            continue;
        }
        let status = it
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("pending");
        out.push(TodoItem {
            content: content.to_string(),
            status: status.to_string(),
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &str) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments: args.into(),
            thought_signature: None,
        }
    }

    #[test]
    fn reminds_at_expected_cadence_and_resets_on_todo_update() {
        let mut r = TodoReminder::default();
        let todo_call = call(
            "todo",
            r#"{"todos":[{"content":"读代码","status":"in_progress"},{"content":"改实现","status":"pending"}]}"#,
        );
        // 建单当步不提醒
        assert!(
            r.observe_step(&[todo_call], &[("任务清单已更新".into(), true)])
                .is_none()
        );
        let work = [call("read_file", r#"{"path":"a.rs"}"#)];
        let ok = [("ok".into(), true)];

        // 第 1、2 步不提醒
        assert!(r.observe_step(&work, &ok).is_none());
        assert!(r.observe_step(&work, &ok).is_none());
        // 第 3 步触发提醒
        let m3 = r.observe_step(&work, &ok).expect("step 3 should remind");
        assert_eq!(m3["model_only"], json!(true));
        assert_eq!(m3["kind"], json!(KIND_TODO_REMINDER));
        let text = m3["content"].as_str().unwrap();
        assert!(text.contains("连续 3 步"), "{text}");
        assert!(text.contains("读代码"), "{text}");
        assert!(text.contains("改实现"), "{text}");

        // 第 4、5、6 步不提醒，第 7 步再次提醒
        assert!(r.observe_step(&work, &ok).is_none());
        assert!(r.observe_step(&work, &ok).is_none());
        assert!(r.observe_step(&work, &ok).is_none());
        let m7 = r.observe_step(&work, &ok).expect("step 7 should remind");
        assert!(m7["content"].as_str().unwrap().contains("连续 7 步"));

        // 更新 todo 后计数归零
        let todo_done = call(
            "todo",
            r#"{"todos":[{"content":"读代码","status":"completed"},{"content":"改实现","status":"in_progress"}]}"#,
        );
        assert!(
            r.observe_step(&[todo_done], &[("任务清单已更新".into(), true)])
                .is_none()
        );
        assert_eq!(r.steps_since_update(), 0);
        assert_eq!(r.remaining_count(), 1);
    }

    #[test]
    fn silent_when_all_completed_or_cleared() {
        let mut r = TodoReminder::default();
        let all_done = call(
            "todo",
            r#"{"todos":[{"content":"a","status":"completed"}]}"#,
        );
        assert!(
            r.observe_step(&[all_done], &[("任务清单已更新".into(), true)])
                .is_none()
        );
        let work = [call("shell", r#"{"command":"echo hi"}"#)];
        let ok = [("exit=0".into(), true)];
        for _ in 0..10 {
            assert!(r.observe_step(&work, &ok).is_none());
        }

        // 清空也不提醒
        let clear = call("todo", r#"{"todos":[]}"#);
        assert!(
            r.observe_step(&[clear], &[("任务清单已清空。".into(), true)])
                .is_none()
        );
        for _ in 0..10 {
            assert!(r.observe_step(&work, &ok).is_none());
        }
    }

    #[test]
    fn restores_unfinished_list_from_history() {
        let msgs = vec![
            json!({
                "role": "assistant",
                "tool_calls": [{
                    "id": "t1",
                    "type": "function",
                    "function": {
                        "name": "todo",
                        "arguments": r#"{"todos":[{"content":"步骤一","status":"completed"},{"content":"步骤二","status":"in_progress"}]}"#
                    }
                }]
            }),
            json!({
                "role": "tool",
                "tool_call_id": "t1",
                "content": "任务清单已更新：共 2 项（进行中 1 / 待办 0 / 已完成 1）"
            }),
        ];
        let mut r = TodoReminder::restore(&msgs);
        assert_eq!(r.remaining_count(), 1);
        let work = [call("shell", r#"{"command":"ls"}"#)];
        let ok = [("exit=0".into(), true)];
        assert!(r.observe_step(&work, &ok).is_none());
        assert!(r.observe_step(&work, &ok).is_none());
        let msg = r
            .observe_step(&work, &ok)
            .expect("restored todo should remind");
        assert!(msg["content"].as_str().unwrap().contains("步骤二"));
    }
}
