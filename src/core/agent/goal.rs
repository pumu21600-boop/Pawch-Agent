//! 上下文压缩自动目标锚定：
//!
//! 不引入额外手动工具（项目级规范归 `AGENTS.md`，步骤清单归 `todo`，避免工具打架与“模型不调就失效”）：
//! - **未触发上下文压缩时**：用户首条任务原话与最新 `todo` 均在当前对话窗口内，本模块返回 `None`，零额外开销；
//! - **一旦触发上下文压缩**（旧历史被摘要压出活跃窗口）：自动从全量会话消息中提取被压出窗口的
//!   「本会话最初的用户核心需求」与「最近一次成功的 `todo` 任务清单进度」，经 `RuntimeContextProjection`
//!   自动锚定回活跃窗口，防止压缩后丢失最初要求或遗忘剩余进度。

use std::collections::HashSet;

use serde_json::Value;

use super::runtime_context::RuntimeContextSection;

pub const RUNTIME_SECTION_NAME: &str = "compaction_anchor";

/// 首条用户需求的锚定字符上限（过长粘贴文本只取头部摘要，避免反噬压缩收益）。
const MAX_OBJECTIVE_CHARS: usize = 600;

/// 根据当前全量消息 `msgs` 与压缩视图 `compact` 自动构建压缩后目标锚点段；
/// 未压缩、或原始需求与最新 `todo` 均仍在活跃窗口内时返回 `None`。
pub fn build_compaction_anchor(
    msgs: &[Value],
    compact: Option<&crate::compact::CompactView>,
) -> Option<RuntimeContextSection> {
    let view = compact?;
    if view.tail_start_id.is_empty() {
        return None;
    }
    let tail_start = msgs
        .iter()
        .position(|m| m.get("id").and_then(Value::as_str) == Some(view.tail_start_id.as_str()))
        .filter(|&i| i > 0)?;

    let evicted_objective = extract_evicted_initial_objective(msgs, tail_start);
    let evicted_todo = extract_evicted_latest_todo(msgs, tail_start);

    if evicted_objective.is_none() && evicted_todo.is_none() {
        return None;
    }

    let mut out = String::from("## Session Goal Anchor (auto-preserved across compaction)\n");
    if let Some(obj) = evicted_objective {
        out.push_str("Original User Request:\n");
        out.push_str(&obj);
        out.push('\n');
    }
    if let Some(todo_text) = evicted_todo {
        if out.ends_with('\n') && out.len() > 60 {
            out.push('\n');
        }
        out.push_str("Latest Todo Progress:\n");
        out.push_str(&todo_text);
        out.push('\n');
    }

    Some(RuntimeContextSection::new(
        RUNTIME_SECTION_NAME,
        out.trim_end().to_string(),
    ))
}

/// 将自动生成的压缩目标锚点同步进 `runtime_sections`（原地更新或移除，保持其余段顺序稳定）。
pub fn sync_compaction_anchor(
    sections: &mut Vec<RuntimeContextSection>,
    msgs: &[Value],
    compact: Option<&crate::compact::CompactView>,
) {
    let anchor = build_compaction_anchor(msgs, compact);
    let pos = sections.iter().position(|s| s.name == RUNTIME_SECTION_NAME);
    match (pos, anchor) {
        (Some(i), Some(sec)) => sections[i] = sec,
        (Some(i), None) => {
            sections.remove(i);
        }
        (None, Some(sec)) => sections.push(sec),
        (None, None) => {}
    }
}

/// 提取被压缩压出窗口的首条真实用户需求（跳过 `model_only` 内部提醒）。
fn extract_evicted_initial_objective(msgs: &[Value], tail_start: usize) -> Option<String> {
    for (idx, m) in msgs.iter().enumerate() {
        if m.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        if crate::session::is_model_only(m) {
            continue;
        }
        let text = extract_user_text(m)?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 首条用户消息仍在活跃窗口内，无需重复锚定
        if idx >= tail_start {
            return None;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        if chars.len() <= MAX_OBJECTIVE_CHARS {
            return Some(trimmed.to_string());
        }
        let head: String = chars.into_iter().take(MAX_OBJECTIVE_CHARS).collect();
        return Some(format!("{head}…"));
    }
    None
}

fn extract_user_text(m: &Value) -> Option<String> {
    match m.get("content")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let joined = parts
                .iter()
                .filter_map(|p| {
                    if p.get("type").and_then(Value::as_str) == Some("text") {
                        p.get("text").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            if joined.trim().is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        _ => None,
    }
}

/// 提取最近一次成功的 `todo` 工具调用：仅当它落在压缩边界之前（已被压出活跃窗口）且清单非空时返回。
fn extract_evicted_latest_todo(msgs: &[Value], tail_start: usize) -> Option<String> {
    let mut failed_ids: HashSet<&str> = HashSet::new();
    let mut succeeded_ids: HashSet<&str> = HashSet::new();
    for m in msgs {
        if m.get("role").and_then(Value::as_str) != Some("tool") {
            continue;
        }
        let Some(id) = m.get("tool_call_id").and_then(Value::as_str) else {
            continue;
        };
        let content = m.get("content").and_then(Value::as_str).unwrap_or("");
        let is_err = m.get("ok").and_then(Value::as_bool) == Some(false)
            || content.starts_with("工具执行失败:")
            || content.starts_with("[recovery:");
        if is_err {
            failed_ids.insert(id);
        } else {
            succeeded_ids.insert(id);
        }
    }

    for (idx, m) in msgs.iter().enumerate().rev() {
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(calls) = m.get("tool_calls").and_then(Value::as_array) else {
            continue;
        };
        for call in calls.iter().rev() {
            if call.pointer("/function/name").and_then(Value::as_str) != Some("todo") {
                continue;
            }
            let id = call.get("id").and_then(Value::as_str).unwrap_or("");
            if !id.is_empty() && (failed_ids.contains(id) || !succeeded_ids.contains(id)) {
                continue;
            }
            // 最近一次成功的 todo 仍在活跃窗口内，无需重复锚定
            if idx >= tail_start {
                return None;
            }
            let args_raw = call
                .pointer("/function/arguments")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Ok(v) = serde_json::from_str::<Value>(args_raw) else {
                return None;
            };
            let items = v.get("todos").and_then(Value::as_array)?;
            if items.is_empty() {
                return None;
            }
            let mut lines = Vec::with_capacity(items.len());
            for item in items {
                let content = item
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if content.is_empty() {
                    continue;
                }
                let status = item
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending");
                lines.push(format!("- [{status}] {content}"));
            }
            if lines.is_empty() {
                return None;
            }
            return Some(lines.join("\n"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact::CompactView;
    use serde_json::json;

    fn sample_compact(tail_start_id: &str) -> CompactView {
        CompactView {
            summary: "前面完成了第一步".to_string(),
            tail_start_id: tail_start_id.to_string(),
            transcript_path: String::new(),
        }
    }

    #[test]
    fn no_compaction_produces_zero_overhead() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "id": "u1", "role": "user", "content": "帮我重构模块 A，绝对不要动 B" }),
        ];
        assert!(build_compaction_anchor(&msgs, None).is_none());
    }

    #[test]
    fn compaction_preserves_evicted_objective_and_latest_todo() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "id": "u1", "role": "user", "content": "把 A 重构掉，绝对不能动 B，最后必须全绿" }),
            json!({
                "id": "a1",
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "t1",
                    "type": "function",
                    "function": {
                        "name": "todo",
                        "arguments": r#"{"todos":[{"content":"重构 A","status":"completed","priority":"high"},{"content":"补单测","status":"in_progress","priority":"high"}]}"#
                    }
                }]
            }),
            json!({ "id": "tr1", "role": "tool", "tool_call_id": "t1", "content": "任务清单已更新" }),
            json!({ "id": "u2", "role": "user", "content": "继续下一步" }),
        ];

        let view = sample_compact("u2");
        let sec = build_compaction_anchor(&msgs, Some(&view)).expect("压缩后应自动生成目标锚点");
        assert_eq!(sec.name, RUNTIME_SECTION_NAME);
        assert!(sec.text.contains("把 A 重构掉，绝对不能动 B"));
        assert!(sec.text.contains("- [completed] 重构 A"));
        assert!(sec.text.contains("- [in_progress] 补单测"));
    }

    #[test]
    fn cleared_or_in_window_todo_is_not_duplicated() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "id": "u1", "role": "user", "content": "初始需求" }),
            json!({
                "id": "a1",
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "t1",
                    "type": "function",
                    "function": { "name": "todo", "arguments": r#"{"todos":[]}"# }
                }]
            }),
            json!({ "id": "tr1", "role": "tool", "tool_call_id": "t1", "content": "任务清单已清空。" }),
            json!({ "id": "u2", "role": "user", "content": "继续" }),
        ];

        let view = sample_compact("u2");
        let sec = build_compaction_anchor(&msgs, Some(&view)).expect("初始需求被压出窗口仍应保留");
        assert!(sec.text.contains("初始需求"));
        assert!(!sec.text.contains("Latest Todo Progress"));
    }
}
