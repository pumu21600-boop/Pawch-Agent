//! index 工具：合并原 `search`（ripgrep/正则内容搜索）与 `code_index`（SQLite FTS5 + 符号/文件索引）。
//!
//! - `action="grep"`（缺省）：按正则/关键字搜索文件内容，支持上下文行范围与 glob 过滤；
//! - `action="files"`：按路径/后缀/语言找文件；
//! - `action="symbols"`：按名称查函数/结构体/类/接口定义与行号；
//! - `action="fts"`：SQLite FTS5 相关性全文检索；
//! - `action="stats"` / `action="sync"`：索引概览与增量/全量同步。

use std::path::PathBuf;

use serde_json::{Value, json};

pub(crate) async fn run(
    ws: PathBuf,
    args: &str,
    max_chars: usize,
    unconfined: bool,
) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let raw_action = v
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();

    let has_grep_opts = v.get("context_lines").is_some()
        || v.get("before_lines").is_some()
        || v.get("after_lines").is_some()
        || v.get("glob").is_some()
        || v.get("max_matches").is_some();

    let action = if raw_action.is_empty() {
        "grep"
    } else if raw_action == "search" {
        if has_grep_opts { "grep" } else { "fts" }
    } else {
        raw_action.as_str()
    };

    match action {
        "grep" => super::search::search(&ws, args, max_chars, unconfined),
        "stats" | "files" | "symbols" | "fts" | "sync" => {
            let mut forwarded = v.clone();
            if let Some(obj) = forwarded.as_object_mut() {
                obj.insert(
                    "action".to_string(),
                    json!(if action == "fts" { "search" } else { action }),
                );
            }
            super::code_index::run(ws, &forwarded.to_string(), max_chars).await
        }
        other => Err(format!(
            "index 缺少合法 action（支持 grep / files / symbols / fts / stats / sync），收到 {other:?}"
        )),
    }
}
