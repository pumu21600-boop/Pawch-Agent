//! 重复工具调用渐进式提醒守卫（对齐 DeepSeek Harness `repeat-tool-reminder`：只提醒、不硬熔断）。
//!
//! 设计要点：
//! 1. **规范化 JSON 参数比对**：递归按 key 排序后比对参数（`{"b":2,"a":1}` 与 `{"a":1,"b":2}`
//!    视为完全相同），不再被键顺序或空白字符绕过。
//! 2. **逐工具调用链追踪**：单轮包含多工具调用时也能抓出其中反复打转的那个调用，不再因同批夹带
//!    其他工具而漏检。
//! 3. **三档递增提醒、永不硬熔断（Observe-and-enrich, never veto）**：
//!    - 连续第 `3` 次：在工具结果后追加温和提醒（`model_only: true`，不打断本步、不污染用户气泡）；
//!    - 连续第 `5`、`8` 次：在工具结果后追加详细提醒（点名工具、连续次数与截断至 500 字符的规范化参数）；
//!    - 超过第 8 次不再刷屏塞满上下文，也不硬熔断强杀（真正的终止权留在用户停止 / 步数上限 / 花费硬闸）。
//! 4. **用户插话重置**：收到真实用户 `steer` 引导时清零计数，跨人工介入不算死循环。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use crate::gateway::ToolCall;

/// 持久化消息中的 `kind` 标记：标识重复工具提醒（前端隐藏，模型可见）。
pub const KIND_REPEAT_TOOL_REMINDER: &str = "repeat_tool_reminder";

/// 触发提醒的连续相同调用档位（完全对齐 DSH `repeat-tool-reminder` 默认 `[3, 5, 8]`）：
/// 首档为温和提醒，后续档位为带工具名、次数与参数预览的详细提醒；只提醒、不硬熔断。
pub(crate) const REPEAT_THRESHOLDS: [usize; 3] = [3, 5, 8];
/// 详细提醒中引用的参数预览上限（防止大写入参数在循环中反向撑爆上下文）。
const ARGS_PREVIEW_MAX_CHARS: usize = 500;

/// 单步评估结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RepeatCheck {
    /// 正常放行，无需提醒。
    Allow,
    /// 工具正常执行完后，追加一条 `model_only` 提醒消息。
    RemindAfterExec {
        tool: String,
        streak: usize,
        detailed: bool,
        message: Value,
    },
}

/// 递归规范化 JSON 参数：对象按 key 字典序重排、消除无关空白；非法 JSON 退回 `trim()`。
pub(crate) fn canonicalize_json_args(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(v) => serialize_canonical(&v),
        Err(_) => trimmed.to_string(),
    }
}

fn serialize_canonical(v: &Value) -> String {
    match v {
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> =
                map.iter().map(|(k, val)| (k.as_str(), val)).collect();
            let mut out = String::from("{");
            for (i, (k, val)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\"")));
                out.push(':');
                out.push_str(&serialize_canonical(val));
            }
            out.push('}');
            out
        }
        Value::Array(arr) => {
            let mut out = String::from("[");
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serialize_canonical(item));
            }
            out.push(']');
            out
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn preview_args(canonical: &str, max_chars: usize) -> String {
    let total = canonical.chars().count();
    if total <= max_chars {
        return canonical.to_string();
    }
    let head: String = canonical.chars().take(max_chars).collect();
    format!("{head}…(truncated, {total} chars total)")
}

/// 逐调用连续重复守卫。
#[derive(Debug, Default)]
pub(crate) struct RepeatToolGuard {
    /// 上一步活跃的 `(tool_name, canonical_args)` -> 连续出现步数。
    active_streaks: HashMap<(String, String), usize>,
}

impl RepeatToolGuard {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 用户发来新引导（steer）时清零计数：跨人工介入不算死循环。
    pub(crate) fn reset(&mut self) {
        self.active_streaks.clear();
    }

    /// 评估本步工具调用批次。
    ///
    /// 同一步内多次相同调用按 1 步计（去重）；若本步任一调用命中提醒阈值 `[3, 5, 8]`，
    /// 返回 `RemindAfterExec`（优先报告最高连续次数），绝不硬熔断。
    pub(crate) fn observe_step(&mut self, calls: &[ToolCall]) -> RepeatCheck {
        let mut step_keys: Vec<(String, String)> = Vec::with_capacity(calls.len());
        let mut seen: HashSet<(String, String)> = HashSet::with_capacity(calls.len());
        for c in calls {
            let key = (c.name.clone(), canonicalize_json_args(&c.arguments));
            if seen.insert(key.clone()) {
                step_keys.push(key);
            }
        }

        let mut next_streaks: HashMap<(String, String), usize> =
            HashMap::with_capacity(step_keys.len());
        let mut worst: Option<(String, String, usize)> = None;

        for (name, args) in step_keys {
            let prev = self
                .active_streaks
                .get(&(name.clone(), args.clone()))
                .copied()
                .unwrap_or(0);
            let streak = prev + 1;
            if worst.as_ref().is_none_or(|(_, _, s)| streak > *s) {
                worst = Some((name.clone(), args.clone(), streak));
            }
            next_streaks.insert((name, args), streak);
        }

        self.active_streaks = next_streaks;

        let Some((tool, canonical_args, streak)) = worst else {
            return RepeatCheck::Allow;
        };

        if !REPEAT_THRESHOLDS.contains(&streak) {
            return RepeatCheck::Allow;
        }

        if streak == REPEAT_THRESHOLDS[0] {
            let text = "<system-reminder>\n\
                 You are repeating the exact same tool call with identical arguments. \
                 Carefully analyze the previous result before calling again: if the task is not complete, \
                 try a different approach or different arguments instead of repeating the call.\n\
                 </system-reminder>";
            return RepeatCheck::RemindAfterExec {
                tool,
                streak,
                detailed: false,
                message: json!({
                    "role": "user",
                    "content": text,
                    "model_only": true,
                    "kind": KIND_REPEAT_TOOL_REMINDER,
                }),
            };
        }

        let preview = preview_args(&canonical_args, ARGS_PREVIEW_MAX_CHARS);
        let text = format!(
            "<system-reminder>\n\
             Repeated tool call detected:\n\
             - tool: {tool}\n\
             - consecutive_calls: {streak}\n\
             - arguments: {preview}\n\
             The repeated calls are not making progress. Do not call this tool with these exact arguments again. \
             Inspect the latest result and choose a different action, different arguments, or finish the task if enough evidence has been gathered.\n\
             </system-reminder>"
        );
        RepeatCheck::RemindAfterExec {
            tool,
            streak,
            detailed: true,
            message: json!({
                "role": "user",
                "content": text,
                "model_only": true,
                "kind": KIND_REPEAT_TOOL_REMINDER,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(name: &str, args: &str) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: args.into(),
            thought_signature: None,
        }
    }

    #[test]
    fn canonicalize_normalizes_key_order_and_whitespace() {
        let a = canonicalize_json_args(r#"{ "b": 2, "a": { "y": true, "x": [1, 2] } }"#);
        let b = canonicalize_json_args(r#"{"a":{"x":[1,2],"y":true},"b":2}"#);
        assert_eq!(a, b);
    }

    #[test]
    fn progressive_escalation_at_3_5_8_never_hard_breaks() {
        let mut g = RepeatToolGuard::new();
        // 第 1、2 次正常放行（含不同 key 顺序）
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]),
            RepeatCheck::Allow
        );
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"line":1,"path":"a.rs"}"#)]),
            RepeatCheck::Allow
        );
        // 第 3 次：温和提醒（model_only）
        match g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]) {
            RepeatCheck::RemindAfterExec {
                tool,
                streak,
                detailed,
                message,
            } => {
                assert_eq!(tool, "read_file");
                assert_eq!(streak, 3);
                assert!(!detailed);
                assert_eq!(message["model_only"], json!(true));
                assert_eq!(message["kind"], json!(KIND_REPEAT_TOOL_REMINDER));
            }
            other => panic!("expected gentle reminder at 3, got {other:?}"),
        }
        // 第 4 次：放行
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]),
            RepeatCheck::Allow
        );
        // 第 5 次：详细提醒（含工具名、次数与参数）
        match g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]) {
            RepeatCheck::RemindAfterExec {
                tool,
                streak,
                detailed,
                message,
            } => {
                assert_eq!(tool, "read_file");
                assert_eq!(streak, 5);
                assert!(detailed);
                let txt = message["content"].as_str().unwrap();
                assert!(txt.contains("tool: read_file"));
                assert!(txt.contains("consecutive_calls: 5"));
                assert!(txt.contains(r#"{"line":1,"path":"a.rs"}"#));
            }
            other => panic!("expected detailed reminder at 5, got {other:?}"),
        }
        // 第 6、7 次：放行，绝不硬熔断
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]),
            RepeatCheck::Allow
        );
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]),
            RepeatCheck::Allow
        );
        // 第 8 次：再次发详细提醒
        match g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]) {
            RepeatCheck::RemindAfterExec {
                tool,
                streak,
                detailed,
                ..
            } => {
                assert_eq!(tool, "read_file");
                assert_eq!(streak, 8);
                assert!(detailed);
            }
            other => panic!("expected detailed reminder at 8, got {other:?}"),
        }
        // 第 9 次起：不再刷屏也不硬熔断
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"a.rs","line":1}"#)]),
            RepeatCheck::Allow
        );
    }

    #[test]
    fn mixed_batch_still_catches_repeating_tool_and_reset_clears() {
        let mut g = RepeatToolGuard::new();
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"x"}"#)]),
            RepeatCheck::Allow
        );
        // 同批夹带 todo 不会重置 read_file 的连续链
        assert_eq!(
            g.observe_step(&[
                mk("read_file", r#"{"path":"x"}"#),
                mk("todo", r#"{"items":[]}"#),
            ]),
            RepeatCheck::Allow
        );
        assert!(matches!(
            g.observe_step(&[mk("read_file", r#"{"path":"x"}"#)]),
            RepeatCheck::RemindAfterExec { streak: 3, .. }
        ));
        // 用户引导重置
        g.reset();
        assert_eq!(
            g.observe_step(&[mk("read_file", r#"{"path":"x"}"#)]),
            RepeatCheck::Allow
        );
    }

    #[test]
    fn detailed_reminder_truncates_large_arguments() {
        let huge = format!(r#"{{"body":"{}"}}"#, "a".repeat(1200));
        let mut g = RepeatToolGuard::new();
        for _ in 0..4 {
            let _ = g.observe_step(&[mk("write_file", &huge)]);
        }
        match g.observe_step(&[mk("write_file", &huge)]) {
            RepeatCheck::RemindAfterExec {
                detailed: true,
                message,
                ..
            } => {
                let txt = message["content"].as_str().unwrap();
                assert!(txt.contains("truncated"));
                assert!(
                    txt.len() < 1200,
                    "提醒文本必须有界，不能把整份大参数塞回上下文"
                );
            }
            other => panic!("expected detailed reminder, got {other:?}"),
        }
    }
}
