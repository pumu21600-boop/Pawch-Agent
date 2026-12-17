//! 文件类工具:read_file / read_page / write_file / edit_file(替换引擎 apply_edit + 512KB 体积上限)。

use super::*;

/// read_file/read_page 共用的「读不动」人话化：二进制/图片文件别扔 os error 天书，
/// 告诉模型这东西不是文本、该走什么路（图片给用户发过多模态消息，别拿文本工具啃）。
fn read_text_err(full: &std::path::Path, e: std::io::Error) -> String {
    let ext = full
        .extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let media = [
        "jpg", "jpeg", "png", "gif", "webp", "bmp", "ico", "pdf", "docx", "xlsx", "pptx", "zip",
        "mp3", "mp4", "wav", "exe", "dll",
    ];
    if media.contains(&ext.as_str()) {
        return format!(
            "「{}」是二进制/媒体文件（{}），不是文本，别用 read_file/read_page 读。图片请让用户直接发图（走多模态），文档类用对应的文档处理技能。",
            full.display(),
            ext
        );
    }
    format!("读文件失败（可能非 UTF-8）: {e}")
}

pub(crate) fn read_file(
    ws: &Path,
    args: &str,
    max_chars: usize,
    unconfined: bool,
) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let rel = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("缺少 path 参数")?;
    let full = resolve_readable_path(ws, rel, unconfined)?;
    let meta = full.metadata().map_err(|e| format!("读取失败: {e}"))?;
    if meta.is_dir() {
        return Err("目标是目录，不是文件".to_string());
    }
    // 体积上限（2026-10-08 修）：原先无脑 read_to_string 整读，工作区里一个几 GB 的
    // 日志/构建产物就把进程撑爆。输出本就有 max_chars 截断，整读没有意义。
    if meta.len() > READ_FILE_MAX_BYTES {
        return Err(format!(
            "文件过大（{} 字节，上限 2MB）：read_file 不整读大文件。大文件用 read_page 分页读，或用 shell / search 取片段。",
            meta.len()
        ));
    }
    let text = std::fs::read_to_string(&full).map_err(|e| read_text_err(&full, e))?;
    // read_file 读的本来就是磁盘上已有的文件，无需再复制一份到 tool-outputs/
    Ok(crate::context::compress(&text, max_chars))
}

/// 分页读取大文件：按行分页，页码越界自动钳到最后/第一页。
///
/// 单行长度上限：`read_until` 会把整行读进内存——单行 GB 级文件（压缩后的 js/css、
/// 无换行日志）照样能顶死进程。这里按块扫描，超过 1MB 的单行直接报错
/// （2026-11-02 审计：模块注释「内存与文件大小无关」对单行文件不成立）。
const MAX_LINE_BYTES: usize = 1024 * 1024;

fn read_line_capped<R: std::io::BufRead>(r: &mut R, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    loop {
        let available = r.fill_buf()?;
        if available.is_empty() {
            return Ok(buf.len()); // EOF（末行可以没有换行）
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            buf.extend_from_slice(&available[..=pos]);
            r.consume(pos + 1);
            return Ok(buf.len());
        }
        buf.extend_from_slice(available);
        let n = available.len();
        r.consume(n);
        if buf.len() > MAX_LINE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "单行超过 1MB（压缩后的 js/单行日志？）：read_page 无法按行分页，请用 search 或 shell 取片段",
            ));
        }
    }
}

pub(crate) fn read_page(
    ws: &Path,
    args: &str,
    max_chars: usize,
    unconfined: bool,
) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let rel = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("缺少 path 参数")?;
    let page = v
        .get("page")
        .and_then(Value::as_u64)
        .ok_or("缺少 page 参数")?;
    if page == 0 {
        return Err("page 从 1 开始".to_string());
    }
    let page_size = v
        .get("page_size")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .clamp(10, 1000) as usize;
    let full = resolve_readable_path(ws, rel, unconfined)?;
    if full
        .metadata()
        .map_err(|e| format!("读取失败: {e}"))?
        .is_dir()
    {
        return Err("目标是目录，不是文件".to_string());
    }
    // 两遍流式扫描（2026-10-08 修）：第一遍逐行数总数（读完即丢，不存内容），
    // 第二遍只取目标页——内存与文件大小无关，GB 级日志也能分页读。
    // 原先 read_to_string 整读：分页形同虚设，大文件直接把进程撑爆。
    use std::io::BufReader;
    let mut reader =
        BufReader::new(std::fs::File::open(&full).map_err(|e| format!("读取失败: {e}"))?);
    let mut buf = Vec::new();
    let mut lines_total = 0usize;
    loop {
        buf.clear();
        let got = read_line_capped(&mut reader, &mut buf).map_err(|e| format!("读取失败: {e}"))?;
        if got == 0 {
            break;
        }
        lines_total += 1;
    }
    if lines_total == 0 {
        return Ok(format!("{rel} 是空文件"));
    }
    let pages = lines_total.div_ceil(page_size);
    let page = (page as usize).min(pages);
    let start = (page - 1) * page_size;
    let end = (start + page_size).min(lines_total);
    let mut reader =
        BufReader::new(std::fs::File::open(&full).map_err(|e| format!("读取失败: {e}"))?);
    let mut skipped = 0usize;
    while skipped < start {
        buf.clear();
        let got = read_line_capped(&mut reader, &mut buf).map_err(|e| format!("读取失败: {e}"))?;
        if got == 0 {
            break;
        }
        skipped += 1;
    }
    let mut body_lines: Vec<String> = Vec::with_capacity(end - start);
    while body_lines.len() < end - start {
        buf.clear();
        let got = read_line_capped(&mut reader, &mut buf).map_err(|e| format!("读取失败: {e}"))?;
        if got == 0 {
            break;
        }
        let line = String::from_utf8(buf.clone()).map_err(|_| {
            read_text_err(
                &full,
                std::io::Error::new(std::io::ErrorKind::InvalidData, "文件含非 UTF-8 字节"),
            )
        })?;
        // 剥行尾 \n / \r\n（与 str::lines() 语义一致，只剥一个 \r）
        body_lines.push(
            line.strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(&line)
                .to_string(),
        );
    }
    let body = body_lines.join("\n");
    let out = format!(
        "{} 第 {page}/{pages} 页（共 {} 行，本页 {}-{} 行）\n{}",
        rel,
        lines_total,
        start + 1,
        end,
        body
    );
    Ok(crate::context::compress(&out, max_chars))
}

/// 文件类工具的统一体积上限：`write_file` 的 content、`edit_file` 的目标文件与编辑结果
/// 共用（审查 N2——edit_file 原先无上限，模型误编辑大文件时整文件读入内存）。
pub(crate) const MAX_FILE_BYTES: usize = 512 * 1024;

/// read_file 的整读上限（2026-10-08 修）：输出本就有 max_chars 截断，整读几 GB 的
/// 日志/构建产物只会把进程撑爆；更大的文件走 read_page 分页或 shell/search 取片段。
pub(crate) const READ_FILE_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// 行级增删统计：只裁公共前后缀，中间替换块按新增/删除行数计。
/// 对 agent 的定点编辑足够准，也比逐行 LCS 便宜得多（512KB 文件不会卡）。
fn line_change_stats(old: &str, new: &str) -> (usize, usize) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut p = 0;
    while p < a.len() && p < b.len() && a[p] == b[p] {
        p += 1;
    }
    let mut s = 0;
    while s < a.len().saturating_sub(p)
        && s < b.len().saturating_sub(p)
        && a[a.len() - 1 - s] == b[b.len() - 1 - s]
    {
        s += 1;
    }
    (b.len() - p - s, a.len() - p - s)
}

/// 落盘单步工具 diff 的上限（256KB）与最多保留份数。
const MAX_SAVED_DIFF_BYTES: usize = 256 * 1024;
const MAX_SAVED_DIFF_FILES: usize = 500;
static DIFF_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 纯内存构造标准 unified diff（零 git 依赖）：裁掉公共前后缀，保留前后各 3 行上下文。
fn build_unified_diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut p = 0usize;
    while p < a.len() && p < b.len() && a[p] == b[p] {
        p += 1;
    }
    let mut s = 0usize;
    while s < a.len().saturating_sub(p)
        && s < b.len().saturating_sub(p)
        && a[a.len() - 1 - s] == b[b.len() - 1 - s]
    {
        s += 1;
    }
    let del_end = a.len() - s;
    let add_end = b.len() - s;
    if p == del_end && p == add_end {
        return String::new();
    }
    let ctx = 3usize;
    let ctx_pre_start = p.saturating_sub(ctx);
    let ctx_suf_end_a = (del_end + ctx).min(a.len());
    let old_count = ctx_suf_end_a - ctx_pre_start;
    let new_count = (add_end - p) + (p - ctx_pre_start) + (ctx_suf_end_a - del_end);
    let old_start = if old_count == 0 {
        ctx_pre_start
    } else {
        ctx_pre_start + 1
    };
    let new_start = if new_count == 0 {
        ctx_pre_start
    } else {
        ctx_pre_start + 1
    };

    let mut out = String::new();
    out.push_str(&format!(
        "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
    ));
    let mut push_line = |prefix: char, line: &str| -> bool {
        if out.len() + line.len() + 2 > MAX_SAVED_DIFF_BYTES {
            out.push_str("\\ 改动过大，剩余行已省略\n");
            return false;
        }
        out.push(prefix);
        out.push_str(line);
        out.push('\n');
        true
    };
    for &ln in &a[ctx_pre_start..p] {
        if !push_line(' ', ln) {
            return out;
        }
    }
    for &ln in &a[p..del_end] {
        if !push_line('-', ln) {
            return out;
        }
    }
    for &ln in &b[p..add_end] {
        if !push_line('+', ln) {
            return out;
        }
    }
    for &ln in &a[del_end..ctx_suf_end_a] {
        if !push_line(' ', ln) {
            return out;
        }
    }
    out
}

fn tool_diffs_dir() -> std::path::PathBuf {
    crate::config::data_root().join("tool-diffs")
}

/// 将单步工具 diff 落盘并返回短 id；写盘失败静默降级为 None（不影响文件写入主流程）。
fn save_tool_diff(diff: &str) -> Option<String> {
    if diff.is_empty() {
        return None;
    }
    let dir = tool_diffs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = DIFF_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("d_{ms:x}_{seq}");
    let path = dir.join(format!("{id}.diff"));
    crate::fsx::write_atomic_str(&path, diff).ok()?;
    // 定期轻清理：超过上限时删除最旧的一批，防止目录无限增长
    if seq.is_multiple_of(32)
        && let Ok(rd) = std::fs::read_dir(&dir)
    {
        let mut items: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                let t = m
                    .modified()
                    .ok()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                Some((t, e.path()))
            })
            .collect();
        if items.len() > MAX_SAVED_DIFF_FILES {
            items.sort_by_key(|(t, _)| *t);
            let drop_n = items.len().saturating_sub(MAX_SAVED_DIFF_FILES - 100);
            for (_, p) in items.into_iter().take(drop_n) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    Some(id)
}

/// 按 id 读取单步工具 diff（供 `/api/tool-diff?id=...` 展示）。
pub(crate) fn load_tool_diff(id: &str) -> Result<String, String> {
    let id = id.trim();
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("无效的 diff id".into());
    }
    let path = tool_diffs_dir().join(format!("{id}.diff"));
    std::fs::read_to_string(&path).map_err(|_| "未找到该次改动的 diff 记录".into())
}

/// 工具结果前缀：`[pawch-diff +A -D #id] `（无 diff id 时退回 `[pawch-diff +A -D] `）。
/// 前端靠它画行尾 `+A -D` 并在点击时直接查看该步真实 diff；模型只看到极短前缀，不额外耗 token。
fn with_stats_prefix(old: Option<&str>, new: &str, msg: String) -> String {
    match old {
        Some(o) => {
            let (adds, dels) = line_change_stats(o, new);
            let diff_id = if adds + dels > 0 {
                let diff = build_unified_diff(o, new);
                save_tool_diff(&diff)
            } else {
                None
            };
            match diff_id {
                Some(id) => format!("[pawch-diff +{adds} -{dels} #{id}] {msg}"),
                None => format!("[pawch-diff +{adds} -{dels}] {msg}"),
            }
        }
        None => msg,
    }
}

/// 行数统计读旧文件的上限（16MB）：再大就整文件读入算 diff 不划算，宁可不给数字。
const MAX_STATS_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn write_file(ws: &Path, args: &str, unconfined: bool) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let rel = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("缺少 path 参数")?;
    let content = v
        .get("content")
        .and_then(Value::as_str)
        .ok_or("缺少 content 参数")?;
    if content.len() > MAX_FILE_BYTES {
        return Err(format!("内容过大（{} 字节，上限 512KB）", content.len()));
    }
    let full = resolve_in_workspace(ws, rel, false, unconfined)?;
    // 旧内容用于结果前缀的增删统计；非文本/读不了/超大才不给数字（与写入上限分开）
    let old = match std::fs::metadata(&full) {
        Ok(m) if m.is_file() && m.len() <= MAX_STATS_BYTES => std::fs::read_to_string(&full).ok(),
        Ok(m) if m.is_file() => None,
        Ok(_) => None,                 // 目录：让原子写去报错
        Err(_) => Some(String::new()), // 新文件
    };
    // 原子写：写到一半失败不能留下半截文件（模型写代码文件时这是最常见的损坏来源）
    crate::fsx::write_atomic_str(&full, content).map_err(|e| format!("写文件失败: {e}"))?;
    let msg = format!("已写入 {} 字节 → {}", content.len(), rel);
    Ok(with_stats_prefix(old.as_deref(), content, msg))
}

/// 局部修改：文件里唯一出现的 old_string → new_string。
/// 大文件改几行用它，省 token 也避免重写全文时误伤其他内容。
pub(crate) fn edit_file(ws: &Path, args: &str, unconfined: bool) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let rel = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("缺少 path 参数")?;
    let old = v
        .get("old_string")
        .and_then(Value::as_str)
        .ok_or("缺少 old_string 参数")?;
    let new = v
        .get("new_string")
        .and_then(Value::as_str)
        .ok_or("缺少 new_string 参数")?;
    let replace_all = v
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if old.is_empty() {
        return Err(
            "old_string 为空：本工具做定位替换，不接受空串（整文件重写请用 write_file）"
                .to_string(),
        );
    }
    if old == new {
        return Err("old_string 与 new_string 相同，无需修改".to_string());
    }
    if new.len() > MAX_FILE_BYTES {
        return Err(format!("new_string 过大（{} 字节，上限 512KB）", new.len()));
    }
    let full = resolve_in_workspace(ws, rel, true, unconfined)?;
    let meta = full.metadata().map_err(|e| format!("读取失败: {e}"))?;
    if meta.is_dir() {
        return Err("目标是目录，不是文件".to_string());
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return Err(format!(
            "文件过大（{} 字节，上限 512KB）：edit_file 只用于改文本片段，拒绝整文件读入",
            meta.len()
        ));
    }
    let text =
        std::fs::read_to_string(&full).map_err(|e| format!("读文件失败（可能非 UTF-8）: {e}"))?;
    let (out, count, line) = apply_edit(&text, old, new, replace_all, rel)?;
    if out.len() > MAX_FILE_BYTES {
        return Err(format!(
            "编辑后文件将达 {} 字节，超过 512KB 上限（原 {} 字节）：请缩小改动或用 write_file 分文件写",
            out.len(),
            text.len()
        ));
    }
    // 与其他落盘点同一原子写：替换一半失败不留半截文件
    crate::fsx::write_atomic_str(&full, &out).map_err(|e| format!("写文件失败: {e}"))?;
    let msg = format!(
        "已编辑 {rel}：{count} 处替换（首处在第 {line} 行，{} → {} 字节）",
        text.len(),
        out.len()
    );
    Ok(with_stats_prefix(Some(&text), &out, msg))
}

/// 定位替换的纯逻辑（可单测）：返回（替换后全文, 替换处数, 首处行号）。
///
/// CRLF 容错：文件是**纯 CRLF** 行尾而 old_string 按 LF 书写时（模型最常见的输入形态），
/// 把全文按 LF 规范化后匹配、替换，再整体还原 CRLF（往返可逆才做，混合行尾不猜测）。
pub(crate) fn apply_edit(
    text: &str,
    old: &str,
    new: &str,
    replace_all: bool,
    rel: &str,
) -> Result<(String, usize, usize), String> {
    let mut work = text.to_string();
    let mut w_old = old.to_string();
    let mut w_new = new.to_string();
    let mut crlf = false;
    if text.matches(old).count() == 0 && text.contains("\r\n") && !old.contains('\r') {
        let lf = text.replace("\r\n", "\n");
        // 纯 CRLF（往返一致）且规范化后能命中，才走这条宽容路径
        if lf.replace('\n', "\r\n") == text && lf.contains(old) {
            w_new = new.replace("\r\n", "\n");
            work = lf;
            w_old = old.to_string();
            crlf = true;
        }
    }
    let n = work.matches(w_old.as_str()).count();
    if n == 0 {
        return Err(format!(
            "old_string 未命中 {rel}{}：old_string 必须与文件内容逐字一致（含缩进、空行与换行），先 read_file/read_page 取准确片段再试",
            near_line_hint(&work, old)
        ));
    }
    if n > 1 && !replace_all {
        return Err(format!(
            "old_string 在 {rel} 中出现 {n} 次，不唯一：上下各多带几行上下文让它唯一，或置 replace_all=true 全部替换"
        ));
    }
    let first = work.find(w_old.as_str()).unwrap_or(0);
    let line = work[..first].matches('\n').count() + 1;
    let out = if replace_all {
        work.replace(w_old.as_str(), w_new.as_str())
    } else {
        work.replacen(w_old.as_str(), w_new.as_str(), 1)
    };
    let out = if crlf { out.replace('\n', "\r\n") } else { out };
    Ok((out, if replace_all { n } else { 1 }, line))
}

/// 未命中时的定位提示：old_string 的首个非空行若在文件中出现，报出它所在行号，
/// 让模型知道「差不多的位置在哪、多半是缩进或空行对不上」。
pub(crate) fn near_line_hint(text: &str, old: &str) -> String {
    let head = old
        .lines()
        .map(str::trim)
        .find(|l| l.len() >= 8)
        .unwrap_or("");
    if head.is_empty() {
        return String::new();
    }
    match text.find(head) {
        Some(pos) => {
            let line = text[..pos].matches('\n').count() + 1;
            format!(
                "（old_string 首行「{head}」出现在第 {line} 行附近，多半是缩进/空行/相邻行对不上）"
            )
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{edit_file, line_change_stats, write_file};

    #[test]
    fn line_change_stats_counts_localized_edits() {
        assert_eq!(
            line_change_stats("a\nb\nc\n", "a\nB\nc\n"),
            (1, 1),
            "中间改一行"
        );
        assert_eq!(line_change_stats("a\n", "a\nb\n"), (1, 0), "追加一行");
        assert_eq!(line_change_stats("a\nb\n", "a\n"), (0, 1), "删掉一行");
        assert_eq!(line_change_stats("", "x\ny\n"), (2, 0), "空文件起步");
    }

    #[test]
    fn write_and_edit_results_carry_diff_prefix() {
        let dir = std::env::temp_dir().join(format!("pawch-fs-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = write_file(&dir, r#"{"path":"a.txt","content":"a\nb\n"}"#, false).unwrap();
        assert!(
            out.starts_with("[pawch-diff +2 -0"),
            "新建文件要带增删前缀: {out}"
        );
        let out2 = edit_file(
            &dir,
            r#"{"path":"a.txt","old_string":"a\nb\n","new_string":"a\nB\n"}"#,
            false,
        )
        .unwrap();
        assert!(
            out2.starts_with("[pawch-diff +1 -1 #"),
            "替换一行要带真实增删与 diff id: {out2}"
        );
        let id = out2
            .split('#')
            .nth(1)
            .and_then(|s| s.split(']').next())
            .unwrap();
        let saved = super::load_tool_diff(id).unwrap();
        assert!(
            saved.contains("-b\n") && saved.contains("+B\n"),
            "落盘 diff 要有真实增删行: {saved}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2026-12-01 真机：678KB 的旧文件被小内容整文件覆盖，旧逻辑因 512KB 写入上限
    /// 连带跳过旧内容读取，结果没有 +/−。统计读取上限应与写入上限分离。
    #[test]
    fn write_file_over_large_old_file_still_reports_stats() {
        let dir = std::env::temp_dir().join(format!("pawch-fs-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big.html"), "x".repeat(600 * 1024) + "\n").unwrap();
        let out = write_file(&dir, r#"{"path":"big.html","content":"y\n"}"#, false).unwrap();
        assert!(
            out.starts_with("[pawch-diff +1 -1"),
            "大文件覆盖也要有增删统计: {out}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
