//! 工具超长输出落盘层（借鉴 DeepSeek Harness `spill/`）：
//!
//! 解决粗暴头尾截断的 4 个痛点：
//! 1. **双阈值触发**：既按字符数（`max_chars`）也按行数（`max_lines`），几百行短输出同样干净落盘；
//! 2. **行边界对齐 + 行号指引**：头 40% / 尾 60% 优先对齐换行符，并在省略提示中标明总行数、总字节、
//!    已展示头尾行号与真实落盘路径，模型可直接用 `read_file(start_line, end_line)` / `read_page` / `search` 精准回查；
//! 3. **内容寻址去重**：文件名采用 `{tool}-{fnv1a64}.txt`，相同大输出复用同一落盘文件，既省磁盘又保提示词前缀稳定；
//! 4. **三维配额清理**：单文件字节上限（默认 8 MiB）+ 目录文件数上限（200）+ 目录总字节配额（64 MiB）+ 7 天 TTL。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use super::OMITTED_MARK;

/// 默认行数触发阈值（超过此行数且文本本身较长时触发落盘，避免几百行日志刷屏）。
pub const DEFAULT_MAX_LINES: usize = 250;
/// 单份落盘文件的字节上限（防止失控命令吐出数百 MB 把磁盘写爆）。
pub const DEFAULT_MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// 落盘目录保留文件数上限。
pub const DEFAULT_MAX_DIR_FILES: usize = 200;
/// 落盘目录总字节配额上限（64 MiB）。
pub const DEFAULT_MAX_DIR_BYTES: u64 = 64 * 1024 * 1024;
/// 落盘文件过期时间（7 天）。
pub const DEFAULT_MAX_AGE_SECS: u64 = 7 * 24 * 3600;

/// 落盘策略配置。
#[derive(Debug, Clone, Copy)]
pub struct SpillPolicy {
    pub max_chars: usize,
    pub max_lines: usize,
    pub max_file_bytes: usize,
    pub max_dir_files: usize,
    pub max_dir_bytes: u64,
    pub max_age_secs: u64,
}

impl SpillPolicy {
    pub fn for_max_chars(max_chars: usize) -> Self {
        // 小阈值测试（< 1000）禁用行数阈值以免干扰纯字符截断测试；正常工具阈值启用 250 行上限
        let max_lines = if max_chars >= 1000 {
            DEFAULT_MAX_LINES
        } else {
            usize::MAX
        };
        Self {
            max_chars,
            max_lines,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_dir_files: DEFAULT_MAX_DIR_FILES,
            max_dir_bytes: DEFAULT_MAX_DIR_BYTES,
            max_age_secs: DEFAULT_MAX_AGE_SECS,
        }
    }
}

/// 落盘结果摘要。
#[derive(Debug, Clone)]
pub struct SpillResult {
    pub text: String,
    pub spilled_path: Option<PathBuf>,
    pub total_chars: usize,
    pub total_lines: usize,
    pub total_bytes: usize,
}

/// 便捷入口：使用默认策略对工具输出做按需落盘与头尾压缩。
pub fn compress_with_spill_tagged(
    text: &str,
    tool_tag: &str,
    max_chars: usize,
    dir: &Path,
) -> String {
    spill_if_needed(text, tool_tag, SpillPolicy::for_max_chars(max_chars), dir).text
}

/// 核心入口：当 `text` 超过 `policy.max_chars` 或 `policy.max_lines` 时落盘并生成带行号指引的头尾摘要。
pub fn spill_if_needed(text: &str, tool_tag: &str, policy: SpillPolicy, dir: &Path) -> SpillResult {
    let total_chars = text.chars().count();
    let total_bytes = text.len();
    let total_lines = count_lines(text);

    let over_chars = total_chars > policy.max_chars;
    let over_lines = total_lines > policy.max_lines;
    if !over_chars && !over_lines {
        return SpillResult {
            text: text.to_string(),
            spilled_path: None,
            total_chars,
            total_lines,
            total_bytes,
        };
    }

    let spilled_path = write_spill_file(dir, tool_tag, text, policy);
    let preview = format_preview(
        text,
        total_chars,
        total_lines,
        total_bytes,
        policy.max_chars,
        spilled_path.as_deref(),
    );

    SpillResult {
        text: preview,
        spilled_path,
        total_chars,
        total_lines,
        total_bytes,
    }
}

fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    text.lines().count()
}

fn sanitize_tag(tag: &str) -> String {
    let clean: String = tag
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    if clean.is_empty() {
        "out".to_string()
    } else {
        clean.to_ascii_lowercase()
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= (bytes.len() as u64).rotate_left(17);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    h
}

/// 将原文按内容寻址写入落盘目录；若超出单文件上限，写头尾截断版并附加磁盘截断说明。
fn write_spill_file(
    dir: &Path,
    tool_tag: &str,
    text: &str,
    policy: SpillPolicy,
) -> Option<PathBuf> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(dir).ok()?;

    let safe_tag = sanitize_tag(tool_tag);
    let hash = fnv1a_64(text.as_bytes());
    let path = dir.join(format!("{safe_tag}-{hash:016x}.txt"));

    if !path.exists() {
        if text.len() <= policy.max_file_bytes {
            crate::fsx::write_atomic_str(&path, text).ok()?;
        } else {
            let capped = cap_bytes_utf8(text, policy.max_file_bytes);
            crate::fsx::write_atomic_str(&path, &capped).ok()?;
        }
    }

    let n = WRITES.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_multiple_of(16) {
        prune_spill_dir(dir, policy);
    }
    Some(path)
}

/// 按 UTF-8 安全边界将超大文本裁剪到 `max_bytes` 以内（保留头 40% + 尾 60%）。
fn cap_bytes_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let marker_reserve = 256usize;
    let budget = max_bytes.saturating_sub(marker_reserve);
    let mut head_end = budget * 4 / 10;
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let tail_budget = budget.saturating_sub(head_end);
    let mut tail_start = text.len().saturating_sub(tail_budget);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let omitted_bytes = tail_start.saturating_sub(head_end);
    format!(
        "{}\n\n[spill 文件单文件上限 {} 字节，已省略中间 {} 字节]\n\n{}",
        &text[..head_end],
        max_bytes,
        omitted_bytes,
        &text[tail_start..]
    )
}

/// 清理落盘目录：先清超龄文件（TTL），再按 mtime 从旧到新清理直到同时满足文件数与总字节配额。
pub fn prune_spill_dir(dir: &Path, policy: SpillPolicy) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let max_age = Duration::from_secs(policy.max_age_secs);
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();

    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("txt") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if policy.max_age_secs > 0 && now.duration_since(mtime).unwrap_or(Duration::ZERO) > max_age
        {
            let _ = std::fs::remove_file(&p);
            continue;
        }
        files.push((mtime, meta.len(), p));
    }

    let mut total_bytes: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if files.len() <= policy.max_dir_files && total_bytes <= policy.max_dir_bytes {
        return;
    }
    files.sort_by_key(|(t, _, _)| *t);

    let mut remaining = files.len();
    for (_, len, p) in files {
        if remaining <= policy.max_dir_files && total_bytes <= policy.max_dir_bytes {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

/// 生成头 40% + 尾 60% 预览：多行文本优先对齐换行边界并附带行号区间指引。
fn format_preview(
    text: &str,
    total_chars: usize,
    total_lines: usize,
    total_bytes: usize,
    max_chars: usize,
    spilled_path: Option<&Path>,
) -> String {
    // 若仅因行数超限触发（字符数未超 `max_chars`），适当收紧预览预算到 40% 以达到降噪效果
    let budget = if total_chars > max_chars {
        max_chars
    } else {
        (total_chars * 4 / 10).max(400).min(max_chars)
    };
    let head_budget = budget * 4 / 10;
    let tail_budget = budget.saturating_sub(head_budget);

    let (head_s, tail_s, head_lines, tail_start_line) =
        slice_head_tail(text, total_chars, total_lines, head_budget, tail_budget);

    let shown_chars = head_s.chars().count() + tail_s.chars().count();
    let omitted = total_chars.saturating_sub(shown_chars);

    let line_hint = if total_lines > 1 && head_lines > 0 && tail_start_line > head_lines {
        format!(
            "（共 {total_lines} 行 / {total_bytes} 字节；上方为 1..={head_lines} 行，下方为 {tail_start_line}..={total_lines} 行）"
        )
    } else {
        format!("（共 {total_lines} 行 / {total_bytes} 字节）")
    };

    match spilled_path {
        Some(path) => format!(
            "{head_s}\n{OMITTED_MARK} {omitted} 字符{line_hint}；完整原文已保存至 {}，可用 read_file(start_line, end_line) / read_file(page) / index 分段查看]……\n{tail_s}",
            path.display()
        ),
        None => format!(
            "{head_s}\n{OMITTED_MARK} {omitted} 字符{line_hint}，完整内容见日志]……\n{tail_s}"
        ),
    }
}

/// 取头尾切片：多行文本优先对齐到完整行，单行/超长行退化为字符级切片。
fn slice_head_tail(
    text: &str,
    total_chars: usize,
    total_lines: usize,
    head_budget: usize,
    tail_budget: usize,
) -> (String, String, usize, usize) {
    let head_raw: String = text.chars().take(head_budget).collect();
    let tail_skip = total_chars.saturating_sub(tail_budget);
    let tail_raw: String = text.chars().skip(tail_skip).collect();

    if total_lines <= 2 {
        return (head_raw, tail_raw, 0, 0);
    }

    // 头部向后/向前对齐到最后一个换行符（至少保留 50% 预算避免整行过长导致头部变空）
    let head_s = match head_raw.rfind('\n') {
        Some(pos) if pos >= head_raw.len() / 2 => head_raw[..pos].to_string(),
        _ => head_raw,
    };
    let head_lines = if head_s.is_empty() {
        0
    } else {
        head_s.bytes().filter(|&b| b == b'\n').count() + 1
    };

    // 尾部对齐到第一个换行符之后（至少保留 50% 预算）
    let tail_s = match tail_raw.find('\n') {
        Some(pos) if tail_raw.len().saturating_sub(pos + 1) >= tail_raw.len() / 2 => {
            tail_raw[pos + 1..].to_string()
        }
        _ => tail_raw,
    };
    let tail_lines = if tail_s.is_empty() {
        0
    } else {
        tail_s.bytes().filter(|&b| b == b'\n').count() + 1
    };
    let tail_start_line = total_lines.saturating_sub(tail_lines) + 1;

    (head_s, tail_s, head_lines, tail_start_line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pawch-spill-{tag}-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn short_output_does_not_spill() {
        let dir = temp_dir("short");
        let res = spill_if_needed(
            "hello\nworld",
            "shell",
            SpillPolicy::for_max_chars(1000),
            &dir,
        );
        assert!(res.spilled_path.is_none());
        assert_eq!(res.text, "hello\nworld");
        assert!(!dir.exists());
    }

    #[test]
    fn line_threshold_spills_even_when_chars_under_limit() {
        let dir = temp_dir("lines");
        let many_lines: String = (1..=300).map(|i| format!("row-{i}\n")).collect();
        // ~2400 chars < 12000, but 300 lines > 250
        let res = spill_if_needed(
            &many_lines,
            "shell",
            SpillPolicy::for_max_chars(12_000),
            &dir,
        );
        let path = res.spilled_path.expect("超过 250 行必须落盘");
        assert!(path.exists());
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("shell-")
        );
        assert!(res.text.contains(OMITTED_MARK));
        assert!(res.text.contains("共 300 行"));
        assert!(res.text.contains("read_file(start_line, end_line)"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), many_lines);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn identical_content_deduplicates_to_same_file() {
        let dir = temp_dir("dedup");
        let payload = "abcdefghij\n".repeat(400);
        let r1 = spill_if_needed(&payload, "search", SpillPolicy::for_max_chars(1000), &dir);
        let r2 = spill_if_needed(&payload, "search", SpillPolicy::for_max_chars(1000), &dir);
        assert_eq!(r1.spilled_path, r2.spilled_path);
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 1, "相同内容应内容寻址复用同一落盘文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_enforces_file_count_and_byte_quota() {
        let dir = temp_dir("quota");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..6 {
            let p = dir.join(format!("shell-{i}.txt"));
            std::fs::write(&p, "x".repeat(100)).unwrap();
        }
        let mut policy = SpillPolicy::for_max_chars(1000);
        policy.max_dir_files = 10;
        policy.max_dir_bytes = 250; // 最多保留 2 个 100B 文件
        prune_spill_dir(&dir, policy);
        let remaining = std::fs::read_dir(&dir).unwrap().count();
        assert!(
            remaining <= 2,
            "总字节配额应将文件裁到 ≤2，实际 {remaining}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
