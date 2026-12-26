//! Alma 式确定性 4 协议 `mockllm` 黑盒契约测试：
//!
//! 在本机 `127.0.0.1:0` 起真实异步 HTTP/SSE 桩服务，经 `Gateway::stream_chat` + `reqwest`
//! 完整走通 4 种协议的请求组装、字段净化（剥离 `model_only`/`runtime_sections`/`recovery_code`）、
//! SSE 流式解析（正文 / 思考 / 分片工具调用 / 用量）、错误处理与思考参数自适应降级。
//! 全程离线、零 API 费用、毫秒级确定性执行。

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use serde_json::{Value, json};

use super::*;

#[derive(Debug, Clone)]
struct RecordedRequest {
    path: String,
    query: Option<String>,
    headers: HashMap<String, String>,
    body: Value,
}

#[derive(Debug, Clone)]
struct ScriptedResponse {
    status: StatusCode,
    content_type: &'static str,
    body: String,
}

impl ScriptedResponse {
    fn sse(body: impl Into<String>) -> Self {
        Self {
            status: StatusCode::OK,
            content_type: "text/event-stream",
            body: body.into(),
        }
    }

    fn json_err(status: StatusCode, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: body.to_string(),
        }
    }
}

#[derive(Clone)]
struct MockState {
    recorded: Arc<Mutex<Vec<RecordedRequest>>>,
    queue: Arc<Mutex<VecDeque<ScriptedResponse>>>,
}

struct MockLlmServer {
    base_url: String,
    recorded: Arc<Mutex<Vec<RecordedRequest>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockLlmServer {
    async fn start(responses: Vec<ScriptedResponse>) -> Self {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let state = MockState {
            recorded: recorded.clone(),
            queue: Arc::new(Mutex::new(VecDeque::from(responses))),
        };
        let app = Router::new().fallback(any(mock_handler)).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            recorded,
            handle,
        }
    }

    fn take_requests(&self) -> Vec<RecordedRequest> {
        self.recorded.lock().unwrap().clone()
    }
}

impl Drop for MockLlmServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn mock_handler(
    State(state): State<MockState>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut hdrs = HashMap::new();
    for (k, v) in &headers {
        if let Ok(s) = v.to_str() {
            hdrs.insert(k.as_str().to_ascii_lowercase(), s.to_string());
        }
    }
    let parsed_body = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    state.recorded.lock().unwrap().push(RecordedRequest {
        path: uri.path().to_string(),
        query: uri.query().map(ToString::to_string),
        headers: hdrs,
        body: parsed_body,
    });

    let next = state.queue.lock().unwrap().pop_front().unwrap_or_else(|| {
        ScriptedResponse::json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "error": { "message": "mockllm queue exhausted" } }),
        )
    });

    (
        next.status,
        [(axum::http::header::CONTENT_TYPE, next.content_type)],
        next.body,
    )
        .into_response()
}

/// 构造包含多轮工具调用与内部 `model_only` / `runtime_sections` / `recovery_code` 元数据的标准测试消息流。
fn sample_messages() -> Value {
    json!([
        { "role": "system", "content": "You are Pawch test assistant." },
        { "role": "user", "content": "查看 Cargo.toml 版本" },
        {
            "role": "user",
            "content": "<system-reminder>\n## Active Goal Anchor\nObjective: 验证四协议契约\n</system-reminder>",
            "model_only": true,
            "kind": "runtime_context",
            "runtime_sections": [{ "name": "goal", "text": "Objective: 验证四协议契约" }]
        },
        {
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "call_prev_1",
                "type": "function",
                "function": {
                    "name": "read_file",
                    "arguments": "{\"path\":\"Cargo.toml\"}"
                }
            }]
        },
        {
            "role": "tool",
            "tool_call_id": "call_prev_1",
            "name": "read_file",
            "content": "version = \"2.7.1\"",
            "recovery_code": "OK_TEST_INTERNAL_FIELD"
        },
        { "role": "user", "content": "请总结并顺便调用 goal 更新进度" }
    ])
}

fn sample_tools() -> Value {
    json!([{
        "type": "function",
        "function": {
            "name": "goal",
            "description": "Update goal anchor",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string" },
                    "notes": { "type": "string" }
                },
                "required": ["action"]
            }
        }
    }])
}

/// 递归断言发往上游的整棵 JSON 请求体绝不包含 Pawch 内部持久化元数据键。
fn assert_no_internal_fields(v: &Value, ctx: &str) {
    match v {
        Value::Object(map) => {
            for forbidden in ["model_only", "runtime_sections", "recovery_code"] {
                assert!(
                    !map.contains_key(forbidden),
                    "{ctx}: 上游请求体泄露内部字段 `{forbidden}`: {v}"
                );
            }
            for child in map.values() {
                assert_no_internal_fields(child, ctx);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                assert_no_internal_fields(child, ctx);
            }
        }
        _ => {}
    }
}

fn init_test_logger() {
    static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        let dir = std::env::temp_dir().join("agent-mockllm-logs");
        let _ = crate::observability::init(
            &dir,
            "mockllm.jsonl",
            format!("mockllm-{}", uuid::Uuid::new_v4()),
        );
    });
}

#[tokio::test]
async fn mockllm_openai_completions_contract() {
    init_test_logger();
    let sse = [
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"先核对版本"},"finish_reason":null}]}"#,
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"当前版本是 "},"finish_reason":null}]}"#,
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"2.7.1。"},"finish_reason":null}]}"#,
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_oai_1","type":"function","function":{"name":"goal","arguments":"{\"action\":"}}]},"finish_reason":null}]}"#,
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"update\",\"notes\":\"done\"}"}}]},"finish_reason":null}]}"#,
        r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":120,"completion_tokens":45,"prompt_tokens_details":{"cached_tokens":80}}}"#,
        "data: [DONE]",
    ]
    .join("\n\n")
        + "\n\n";

    let server = MockLlmServer::start(vec![ScriptedResponse::sse(sse)]).await;
    let gw = Arc::new(Gateway::new());
    let params = ChatParams {
        protocol: Some(Protocol::OpenAiCompletions),
        ..Default::default()
    };
    let ch = Channel::new(
        &format!("{}/v1", server.base_url),
        "gpt-4.1",
        "sk-oai",
        params,
    );
    let cancel = CancelFlag::new();
    let chunks = Mutex::new(Vec::<Value>::new());

    let out = gw
        .stream_chat(
            &UsageCtx::main("mock-oai"),
            &ch,
            &sample_messages(),
            Some(&sample_tools()),
            &cancel,
            None,
            |c| chunks.lock().unwrap().push(c.clone()),
        )
        .await
        .expect("OpenAI Chat Completions 契约流式应成功");

    let ChatOutcome::Done(turn) = out else {
        panic!("应返回 ChatOutcome::Done");
    };
    assert_eq!(turn.content, "当前版本是 2.7.1。");
    assert_eq!(turn.reasoning, "先核对版本");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "call_oai_1");
    assert_eq!(turn.tool_calls[0].name, "goal");
    assert_eq!(
        serde_json::from_str::<Value>(&turn.tool_calls[0].arguments).unwrap(),
        json!({"action": "update", "notes": "done"})
    );
    assert_eq!(turn.prompt_tokens, Some(120));
    assert_eq!(turn.completion_tokens, Some(45));
    assert_eq!(turn.cached_tokens, Some(80));
    assert!(!chunks.lock().unwrap().is_empty());

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    assert_eq!(
        reqs[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-oai")
    );
    assert_no_internal_fields(&reqs[0].body, "openai_completions");
}

#[tokio::test]
async fn mockllm_openai_responses_contract() {
    init_test_logger();
    let sse = [
        "event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"检查 Responses\"}",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"当前版本是 \"}",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"2.7.1。\"}",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"call_id\":\"call_resp_1\",\"name\":\"goal\",\"arguments\":\"\"}}",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"{\\\"action\\\":\\\"update\\\",\\\"notes\\\":\\\"resp\\\"}\"}",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":210,\"output_tokens\":55,\"input_tokens_details\":{\"cached_tokens\":100}}}}",
    ]
    .join("\n\n")
        + "\n\n";

    let server = MockLlmServer::start(vec![ScriptedResponse::sse(sse)]).await;
    let gw = Arc::new(Gateway::new());
    let params = ChatParams {
        protocol: Some(Protocol::OpenAiResponses),
        ..Default::default()
    };
    let ch = Channel::new(
        &format!("{}/v1", server.base_url),
        "gpt-5.2",
        "sk-resp",
        params,
    );
    let cancel = CancelFlag::new();

    let out = gw
        .stream_chat(
            &UsageCtx::main("mock-resp"),
            &ch,
            &sample_messages(),
            Some(&sample_tools()),
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("OpenAI Responses 契约流式应成功");

    let ChatOutcome::Done(turn) = out else {
        panic!("应返回 ChatOutcome::Done");
    };
    assert_eq!(turn.content, "当前版本是 2.7.1。");
    assert_eq!(turn.reasoning, "检查 Responses");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "call_resp_1");
    assert_eq!(turn.tool_calls[0].name, "goal");
    assert_eq!(
        serde_json::from_str::<Value>(&turn.tool_calls[0].arguments).unwrap(),
        json!({"action": "update", "notes": "resp"})
    );
    assert_eq!(turn.prompt_tokens, Some(210));
    assert_eq!(turn.completion_tokens, Some(55));
    assert_eq!(turn.cached_tokens, Some(100));

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/v1/responses");
    assert_eq!(
        reqs[0].body["instructions"].as_str(),
        Some("You are Pawch test assistant.")
    );
    let input = reqs[0].body["input"].as_array().expect("input 须为数组");
    assert!(
        input.iter().any(|it| it["type"] == "function_call"),
        "Responses 协议须把历史工具调用转成 function_call"
    );
    assert!(
        input.iter().any(|it| it["type"] == "function_call_output"),
        "Responses 协议须把历史工具结果转成 function_call_output"
    );
    assert_no_internal_fields(&reqs[0].body, "openai_responses");
}

#[tokio::test]
async fn mockllm_anthropic_messages_contract() {
    init_test_logger();
    let sse = [
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":40,\"cache_creation_input_tokens\":20}}}",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"核对 Anthropic\"}}",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_abc\"}}",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"当前版本是 2.7.1。\"}}",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"goal\",\"input\":{}}}",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"action\\\":\\\"update\\\",\\\"notes\\\":\\\"anth\\\"}\"}}",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":60}}",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}",
    ]
    .join("\n\n")
        + "\n\n";

    let server = MockLlmServer::start(vec![ScriptedResponse::sse(sse)]).await;
    let gw = Arc::new(Gateway::new());
    let params = ChatParams {
        protocol: Some(Protocol::AnthropicMessages),
        ..Default::default()
    };
    let ch = Channel::new(
        &format!("{}/v1", server.base_url),
        "claude-sonnet-4-6",
        "sk-ant",
        params,
    );
    let cancel = CancelFlag::new();

    let out = gw
        .stream_chat(
            &UsageCtx::main("mock-ant"),
            &ch,
            &sample_messages(),
            Some(&sample_tools()),
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("Anthropic Messages 契约流式应成功");

    let ChatOutcome::Done(turn) = out else {
        panic!("应返回 ChatOutcome::Done");
    };
    assert_eq!(turn.content, "当前版本是 2.7.1。");
    assert_eq!(turn.reasoning, "核对 Anthropic");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "toolu_1");
    assert_eq!(turn.tool_calls[0].name, "goal");
    assert_eq!(
        serde_json::from_str::<Value>(&turn.tool_calls[0].arguments).unwrap(),
        json!({"action": "update", "notes": "anth"})
    );
    // Anthropic prompt_tokens = input_tokens + cache_read + cache_creation = 100 + 40 + 20 = 160
    assert_eq!(turn.prompt_tokens, Some(160));
    assert_eq!(turn.completion_tokens, Some(60));
    assert_eq!(turn.cached_tokens, Some(40));
    assert_eq!(turn.cache_creation_tokens, Some(20));

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/v1/messages");
    assert_eq!(
        reqs[0].headers.get("x-api-key").map(String::as_str),
        Some("sk-ant")
    );
    assert!(reqs[0].headers.contains_key("anthropic-version"));
    assert!(
        reqs[0].body.get("system").is_some(),
        "system 必须独立顶层发送"
    );
    assert_no_internal_fields(&reqs[0].body, "anthropic_messages");
}

#[tokio::test]
async fn mockllm_google_gemini_contract() {
    init_test_logger();
    let sse = [
        r#"data: {"candidates":[{"content":{"role":"model","parts":[{"text":"思考 Gemini","thought":true},{"text":"当前版本是 2.7.1。"}]}}]}"#,
        r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"goal","args":{"action":"update","notes":"gem"}},"thoughtSignature":"gem_sig_42"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":180,"candidatesTokenCount":35,"thoughtsTokenCount":15,"cachedContentTokenCount":50}}"#,
    ]
    .join("\n\n")
        + "\n\n";

    let server = MockLlmServer::start(vec![ScriptedResponse::sse(sse)]).await;
    let gw = Arc::new(Gateway::new());
    let params = ChatParams {
        protocol: Some(Protocol::GoogleGemini),
        ..Default::default()
    };
    let ch = Channel::new(
        &server.base_url,
        "gemini-2.5-flash",
        "AIza-mock-key",
        params,
    );
    let cancel = CancelFlag::new();

    let out = gw
        .stream_chat(
            &UsageCtx::main("mock-gem"),
            &ch,
            &sample_messages(),
            Some(&sample_tools()),
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("Google Gemini 契约流式应成功");

    let ChatOutcome::Done(turn) = out else {
        panic!("应返回 ChatOutcome::Done");
    };
    assert_eq!(turn.content, "当前版本是 2.7.1。");
    assert_eq!(turn.reasoning, "思考 Gemini");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].name, "goal");
    assert_eq!(
        turn.tool_calls[0].thought_signature.as_deref(),
        Some("gem_sig_42")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&turn.tool_calls[0].arguments).unwrap(),
        json!({"action": "update", "notes": "gem"})
    );
    assert_eq!(turn.prompt_tokens, Some(180));
    assert_eq!(turn.cached_tokens, Some(50));

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        reqs[0].path,
        "/v1beta/models/gemini-2.5-flash:streamGenerateContent"
    );
    assert_eq!(reqs[0].query.as_deref(), Some("alt=sse"));
    assert_eq!(
        reqs[0].headers.get("x-goog-api-key").map(String::as_str),
        Some("AIza-mock-key")
    );
    assert!(reqs[0].body.get("systemInstruction").is_some());
    // 严格交替契约：sample_messages 里有相邻的 user + model_only user，Gemini 适配层必须合并，不得出现连续同 role
    let contents = reqs[0].body["contents"]
        .as_array()
        .expect("contents 须为数组");
    for w in contents.windows(2) {
        assert_ne!(
            w[0]["role"], w[1]["role"],
            "Gemini contents 不允许连续出现相同 role: {:?}",
            contents
        );
    }
    assert_no_internal_fields(&reqs[0].body, "google_gemini");
}

#[tokio::test]
async fn mockllm_http_errors_and_thinking_param_auto_downgrade() {
    init_test_logger();
    // 场景 1：4 协议 401 错误均应快速返回 Err 且不悬挂
    for (proto, model) in [
        (Protocol::OpenAiCompletions, "gpt-4.1"),
        (Protocol::OpenAiResponses, "gpt-5.2"),
        (Protocol::AnthropicMessages, "claude-sonnet-4-6"),
        (Protocol::GoogleGemini, "gemini-2.5-flash"),
    ] {
        let server = MockLlmServer::start(vec![ScriptedResponse::json_err(
            StatusCode::UNAUTHORIZED,
            json!({ "error": { "message": "invalid api key" } }),
        )])
        .await;
        let gw = Arc::new(Gateway::new());
        let params = ChatParams {
            protocol: Some(proto),
            ..Default::default()
        };
        let ch = Channel::new(&format!("{}/v1", server.base_url), model, "sk-bad", params);
        let cancel = CancelFlag::new();
        let err = match gw
            .stream_chat(
                &UsageCtx::main("mock-err"),
                &ch,
                &json!([{"role":"user","content":"hi"}]),
                None,
                &cancel,
                None,
                |_| {},
            )
            .await
        {
            Err(e) => e,
            Ok(_) => panic!("{proto:?} 401 必须返回错误"),
        };
        let msg = format!("{err:#}");
        assert!(
            msg.contains("401") || msg.contains("invalid api key"),
            "{proto:?} 错误应包含 401 或上游文案，实际: {msg}"
        );
    }

    // 场景 2：OpenAI 端点 400 拒收 reasoning_effort → 自动剥离思考参数并重试成功
    let ok_sse = [
        r#"data: {"id":"c2","choices":[{"index":0,"delta":{"content":"降级重试成功"},"finish_reason":"stop"}]}"#,
        "data: [DONE]",
    ]
    .join("\n\n")
        + "\n\n";
    let server = MockLlmServer::start(vec![
        ScriptedResponse::json_err(
            StatusCode::BAD_REQUEST,
            json!({ "error": { "message": "Unknown parameter: 'reasoning_effort'" } }),
        ),
        ScriptedResponse::sse(ok_sse),
    ])
    .await;
    let gw = Arc::new(Gateway::new());
    let params = ChatParams {
        protocol: Some(Protocol::OpenAiCompletions),
        thinking: Some("high".into()),
        ..Default::default()
    };
    let ch = Channel::new(
        &format!("{}/v1", server.base_url),
        "custom-model",
        "sk-ok",
        params,
    );
    let cancel = CancelFlag::new();
    let out = gw
        .stream_chat(
            &UsageCtx::main("mock-downgrade"),
            &ch,
            &json!([{"role":"user","content":"hi"}]),
            None,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("400 拒收思考参数后应自动剥参重试并成功");
    let ChatOutcome::Done(turn) = out else {
        panic!("应返回 Done");
    };
    assert_eq!(turn.content, "降级重试成功");

    let reqs = server.take_requests();
    assert_eq!(reqs.len(), 2, "应发生 1 次原请求 + 1 次剥参重试");
    let has_thinking = |b: &Value| {
        b.get("reasoning_effort").is_some()
            || b.get("thinking").is_some()
            || b.get("enable_thinking").is_some()
            || b.get("chat_template_kwargs").is_some()
            || b.get("reasoning").is_some()
    };
    assert!(
        has_thinking(&reqs[0].body),
        "首次请求应携带思考参数，实际 body={}",
        reqs[0].body
    );
    assert!(
        !has_thinking(&reqs[1].body),
        "降级重试请求必须剥离思考参数，实际 body={}",
        reqs[1].body
    );
}
