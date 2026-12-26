//! 运行时动态上下文投影（借鉴 DeepSeek Harness `RuntimeContextProjection`）。
//!
//! 为什么要把动态上下文从 `system` 提示词剥离：
//! - Anthropic / OpenAI / DeepSeek 的提示词缓存按 `system → tools → messages` 顺序建立前缀；
//!   `system` 里只要有一个字节随轮次变化（如自动记忆写入、身份缓存更新、切换 Plan 模式、
//!   动态增减工作区文件夹），后面的 `tools`（数千 token 的工具 schema）与整段历史消息的
//!   KV Cache 会全部失效。
//! - 本模块把动态运行时段存成结构化 `RuntimeContextSection`，对比当前请求窗口内最近一次
//!   已提交的快照：**没变则不发（零开销、保前缀）**；有变或被压缩抹掉时，以 `model_only: true`
//!   的 `<system-reminder>` user 消息追加在消息末尾，只影响尾部，不打穿前面任何缓存前缀。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// 持久化消息中的 `kind` 标记：标识运行时上下文投影快照。
pub const KIND_RUNTIME_CONTEXT: &str = "runtime_context";

const INTRO_FIRST: &str = "The following information describes your current session:";
const INTRO_SUPERSEDE: &str = "The following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries.";
const CLEARED_BODY: &str = "<system-reminder>\nCurrent runtime context: none. Earlier runtime-context snapshots no longer apply.\n</system-reminder>";

/// 单段具名动态运行时上下文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeContextSection {
    pub name: String,
    pub text: String,
}

impl RuntimeContextSection {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            text: text.into(),
        }
    }
}

/// 窗口内当前保留的快照状态（对齐 DSH 的 `undefined | null | { sections }` 三态）。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Retained {
    /// 整个会话历史上从未注入过运行时上下文快照。
    Never,
    /// 历史上注入过，但已被压缩遮蔽/移出当前活跃窗口（下次必须带覆盖声明重新注入）。
    Evicted,
    /// 当前活跃窗口中保留着最近一次快照；`None` 表示旧记录缺少结构化 sections，须刷新一次。
    Active(Option<Vec<RuntimeContextSection>>),
}

/// 运行时上下文投影器：只追踪已提交状态，按需生成 `<system-reminder>` 追加消息。
#[derive(Debug, Clone)]
pub(crate) struct RuntimeContextProjection {
    retained: Retained,
}

impl RuntimeContextProjection {
    /// 从全量 `msgs`（含下标 0 的 system）和当前压缩视图恢复保留态。
    pub(crate) fn restore(msgs: &[Value], compact: Option<&crate::compact::CompactView>) -> Self {
        let window_start = active_window_start(msgs, compact);
        let mut retained = Retained::Never;

        for (idx, m) in msgs.iter().enumerate().rev() {
            if !is_runtime_context_msg(m) {
                continue;
            }
            if idx >= window_start {
                retained = Retained::Active(extract_sections(m));
            } else {
                retained = Retained::Evicted;
            }
            break;
        }

        Self { retained }
    }

    /// 轮中压缩完成后重算保留态：若上次快照落在被摘要遮蔽的前半段，状态自动转为 `Evicted`，
    /// 下一步请求前自动重新注入最新快照。
    pub(crate) fn on_compacted(
        &mut self,
        msgs: &[Value],
        compact: Option<&crate::compact::CompactView>,
    ) {
        *self = Self::restore(msgs, compact);
    }

    /// 对比候选 `sections` 与当前活跃窗口保留态：
    /// - 从未注入且当前为空 → `None`（零开销）
    /// - 活跃快照与当前完全一致 → `None`（保 KV Cache，不重复注入）
    /// - 其余情况生成待提交的 `model_only` user 消息（此时**不推进**已提交状态，须在真正落进 `msgs` 后调用 `mark_committed`）。
    pub(crate) fn project(&self, sections: &[RuntimeContextSection]) -> Option<Value> {
        let normalized = normalize_sections(sections);
        match &self.retained {
            Retained::Never if normalized.is_empty() => return None,
            Retained::Active(Some(prev)) if prev == &normalized => return None,
            _ => {}
        }

        let content = if normalized.is_empty() {
            CLEARED_BODY.to_string()
        } else {
            let intro = match &self.retained {
                Retained::Never => INTRO_FIRST,
                Retained::Evicted | Retained::Active(_) => INTRO_SUPERSEDE,
            };
            let body = normalized
                .iter()
                .map(|s| escape_closing_tag(&s.text))
                .collect::<Vec<_>>()
                .join("\n\n");
            format!("<system-reminder>\n{intro}\n\n{body}\n</system-reminder>")
        };

        Some(json!({
            "role": "user",
            "content": content,
            "model_only": true,
            "kind": KIND_RUNTIME_CONTEXT,
            "runtime_sections": normalized,
        }))
    }

    /// 当 `project()` 返回的消息真正追加进 `msgs` 后推进已提交状态。
    pub(crate) fn mark_committed(&mut self, sections: &[RuntimeContextSection]) {
        self.retained = Retained::Active(Some(normalize_sections(sections)));
    }
}

pub(crate) fn is_runtime_context_msg(m: &Value) -> bool {
    m.get("kind").and_then(Value::as_str) == Some(KIND_RUNTIME_CONTEXT)
}

fn normalize_sections(sections: &[RuntimeContextSection]) -> Vec<RuntimeContextSection> {
    sections
        .iter()
        .filter_map(|s| {
            let trimmed = s.text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(RuntimeContextSection {
                    name: s.name.clone(),
                    text: trimmed.to_string(),
                })
            }
        })
        .collect()
}

fn active_window_start(msgs: &[Value], compact: Option<&crate::compact::CompactView>) -> usize {
    let Some(v) = compact else {
        return 1;
    };
    if v.tail_start_id.is_empty() {
        return 1;
    }
    msgs.iter()
        .position(|m| m.get("id").and_then(Value::as_str) == Some(v.tail_start_id.as_str()))
        .filter(|&i| i > 0)
        .unwrap_or(1)
}

fn extract_sections(m: &Value) -> Option<Vec<RuntimeContextSection>> {
    let raw = m.get("runtime_sections")?;
    serde_json::from_value::<Vec<RuntimeContextSection>>(raw.clone()).ok()
}

/// 转义内容中可能出现的 `</system-reminder>`（含大小写及尾部空白变体），
/// 防止用户记忆或工作区路径文本提前闭合外层包装标签（对齐 DSH）。
fn escape_closing_tag(text: &str) -> String {
    const NEEDLE: &str = "</system-reminder";
    let lower = text.to_ascii_lowercase();
    if !lower.contains(NEEDLE) {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0usize;
    while i < bytes.len() {
        if i + NEEDLE.len() < bytes.len() && &lower_bytes[i..i + NEEDLE.len()] == NEEDLE.as_bytes()
        {
            let mut j = i + NEEDLE.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'>' {
                out.push_str("<\\");
                out.push_str(&text[i + 1..=j]);
                i = j + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_initial_context_is_noop() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hi" }),
        ];
        let proj = RuntimeContextProjection::restore(&msgs, None);
        assert!(proj.project(&[]).is_none());
        assert!(
            proj.project(&[RuntimeContextSection::new("memory", "   \n ")])
                .is_none()
        );
    }

    #[test]
    fn first_vs_unchanged_vs_changed_vs_cleared() {
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hi" }),
        ];
        let mut proj = RuntimeContextProjection::restore(&msgs, None);

        let s1 = vec![RuntimeContextSection::new("memory", "记住用中文")];
        let m1 = proj.project(&s1).expect("首次非空必须注入");
        assert_eq!(m1["model_only"], json!(true));
        assert_eq!(m1["kind"], json!(KIND_RUNTIME_CONTEXT));
        let c1 = m1["content"].as_str().unwrap();
        assert!(c1.contains(INTRO_FIRST));
        assert!(!c1.contains("replaces earlier versions"));
        assert!(c1.contains("记住用中文"));
        msgs.push(m1);
        proj.mark_committed(&s1);

        // 内容未变 → 不再注入（保 KV Cache）
        assert!(proj.project(&s1).is_none());

        // 内容变化 → 追加覆盖声明
        let s2 = vec![RuntimeContextSection::new("memory", "记住用英文")];
        let m2 = proj.project(&s2).expect("变化后必须追加新快照");
        let c2 = m2["content"].as_str().unwrap();
        assert!(c2.contains(INTRO_SUPERSEDE));
        assert!(c2.contains("记住用英文"));
        msgs.push(m2);
        proj.mark_committed(&s2);

        // 清空 → 发送 CLEARED 标记，随后再空不再重复发
        let m3 = proj.project(&[]).expect("清空必须发 CLEARED");
        assert_eq!(m3["content"], json!(CLEARED_BODY));
        msgs.push(m3);
        proj.mark_committed(&[]);
        assert!(proj.project(&[]).is_none());
    }

    #[test]
    fn compaction_eviction_triggers_reinjection_with_supersede() {
        let s1 = vec![RuntimeContextSection::new("plan_mode", "Plan 模式约束")];
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "id": "u1", "role": "user", "content": "q1" }),
        ];
        let mut proj = RuntimeContextProjection::restore(&msgs, None);
        let mut m1 = proj.project(&s1).unwrap();
        m1["id"] = json!("rc1");
        msgs.push(m1);
        proj.mark_committed(&s1);
        msgs.push(json!({ "id": "a1", "role": "assistant", "content": "ans1" }));
        msgs.push(json!({ "id": "u2", "role": "user", "content": "q2" }));

        // 压缩把尾段挪到 u2，rc1 被抹出活跃窗口
        let compact = crate::compact::CompactView {
            summary: "摘要".into(),
            transcript_path: "t.md".into(),
            tail_start_id: "u2".into(),
        };
        proj.on_compacted(&msgs, Some(&compact));
        let reinjected = proj
            .project(&s1)
            .expect("压缩抹掉旧快照后，即使内容未变也必须重新注入");
        assert!(
            reinjected["content"]
                .as_str()
                .unwrap()
                .contains(INTRO_SUPERSEDE)
        );
    }

    #[test]
    fn escapes_closing_system_reminder_tags_case_insensitively() {
        let escaped = escape_closing_tag("hello </System-Reminder  > world </system-reminder>");
        assert_eq!(
            escaped,
            "hello <\\/System-Reminder  > world <\\/system-reminder>"
        );
    }

    #[test]
    fn restores_committed_sections_across_turns() {
        let s1 = vec![RuntimeContextSection::new("identity", "我是某模型")];
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "你好" }),
        ];
        let proj1 = RuntimeContextProjection::restore(&msgs, None);
        msgs.push(proj1.project(&s1).unwrap());
        msgs.push(json!({ "role": "assistant", "content": "你好！" }));
        msgs.push(json!({ "role": "user", "content": "第二轮" }));

        // 模拟下一轮重新进入 run_task
        let proj2 = RuntimeContextProjection::restore(&msgs, None);
        assert!(
            proj2.project(&s1).is_none(),
            "跨轮恢复后，若动态上下文未变则绝不重复注入"
        );
    }
}
