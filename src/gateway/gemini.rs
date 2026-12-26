//! Google Gemini 原生协议适配器（generateContent / streamGenerateContent?alt=sse）。

use std::collections::HashMap;

use serde_json::{Value, json};

use super::ChatParams;
use super::compat::Compat;

fn versioned_base(base_url: &str) -> String {
    let b = base_url.trim().trim_end_matches('/');
    let has_ver = url::Url::parse(b)
        .map(|u| {
            let p = u.path().trim_end_matches('/');
            p.ends_with("/v1beta")
                || p.ends_with("/v1")
                || p.contains("/v1beta/")
                || p.contains("/v1/")
        })
        .unwrap_or(false);
    if has_ver {
        b.to_string()
    } else {
        format!("{b}/v1beta")
    }
}

pub fn endpoint_url(base_url: &str, model: &str, stream: bool, auto_suffix: bool) -> String {
    let b = base_url.trim().trim_end_matches('/');
    if !auto_suffix && (b.contains(":generateContent") || b.contains(":streamGenerateContent")) {
        if stream && !b.contains("alt=sse") {
            let sep = if b.contains('?') { '&' } else { '?' };
            return format!("{b}{sep}alt=sse");
        }
        return b.to_string();
    }
    let clean_model = model.trim().trim_start_matches("models/");
    let vb = versioned_base(b);
    let action = if stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    format!("{vb}/models/{clean_model}:{action}")
}

pub fn models_url(base_url: &str) -> String {
    format!("{}/models", versioned_base(base_url))
}

fn parse_data_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("image/png").trim();
    if !meta.contains(";base64") || data.is_empty() {
        return None;
    }
    Some((mime.to_string(), data.to_string()))
}

fn sanitize_schema(v: &Value) -> Value {
    let Some(obj) = v.as_object() else {
        return v.clone();
    };
    let mut out = serde_json::Map::new();
    let mut nullable = obj
        .get("nullable")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    for (k, val) in obj {
        match k.as_str() {
            "additionalProperties"
            | "$schema"
            | "strict"
            | "$id"
            | "$defs"
            | "definitions"
            | "default" => continue,
            "type" => {
                if let Some(arr) = val.as_array() {
                    let non_null: Vec<&str> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|s| *s != "null")
                        .collect();
                    if arr.iter().any(|x| x.as_str() == Some("null")) {
                        nullable = true;
                    }
                    if let Some(&first) = non_null.first() {
                        out.insert("type".into(), Value::String(first.to_string()));
                    }
                } else {
                    out.insert("type".into(), val.clone());
                }
            }
            "properties" => {
                if let Some(props) = val.as_object() {
                    let mut cleaned = serde_json::Map::new();
                    for (pk, pv) in props {
                        cleaned.insert(pk.clone(), sanitize_schema(pv));
                    }
                    out.insert("properties".into(), Value::Object(cleaned));
                }
            }
            "items" => {
                out.insert("items".into(), sanitize_schema(val));
            }
            "anyOf" | "oneOf" | "allOf" => {
                if let Some(arr) = val.as_array() {
                    out.insert(
                        k.clone(),
                        Value::Array(arr.iter().map(sanitize_schema).collect()),
                    );
                }
            }
            _ => {
                out.insert(k.clone(), val.clone());
            }
        }
    }
    if nullable {
        out.insert("nullable".into(), Value::Bool(true));
    }
    Value::Object(out)
}

fn user_parts(content: &Value) -> Vec<Value> {
    if let Some(s) = content.as_str() {
        return if s.is_empty() {
            Vec::new()
        } else {
            vec![json!({ "text": s })]
        };
    }
    let Some(arr) = content.as_array() else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    for item in arr {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = item.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    parts.push(json!({ "text": t }));
                }
            }
            Some("image_url") => {
                if let Some(u) = item
                    .get("image_url")
                    .and_then(|v| v.get("url"))
                    .and_then(Value::as_str)
                    && let Some((mime, data)) = parse_data_url(u)
                {
                    parts.push(json!({
                        "inlineData": { "mimeType": mime, "data": data }
                    }));
                }
            }
            _ => {}
        }
    }
    parts
}

pub fn build_request(
    messages: &Value,
    tools: Option<&Value>,
    params: &ChatParams,
    _compat: &Compat,
) -> Value {
    let mut sys_parts: Vec<Value> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();

    if let Some(arr) = messages.as_array() {
        for m in arr {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("");
            match role {
                "system" => {
                    if let Some(s) = m.get("content").and_then(Value::as_str)
                        && !s.trim().is_empty()
                    {
                        sys_parts.push(json!({ "text": s }));
                    }
                }
                "user" => {
                    let parts = user_parts(&m["content"]);
                    if !parts.is_empty() {
                        // 相邻 user 消息合并到同一个 user turn（如压缩摘要/运行时上下文/提醒紧跟用户或工具结果），
                        // 符合 Gemini 严格的 user/model 交替约定。
                        if let Some(last) = contents.last_mut()
                            && last.get("role").and_then(Value::as_str) == Some("user")
                            && let Some(arr) = last.get_mut("parts").and_then(Value::as_array_mut)
                        {
                            arr.extend(parts);
                        } else {
                            contents.push(json!({ "role": "user", "parts": parts }));
                        }
                    }
                }
                "assistant" => {
                    let mut parts = Vec::new();
                    if let Some(s) = m.get("content").and_then(Value::as_str)
                        && !s.is_empty()
                    {
                        parts.push(json!({ "text": s }));
                    }
                    if let Some(tcs) = m.get("tool_calls").and_then(Value::as_array) {
                        for tc in tcs {
                            let id = tc.get("id").and_then(Value::as_str).unwrap_or("");
                            let name = tc
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if !id.is_empty() && !name.is_empty() {
                                call_names.insert(id.to_string(), name.to_string());
                            }
                            let args_str = tc
                                .get("function")
                                .and_then(|f| f.get("arguments"))
                                .and_then(Value::as_str)
                                .unwrap_or("{}");
                            let args_val: Value =
                                serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                            if !name.is_empty() {
                                let mut part = json!({
                                    "functionCall": { "name": name, "args": args_val }
                                });
                                if let Some(sig) = tc
                                    .get("thought_signature")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    part["thoughtSignature"] = json!(sig);
                                }
                                parts.push(part);
                            }
                        }
                    }
                    if !parts.is_empty() {
                        contents.push(json!({ "role": "model", "parts": parts }));
                    }
                }
                "tool" => {
                    let call_id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                    let name = call_names
                        .get(call_id)
                        .cloned()
                        .unwrap_or_else(|| "tool".to_string());
                    let result_val = m
                        .get("content")
                        .cloned()
                        .unwrap_or(Value::String(String::new()));
                    let part = json!({
                        "functionResponse": {
                            "name": name,
                            "response": { "result": result_val }
                        }
                    });
                    // 连续 tool 结果合并到同一个 user turn 的 parts，符合 Gemini turn 约定
                    if let Some(last) = contents.last_mut()
                        && last.get("role").and_then(Value::as_str) == Some("user")
                        && last
                            .get("parts")
                            .and_then(Value::as_array)
                            .is_some_and(|p| p.iter().any(|x| x.get("functionResponse").is_some()))
                        && let Some(arr) = last.get_mut("parts").and_then(Value::as_array_mut)
                    {
                        arr.push(part);
                    } else {
                        contents.push(json!({ "role": "user", "parts": [part] }));
                    }
                }
                _ => {}
            }
        }
    }

    let mut body = json!({ "contents": contents });
    if !sys_parts.is_empty() {
        body["systemInstruction"] = json!({ "parts": sys_parts });
    }
    if let Some(arr) = tools.and_then(Value::as_array) {
        let decls: Vec<Value> = arr
            .iter()
            .filter_map(|t| {
                let f = t.get("function")?;
                let name = f.get("name")?.as_str()?;
                let mut d = json!({
                    "name": name,
                    "description": f.get("description").and_then(Value::as_str).unwrap_or(""),
                });
                if let Some(p) = f.get("parameters") {
                    d["parameters"] = sanitize_schema(p);
                }
                Some(d)
            })
            .collect();
        if !decls.is_empty() {
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }
    }

    let mut gen_cfg = serde_json::Map::new();
    if let Some(max_tok) = params.max_tokens {
        gen_cfg.insert("maxOutputTokens".into(), json!(max_tok));
    }
    if let Some(temp) = params.temperature {
        gen_cfg.insert("temperature".into(), json!(temp));
    }
    if let Some(top_p) = params.top_p {
        gen_cfg.insert("topP".into(), json!(top_p));
    }
    if let Some(ref th) = params.thinking {
        match th.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "false" => {
                gen_cfg.insert("thinkingConfig".into(), json!({ "thinkingBudget": 0 }));
            }
            "on" | "true" | "medium" => {
                gen_cfg.insert("thinkingConfig".into(), json!({ "includeThoughts": true }));
            }
            "low" | "minimal" => {
                gen_cfg.insert(
                    "thinkingConfig".into(),
                    json!({ "includeThoughts": true, "thinkingBudget": 1024 }),
                );
            }
            "high" | "xhigh" | "max" => {
                gen_cfg.insert(
                    "thinkingConfig".into(),
                    json!({ "includeThoughts": true, "thinkingBudget": 8192 }),
                );
            }
            _ => {}
        }
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
    }
    body
}

pub fn extract_response_text(data: &Value) -> Option<String> {
    let parts = data
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    let mut out = String::new();
    for p in parts {
        if p.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            out.push_str(t);
        }
    }
    Some(out)
}

pub struct SseTranslator {
    tool_seq: usize,
    turn_tag: String,
}

impl Default for SseTranslator {
    fn default() -> Self {
        let raw = uuid::Uuid::new_v4().simple().to_string();
        Self {
            tool_seq: 0,
            turn_tag: raw[..8].to_string(),
        }
    }
}

impl SseTranslator {
    pub fn push_chunk(&mut self, ev: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(cand) = ev
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        {
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for p in parts {
                    if p.get("thought").and_then(Value::as_bool) == Some(true) {
                        if let Some(t) = p.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            out.push(json!({
                                "choices": [{ "delta": { "reasoning_content": t } }]
                            }));
                        }
                        continue;
                    }
                    if let Some(t) = p.get("text").and_then(Value::as_str)
                        && !t.is_empty()
                    {
                        out.push(json!({
                            "choices": [{ "delta": { "content": t } }]
                        }));
                    }
                    if let Some(fc) = p.get("functionCall")
                        && let Some(name) = fc.get("name").and_then(Value::as_str)
                    {
                        let idx = self.tool_seq;
                        self.tool_seq += 1;
                        let args = fc
                            .get("args")
                            .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".into()))
                            .unwrap_or_else(|| "{}".into());
                        let mut tc_delta = json!({
                            "index": idx,
                            "id": format!("gemini_tc_{}_{idx}", self.turn_tag),
                            "type": "function",
                            "function": { "name": name, "arguments": args }
                        });
                        if let Some(sig) = p
                            .get("thoughtSignature")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            tc_delta["thought_signature"] = json!(sig);
                        }
                        out.push(json!({
                            "choices": [{
                                "delta": {
                                    "tool_calls": [tc_delta]
                                }
                            }]
                        }));
                    }
                }
            }
            if let Some(reason) = cand.get("finishReason").and_then(Value::as_str) {
                let mapped = match reason {
                    "MAX_TOKENS" => "length",
                    _ => "stop",
                };
                out.push(json!({
                    "choices": [{ "delta": {}, "finish_reason": mapped }]
                }));
            }
        }
        if let Some(u) = ev.get("usageMetadata") {
            let prompt = u
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let candidates = u
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let thoughts = u
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let completion = candidates.saturating_add(thoughts);
            let cached = u.get("cachedContentTokenCount").and_then(Value::as_u64);
            let mut usage = json!({
                "prompt_tokens": prompt,
                "completion_tokens": completion,
            });
            if let Some(c) = cached {
                usage["prompt_tokens_details"] = json!({ "cached_tokens": c });
            }
            out.push(json!({ "usage": usage }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_url_handles_root_versioned_and_override() {
        assert_eq!(
            endpoint_url(
                "https://generativelanguage.googleapis.com",
                "gemini-2.5-flash",
                true,
                true
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            endpoint_url(
                "https://generativelanguage.googleapis.com/v1beta",
                "models/gemini-2.5-pro",
                false,
                true
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent"
        );
    }

    #[test]
    fn translator_emits_text_thought_tool_call_and_usage() {
        let mut tr = SseTranslator::default();
        let ev = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "thinking...", "thought": true },
                        { "text": "hello " },
                        { "functionCall": { "name": "read_file", "args": { "path": "a.txt" } } }
                    ]
                },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 120,
                "candidatesTokenCount": 40,
                "cachedContentTokenCount": 80
            }
        });
        let chunks = tr.push_chunk(&ev);
        assert_eq!(
            chunks[0]["choices"][0]["delta"]["reasoning_content"],
            "thinking..."
        );
        assert_eq!(chunks[1]["choices"][0]["delta"]["content"], "hello ");
        assert_eq!(
            chunks[2]["choices"][0]["delta"]["tool_calls"][0]["function"]["name"],
            "read_file"
        );
        assert_eq!(chunks[3]["choices"][0]["finish_reason"], "stop");
        assert_eq!(chunks[4]["usage"]["prompt_tokens"], 120);
        assert_eq!(
            chunks[4]["usage"]["prompt_tokens_details"]["cached_tokens"],
            80
        );
    }

    #[test]
    fn translator_captures_thought_signature_thoughts_tokens_and_unique_ids() {
        let mut tr1 = SseTranslator::default();
        let mut tr2 = SseTranslator::default();
        let ev1 = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        {
                            "functionCall": { "name": "read_file", "args": { "path": "a.txt" } },
                            "thoughtSignature": "sig-abc-123"
                        }
                    ]
                }
            }],
            "usageMetadata": {
                "promptTokenCount": 100,
                "candidatesTokenCount": 25,
                "thoughtsTokenCount": 75
            }
        });
        let ev2 = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "functionCall": { "name": "write_file", "args": { "path": "b.txt" } } }
                    ]
                }
            }]
        });
        let c1 = tr1.push_chunk(&ev1);
        let c2 = tr2.push_chunk(&ev2);
        let id1 = c1[0]["choices"][0]["delta"]["tool_calls"][0]["id"]
            .as_str()
            .unwrap();
        let id2 = c2[0]["choices"][0]["delta"]["tool_calls"][0]["id"]
            .as_str()
            .unwrap();
        assert_ne!(id1, id2, "不同轮次生成的 tool_call id 不能碰撞");
        assert_eq!(
            c1[0]["choices"][0]["delta"]["tool_calls"][0]["thought_signature"],
            "sig-abc-123"
        );
        assert_eq!(
            c1[1]["usage"]["completion_tokens"], 100,
            "thoughtsTokenCount 应计入 completion_tokens"
        );
    }

    #[test]
    fn build_request_replays_thought_signature_and_sanitizes_tool_schema() {
        let msgs = json!([
            { "role": "user", "content": "读取文件" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "gemini_tc_t1_0",
                    "type": "function",
                    "thought_signature": "sig-replay-xyz",
                    "function": { "name": "read_file", "arguments": "{\"path\":\"Cargo.toml\"}" }
                }]
            },
            { "role": "tool", "tool_call_id": "gemini_tc_t1_0", "content": "ok" }
        ]);
        let tools = json!([{
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "读文件",
                "parameters": {
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "additionalProperties": false,
                    "strict": true,
                    "properties": {
                        "path": { "type": "string", "default": "" },
                        "encoding": { "type": ["string", "null"] },
                        "lines": {
                            "type": "array",
                            "items": { "type": ["integer", "null"], "additionalProperties": false }
                        }
                    },
                    "required": ["path"]
                }
            }
        }]);
        let compat = crate::gateway::compat::resolve(
            None,
            Some("https://generativelanguage.googleapis.com"),
            "gemini-2.5-flash",
            None,
        );
        let body = build_request(&msgs, Some(&tools), &ChatParams::default(), &compat);
        assert_eq!(
            body["contents"][1]["parts"][0]["thoughtSignature"],
            "sig-replay-xyz"
        );
        let schema = &body["tools"][0]["functionDeclarations"][0]["parameters"];
        assert!(schema.get("$schema").is_none());
        assert!(schema.get("additionalProperties").is_none());
        assert!(schema.get("strict").is_none());
        assert!(schema["properties"]["path"].get("default").is_none());
        assert_eq!(schema["properties"]["encoding"]["type"], "string");
        assert_eq!(schema["properties"]["encoding"]["nullable"], true);
        assert_eq!(schema["properties"]["lines"]["items"]["type"], "integer");
        assert_eq!(schema["properties"]["lines"]["items"]["nullable"], true);
        assert!(
            schema["properties"]["lines"]["items"]
                .get("additionalProperties")
                .is_none()
        );
    }
}
