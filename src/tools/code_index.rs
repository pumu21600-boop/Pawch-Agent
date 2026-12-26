//! code_index 工具：基于 `<workspace>/.agent/index.db`（SQLite + FTS5 + 轻量多语言符号表）
//! 的大仓库快速索引与定位（全只读，自动按 mtime/size 增量同步）。

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::Value;

use crate::db::code_index as idx;

pub(crate) async fn run(ws: PathBuf, args: &str, max_chars: usize) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let action = v
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let query = v
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ext = v.get("ext").and_then(Value::as_str).map(str::to_string);
    let lang = v.get("lang").and_then(Value::as_str).map(str::to_string);
    let kind = v.get("kind").and_then(Value::as_str).map(str::to_string);
    let path = v.get("path").and_then(Value::as_str).map(str::to_string);
    let limit = v.get("limit").and_then(Value::as_u64).unwrap_or(30) as usize;
    let force = v.get("force").and_then(Value::as_bool).unwrap_or(false);

    tokio::task::spawn_blocking(move || {
        let out = match action.as_str() {
            "stats" | "sync" => {
                let force_flag = action == "sync" && force;
                let ov = idx::overview(&ws, force_flag).map_err(|e| format!("索引同步失败: {e}"))?;
                let mut s = String::new();
                let _ = writeln!(
                    s,
                    "工作区代码索引：{total} 个文件（已全文/符号索引 {indexed} 个），{syms} 个符号，耗时 {ms} ms（方式：{mode}，库大小 {kb:.1} KB）",
                    total = ov.total_files,
                    indexed = ov.indexed_files,
                    syms = ov.symbols_count,
                    ms = ov.sync.elapsed_ms,
                    mode = if ov.sync.used_git { "git ls-files" } else { "目录遍历" },
                    kb = ov.db_bytes as f64 / 1024.0,
                );
                let _ = writeln!(
                    s,
                    "本次同步：新增/更新 {}，删除 {}，未变更 {}",
                    ov.sync.added_or_updated, ov.sync.removed, ov.sync.unchanged
                );
                if !ov.languages.is_empty() {
                    let langs: Vec<String> = ov
                        .languages
                        .iter()
                        .map(|(l, n)| format!("{l}({n})"))
                        .collect();
                    let _ = writeln!(s, "主要语言：{}", langs.join("、"));
                }
                s
            }
            "files" => {
                let hits = idx::search_files(&ws, &query, ext.as_deref(), lang.as_deref(), limit)
                    .map_err(|e| format!("文件检索失败: {e}"))?;
                if hits.is_empty() {
                    return Ok("（无匹配文件）".to_string());
                }
                let mut s = format!("共命中 {} 个文件：\n", hits.len());
                for h in hits {
                    let lang_tag = if h.lang.is_empty() { "-" } else { &h.lang };
                    let _ = writeln!(s, "- {}  [{} · {} 行 · {} B]", h.rel_path, lang_tag, h.lines, h.size);
                }
                s
            }
            "symbols" => {
                if query.trim().is_empty() {
                    return Err("symbols 动作缺少 query 参数（符号名关键字）".to_string());
                }
                let hits = idx::search_symbols(&ws, &query, kind.as_deref(), path.as_deref(), limit)
                    .map_err(|e| format!("符号检索失败: {e}"))?;
                if hits.is_empty() {
                    return Ok("（无匹配符号）".to_string());
                }
                let mut s = format!("共命中 {} 个符号：\n", hits.len());
                for h in hits {
                    let _ = writeln!(s, "- {}:{} [{}] {} — {}", h.rel_path, h.line, h.kind, h.name, h.signature);
                }
                s
            }
            "search" => {
                if query.trim().is_empty() {
                    return Err("search 动作缺少 query 参数（检索词）".to_string());
                }
                let hits = idx::search_text(&ws, &query, path.as_deref(), limit)
                    .map_err(|e| format!("全文检索失败: {e}"))?;
                if hits.is_empty() {
                    return Ok("（无匹配内容）".to_string());
                }
                let mut s = format!("FTS5 命中 {} 个文件（按相关度排序）：\n", hits.len());
                for h in hits {
                    let snip = h.snippet.replace(['\r', '\n'], " ");
                    let _ = writeln!(s, "- {}:{} (共 {} 行): {}", h.rel_path, h.line, h.lines, snip.trim());
                }
                s
            }
            _ => {
                return Err(
                    "code_index 缺少合法 action（支持 stats / files / symbols / search / sync）".to_string(),
                );
            }
        };
        Ok(super::cap_named("code_index", out.trim_end(), max_chars))
    })
    .await
    .map_err(|e| format!("索引任务执行失败: {e}"))?
}
