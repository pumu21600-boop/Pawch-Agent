//! 上下文窗口溢出（400 ContextOverflow）错误识别。
//!
//! 旧的两级盲目折叠自救已移除；命中 400 超限时统一转交轮中摘要压缩。

/// 判断网关错误文本是否属于上下文窗口溢出（400 / context_length_exceeded 等）。
pub(crate) fn is_context_overflow_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("context_length_exceeded")
        || lower.contains("maximum context length")
        || lower.contains("prompt is too long")
        || lower.contains("too many tokens")
        || lower.contains("token limit exceeded")
        || lower.contains("input is too long")
        || lower.contains("request_too_large")
        || lower.contains("payload size exceeds")
    {
        return true;
    }
    if (lower.contains("context window") || lower.contains("input length"))
        && (lower.contains("exceed")
            || lower.contains("limit")
            || lower.contains("too large")
            || lower.contains("too long"))
    {
        return true;
    }
    if lower.contains("exceeds the maximum") && lower.contains("token") {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_overflow_messages() {
        assert!(is_context_overflow_error(
            r#"HTTP 400: {"error":{"code":"context_length_exceeded","message":"This model's maximum context length is 128000 tokens."}}"#
        ));
        assert!(is_context_overflow_error(
            "prompt is too long: 210000 tokens > 200000 maximum"
        ));
        assert!(is_context_overflow_error(
            "Input length exceeds the maximum context window"
        ));
        assert!(!is_context_overflow_error(
            "HTTP 401: Incorrect API key provided"
        ));
        assert!(!is_context_overflow_error("HTTP 429: Rate limit reached"));
        assert!(!is_context_overflow_error(
            r#"{"error":{"message":"max_tokens exceeds the limit of 65536"}}"#
        ));
    }
}
