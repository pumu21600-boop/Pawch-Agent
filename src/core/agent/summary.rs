use super::*;

/// 快照用：去掉 system 头。多模态内容按「界面回显 + 请求可重建」两条原则归一：
/// - tool 消息里的截图：内容压成文字（base64 不落盘，一张 1080p PNG 上百 KB），
///   但保留 `tool_images` 稳定引用——下一轮按窗口重放同一份字节（2026-11-30 P1）。
/// - 带附件元数据的 user 消息：水合成的图片块不落盘，只留用户原文（附件路径在
///   `attachments` 里，重建请求时照样能内联）。会话文件永远存完整历史。
pub(crate) fn snapshot_msgs(msgs: &[Value]) -> Vec<Value> {
    msgs.iter().skip(1).map(normalize_for_snapshot).collect()
}

fn text_parts(m: &Value) -> String {
    m["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn normalize_for_snapshot(m: &Value) -> Value {
    let role = m.get("role").and_then(Value::as_str).unwrap_or("");
    let is_array = m.get("content").is_some_and(Value::is_array);
    if !is_array {
        return m.clone();
    }
    match role {
        "tool" => {
            let mut out = json!({
                "role": "tool",
                "tool_call_id": m.get("tool_call_id").cloned().unwrap_or(json!("")),
                "content": text_parts(m),
            });
            // 保留 id：轮中压缩以最后一条消息 id 为 after_id，丢了会被 ensure_ids 重派导致 apply_compaction 失配
            if let Some(id) = m.get("id") {
                out["id"] = id.clone();
            }
            // 稳定引用随消息落盘：下一轮请求期重放要找得到文件
            if let Some(imgs) = m.get(TOOL_IMAGES) {
                out[TOOL_IMAGES] = imgs.clone();
            }
            out
        }
        // 用户消息里的图片块是请求期水合/附件流水线挂上去的：落盘只留用户原文
        "user" if m.get("attachments").is_some() => {
            let mut out = m.clone();
            out["content"] = json!(text_parts(m));
            out
        }
        _ => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_keeps_tool_image_out_but_text_in() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "截图看看" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [
                { "id": "c1", "type": "function", "function": { "name": "computer", "arguments": "{}" } }
            ] }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": [
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } },
                { "type": "text", "text": "屏幕上有一个按钮" }
            ] }),
        ];
        let snap = snapshot_msgs(&msgs);
        assert_eq!(snap.len(), 3, "system 头剥掉");
        let tool = snap.last().unwrap();
        assert_eq!(
            tool["content"],
            json!("屏幕上有一个按钮"),
            "工具结果只留 text"
        );
        assert!(tool.get("tool_images").is_none(), "没有引用就不留空字段");
    }

    /// 有稳定引用的截图：base64 不落盘，但引用要原样带进会话文件——下一轮靠它重放。
    #[test]
    fn snapshot_keeps_tool_image_reference() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": [
                { "type": "text", "text": "已截图" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
            ], "tool_images": [{ "path": ".attachments/tool-c1-abc.png", "mime": "image/png" }] }),
        ];
        let snap = snapshot_msgs(&msgs);
        let tool = &snap[0];
        assert_eq!(tool["content"], json!("已截图"));
        assert_eq!(
            tool["tool_images"],
            json!([{ "path": ".attachments/tool-c1-abc.png", "mime": "image/png" }]),
            "引用必须随消息落盘"
        );
    }

    /// 用户消息里水合出来的图片块不落盘（否则会话文件被 base64 撑爆），
    /// 只留原文；附件元数据原样保留，下一轮还能重建。
    #[test]
    fn snapshot_strips_hydrated_user_images_keeps_attachments() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": [
                { "type": "text", "text": "看图" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
            ], "attachments": [{ "name": "cat.png", "mime": "image/png", "size": 4, "path": ".attachments/cat.png" }] }),
        ];
        let snap = snapshot_msgs(&msgs);
        assert_eq!(snap[0]["content"], json!("看图"));
        assert_eq!(
            snap[0]["attachments"][0]["path"],
            json!(".attachments/cat.png")
        );
    }

    #[test]
    fn snapshot_preserves_tool_message_id() {
        let msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({
                "role": "tool",
                "id": "tool-msg-123",
                "tool_call_id": "c1",
                "content": [
                    { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } },
                    { "type": "text", "text": "截图已保存" },
                ],
            }),
        ];
        let snap = snapshot_msgs(&msgs);
        assert_eq!(snap[0]["id"], json!("tool-msg-123"));
        assert_eq!(snap[0]["content"], json!("截图已保存"));
    }
}
