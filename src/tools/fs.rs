//! 文件类工具:read_file / read_page / write_file / edit_file(替换引擎 apply_edit_detailed：三级容错 + 原子批量 edits + 预览 + 写后快检；read_file 上限 2MB，写与编辑上限 512KB)。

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
            "「{}」是二进制/媒体文件（{}），不是文本，别用 read_file 读。图片请直接用 read_file 读 PNG/JPG/WebP/GIF 或让用户发图（走多模态），文档类用对应的文档处理技能。",
            full.display(),
            ext
        );
    }
    format!("读文件失败（可能非 UTF-8）: {e}")
}

/// 按行添加右对齐行号（1-based），格式 `  42| 内容`。
pub(crate) fn format_with_line_numbers(text: &str, start_line: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let end_line = start_line.saturating_add(lines.len().saturating_sub(1));
    let width = end_line.to_string().len();
    let mut out = String::with_capacity(text.len() + lines.len() * (width + 3));
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("{:>width$}| {line}", start_line + i));
    }
    out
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
    let page = v.get("page").and_then(Value::as_u64);
    let page_size = v
        .get("page_size")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .clamp(10, 1000) as usize;
    if page == Some(0) {
        return Err("page 从 1 开始".to_string());
    }
    let start_line = v
        .get("start_line")
        .and_then(Value::as_u64)
        .map(|n| n.max(1) as usize);
    let end_line = v
        .get("end_line")
        .and_then(Value::as_u64)
        .map(|n| n.max(1) as usize);
    if let (Some(s), Some(e)) = (start_line, end_line)
        && s > e
    {
        return Err(format!("start_line({s}) 不能大于 end_line({e})"));
    }
    let full = resolve_readable_path(ws, rel, unconfined)?;
    let meta = full.metadata().map_err(|e| format!("读取失败: {e}"))?;
    if meta.is_dir() {
        return Err("目标是目录，不是文件".to_string());
    }
    let ext = full
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let img_mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    };
    if let Some(mime) = img_mime {
        // 图片文件直接返回多模态图像，忽略分页/行号参数
        const READ_IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;
        if meta.len() > READ_IMAGE_MAX_BYTES {
            return Err(format!(
                "图片过大（{} 字节，上限 10MB）：请先缩小分辨率或转码后再用 read_file 查看。",
                meta.len()
            ));
        }
        use base64::Engine as _;
        let bytes = std::fs::read(&full).map_err(|e| format!("读取图片失败: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        return Ok(format!(
            "图片文件: {rel} ({} 字节, {mime}){}{}{}",
            bytes.len(),
            crate::computer::IMG_OPEN,
            b64,
            crate::computer::IMG_CLOSE
        ));
    }
    if let Some(p) = page {
        return read_page_streaming(&full, rel, p, page_size, max_chars);
    }
    // 体积上限（2026-10-08 修；2026-12-26 扩展行区间流式读）：
    // 整读仍卡死 2MB 防止撑爆内存；但若调用方显式指定了 start_line/end_line 或 page
    // （如回查 2MB~8MB 的 spill 工具落盘大输出），改为逐行流式读取目标区间，内存只占被选行。
    if meta.len() > READ_FILE_MAX_BYTES {
        if start_line.is_some() || end_line.is_some() {
            return read_file_lines_streaming(&full, rel, start_line, end_line, max_chars);
        }
        return Err(format!(
            "文件过大（{} 字节，上限 2MB）：read_file 不整读大文件。请传 page/page_size 翻页、start_line/end_line 分段读，或用 index 搜索片段。",
            meta.len()
        ));
    }
    let text = std::fs::read_to_string(&full).map_err(|e| read_text_err(&full, e))?;
    let out = if start_line.is_some() || end_line.is_some() {
        let all_lines: Vec<&str> = text.lines().collect();
        let total = all_lines.len();
        if total == 0 {
            format!("{rel} 是空文件")
        } else {
            let s = start_line.unwrap_or(1).min(total);
            let e = end_line.unwrap_or(total).min(total);
            let slice = all_lines[s - 1..e].join("\n");
            let numbered = format_with_line_numbers(&slice, s);
            format!("{rel}（共 {total} 行，显示第 {s}-{e} 行）\n{numbered}")
        }
    } else {
        format_with_line_numbers(&text, 1)
    };
    // read_file 读的本来就是磁盘上已有的文件，无需再复制一份到 tool-outputs/
    Ok(crate::context::compress(&out, max_chars))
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

/// 超 2MB 大文件的按行流式区间读（例如回查 2MB~8MB 的 spill 落盘输出）：
/// 只在内存保留目标行区间，不把整文件读进内存；单行仍受 1MB 上限保护。
fn read_file_lines_streaming(
    full: &Path,
    rel: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    max_chars: usize,
) -> Result<String, String> {
    use std::io::BufReader;
    let file = std::fs::File::open(full).map_err(|e| format!("读取失败: {e}"))?;
    let mut reader = BufReader::new(file);
    let start = start_line.unwrap_or(1);
    let max_collect_chars = max_chars.max(16_384).saturating_mul(2);
    // 未显式指定 end_line 时默认最多读 400 行，避免从大文件第 1 行一直读到 EOF
    let end = end_line.unwrap_or_else(|| start.saturating_add(399));

    let mut buf = Vec::with_capacity(1024);
    let mut line_no = 0usize;
    let mut collected: Vec<String> = Vec::new();
    let mut collected_chars = 0usize;
    let mut reached_eof = false;
    let mut hit_char_cap = false;

    loop {
        buf.clear();
        let n = read_line_capped(&mut reader, &mut buf).map_err(|e| read_text_err(full, e))?;
        if n == 0 {
            reached_eof = true;
            break;
        }
        line_no += 1;
        if line_no < start {
            continue;
        }
        if line_no > end {
            break;
        }
        let line_s = String::from_utf8(buf.clone()).map_err(|_| {
            read_text_err(
                full,
                std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid utf-8"),
            )
        })?;
        let trimmed = line_s.trim_end_matches(['\r', '\n']);
        collected_chars += trimmed.chars().count() + 1;
        collected.push(trimmed.to_string());
        if collected_chars >= max_collect_chars {
            hit_char_cap = true;
            break;
        }
    }

    if collected.is_empty() {
        return if reached_eof && line_no == 0 {
            Ok(format!("{rel} 是空文件"))
        } else {
            Ok(format!(
                "{rel} 第 {start} 行超出文件总行数（共 {line_no} 行）"
            ))
        };
    }

    let actual_end = start + collected.len() - 1;
    let body = collected.join("\n");
    let numbered = format_with_line_numbers(&body, start);
    let suffix = if hit_char_cap {
        "（已达本次流式读取字符上限，可缩小区间继续分段读）"
    } else if reached_eof {
        "（已到文件末尾）"
    } else {
        ""
    };
    let out = format!("{rel}（大文件流式读取第 {start}-{actual_end} 行{suffix}）\n{numbered}");
    Ok(crate::context::compress(&out, max_chars))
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
    read_page_streaming(&full, rel, page, page_size, max_chars)
}

fn read_page_streaming(
    full: &Path,
    rel: &str,
    page: u64,
    page_size: usize,
    max_chars: usize,
) -> Result<String, String> {
    // 两遍流式扫描（2026-10-08 修）：第一遍逐行数总数（读完即丢，不存内容），
    // 第二遍只取目标页——内存与文件大小无关，GB 级日志也能分页读。
    use std::io::BufReader;
    let mut reader =
        BufReader::new(std::fs::File::open(full).map_err(|e| format!("读取失败: {e}"))?);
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
        BufReader::new(std::fs::File::open(full).map_err(|e| format!("读取失败: {e}"))?);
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
                full,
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
    let body = format_with_line_numbers(&body_lines.join("\n"), start + 1);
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

/// 落盘单步工具 diff 的单文件大小上限（256KB）；份数不设上限，长期保留。
const MAX_SAVED_DIFF_BYTES: usize = 256 * 1024;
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

/// 写后轻诊断：对常见配置/脚本文件做毫秒级语法快检；无错误或不支持时返回 None（零额外 token）。
pub(crate) fn quick_syntax_diagnostic(full: &Path, content: &str) -> Option<String> {
    let ext = full
        .extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "json" => serde_json::from_str::<Value>(content)
            .err()
            .map(|e| format!("JSON 语法错误：{e}")),
        "toml" => toml::from_str::<toml::Value>(content)
            .err()
            .map(|e| format!("TOML 语法错误：{e}")),
        "js" | "mjs" | "cjs" => run_quick_check("node", &["--check"], full, "JS 语法错误"),
        "py" => run_quick_check("python", &["-m", "py_compile"], full, "Python 语法错误"),
        _ => None,
    }
}

fn run_quick_check(
    program: &str,
    prefix_args: &[&str],
    full: &Path,
    label: &str,
) -> Option<String> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(prefix_args).arg(full);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if out.status.success() {
        return None;
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let detail = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    let clipped: String = detail.chars().take(600).collect();
    if clipped.is_empty() {
        Some(format!("{label}（校验命令非零退出）"))
    } else {
        Some(format!("{label}：\n{clipped}"))
    }
}

fn append_diagnostic(mut msg: String, full: &Path, content: &str) -> String {
    if let Some(diag) = quick_syntax_diagnostic(full, content) {
        msg.push_str("\n[自动快检] ");
        msg.push_str(&diag);
    }
    msg
}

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
    let msg = append_diagnostic(
        format!("已写入 {} 字节 → {}", content.len(), rel),
        &full,
        content,
    );
    Ok(with_stats_prefix(old.as_deref(), content, msg))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchMode {
    Exact,
    TrimEnd,
    IndentNormalized,
}

impl MatchMode {
    fn note(self) -> &'static str {
        match self {
            MatchMode::Exact => "",
            MatchMode::TrimEnd => "（已忽略行尾空白匹配）",
            MatchMode::IndentNormalized => "（已按缩进归一化匹配）",
        }
    }
}

struct EditSpec<'a> {
    old: &'a str,
    new: &'a str,
    replace_all: bool,
}

/// 生成编辑后改动点附近的带行号预览（控制总字符数避免膨胀上下文）。
fn format_edit_preview(after_text: &str, hunks: &[(usize, usize)]) -> String {
    if hunks.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = after_text.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let ctx = if hunks.len() == 1 { 5usize } else { 3usize };
    let max_hunks = 3usize;
    let width = lines.len().to_string().len();
    let mut out = String::new();
    let mut last_end = 0usize;
    for &(start_1, span) in hunks.iter().take(max_hunks) {
        let raw_s = start_1.saturating_sub(ctx).max(1).min(lines.len());
        let e = start_1
            .saturating_add(span.saturating_sub(1))
            .saturating_add(ctx)
            .min(lines.len());
        let s = if last_end > 0 {
            raw_s.max(last_end + 1)
        } else {
            raw_s
        };
        if s > e {
            continue;
        }
        if out.is_empty() {
            out.push_str("\n---\n");
        } else if s > last_end + 1 {
            out.push_str("\n...\n");
        } else {
            out.push('\n');
        }
        for (idx, line) in lines.iter().enumerate().take(e).skip(s - 1) {
            if idx + 1 > s {
                out.push('\n');
            }
            out.push_str(&format!("{:>width$}| {line}", idx + 1));
            if out.len() >= 2400 {
                out.push_str("\n...(预览已截断)");
                return out;
            }
        }
        last_end = e;
    }
    if hunks.len() > max_hunks {
        out.push_str(&format!(
            "\n...(其余 {} 处改动预览已省略)",
            hunks.len() - max_hunks
        ));
    }
    out
}

/// 局部修改：支持单处替换（`old_string` + `new_string`）或原子批量替换（`edits: [...]`）。
/// 大文件改几行用它，省 token 也避免重写全文时误伤其他内容。
pub(crate) fn edit_file(ws: &Path, args: &str, unconfined: bool) -> Result<String, String> {
    let v: Value = serde_json::from_str(args).map_err(|e| format!("参数解析失败: {e}"))?;
    let rel = v
        .get("path")
        .and_then(Value::as_str)
        .ok_or("缺少 path 参数")?;

    let mut specs: Vec<EditSpec<'_>> = Vec::new();
    if let Some(edits_val) = v.get("edits") {
        let arr = edits_val
            .as_array()
            .ok_or("edits 必须是数组：[{old_string, new_string, replace_all?}, ...]")?;
        if arr.is_empty() {
            return Err("edits 数组为空".to_string());
        }
        for (i, item) in arr.iter().enumerate() {
            let old = item
                .get("old_string")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("edits[{i}] 缺少 old_string 参数"))?;
            let new = item
                .get("new_string")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("edits[{i}] 缺少 new_string 参数"))?;
            let replace_all = item
                .get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if old.is_empty() {
                return Err(format!(
                    "edits[{i}] 的 old_string 为空：本工具做定位替换，不接受空串（整文件重写请用 write_file）"
                ));
            }
            if old == new {
                return Err(format!(
                    "edits[{i}] 的 old_string 与 new_string 相同，无需修改"
                ));
            }
            if new.len() > MAX_FILE_BYTES {
                return Err(format!(
                    "edits[{i}] 的 new_string 过大（{} 字节，上限 512KB）",
                    new.len()
                ));
            }
            specs.push(EditSpec {
                old,
                new,
                replace_all,
            });
        }
    } else {
        let old = v
            .get("old_string")
            .and_then(Value::as_str)
            .ok_or("缺少 old_string 参数（或传 edits 数组做批量替换）")?;
        let new = v
            .get("new_string")
            .and_then(Value::as_str)
            .ok_or("缺少 new_string 参数（或传 edits 数组做批量替换）")?;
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
        specs.push(EditSpec {
            old,
            new,
            replace_all,
        });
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

    let mut out = text.clone();
    let mut total_count = 0usize;
    let mut first_line = 0usize;
    let mut hunks: Vec<(usize, usize)> = Vec::with_capacity(specs.len());
    let mut mode_notes: Vec<&'static str> = Vec::new();
    let is_batch = specs.len() > 1 || v.get("edits").is_some();

    for (i, spec) in specs.iter().enumerate() {
        let (next, count, line, mode) =
            apply_edit_detailed(&out, spec.old, spec.new, spec.replace_all, rel).map_err(|e| {
                if is_batch {
                    format!("原子批量编辑已取消（磁盘未改动），edits[{i}] 失败：{e}")
                } else {
                    e
                }
            })?;
        if first_line == 0 {
            first_line = line;
        }
        total_count += count;
        let span = spec.new.lines().count().max(1);
        hunks.push((line, span));
        let note = mode.note();
        if !note.is_empty() && !mode_notes.contains(&note) {
            mode_notes.push(note);
        }
        if next.len() > MAX_FILE_BYTES {
            return Err(format!(
                "编辑后文件将达 {} 字节，超过 512KB 上限（原 {} 字节）：请缩小改动或用 write_file 分文件写",
                next.len(),
                text.len()
            ));
        }
        out = next;
    }

    // 与其他落盘点同一原子写：全部 edits 校验通过后才一次性落盘
    crate::fsx::write_atomic_str(&full, &out).map_err(|e| format!("写文件失败: {e}"))?;
    let note_str = mode_notes.join("");
    let msg = append_diagnostic(
        format!(
            "已编辑 {rel}：{total_count} 处替换（首处在第 {first_line} 行，{} → {} 字节）{note_str}{}",
            text.len(),
            out.len(),
            format_edit_preview(&out, &hunks)
        ),
        &full,
        &out,
    );
    Ok(with_stats_prefix(Some(&text), &out, msg))
}

/// 计算一段文本的最小公共前导空白字符数（忽略空行/纯空白行）。
fn min_common_indent_bytes(lines: &[&str]) -> Option<usize> {
    lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
}

/// 按行规范化（忽略行尾空白）查找子序列匹配起止行号（含末尾换行语义）。
fn find_trim_end_matches(hay_lines: &[&str], needle_lines: &[&str]) -> Vec<usize> {
    if needle_lines.is_empty() || needle_lines.len() > hay_lines.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for start in 0..=(hay_lines.len() - needle_lines.len()) {
        if hay_lines[start..start + needle_lines.len()]
            .iter()
            .zip(needle_lines.iter())
            .all(|(h, n)| h.trim_end() == n.trim_end())
        {
            hits.push(start);
        }
    }
    hits
}

/// 公共缩进归一化匹配：剥离 needle 与候选窗口各自的公共前导空白，逐行去行尾空白比对。
fn find_indent_normalized_matches(hay_lines: &[&str], needle_lines: &[&str]) -> Vec<usize> {
    if needle_lines.len() < 2 || needle_lines.len() > hay_lines.len() {
        return Vec::new();
    }
    let Some(needle_indent) = min_common_indent_bytes(needle_lines) else {
        return Vec::new();
    };
    let norm_needle: Vec<&str> = needle_lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                ""
            } else {
                l[needle_indent.min(l.len())..].trim_end()
            }
        })
        .collect();
    let mut hits = Vec::new();
    for start in 0..=(hay_lines.len() - needle_lines.len()) {
        let window = &hay_lines[start..start + needle_lines.len()];
        let Some(win_indent) = min_common_indent_bytes(window) else {
            continue;
        };
        let matched = window.iter().zip(norm_needle.iter()).all(|(h, n)| {
            if h.trim().is_empty() && n.is_empty() {
                true
            } else {
                h[win_indent.min(h.len())..].trim_end() == *n
            }
        });
        if matched {
            hits.push(start);
        }
    }
    hits
}

/// 按目标缩进重写 new_string 的每行前导空白（保留内部相对缩进）。
fn reindent_replacement(
    new_lines: &[&str],
    old_lines: &[&str],
    target_prefix: &str,
) -> Vec<String> {
    let base = min_common_indent_bytes(old_lines).unwrap_or(0);
    new_lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                let strip = base.min(l.len() - l.trim_start().len());
                format!("{target_prefix}{}", &l[strip..])
            }
        })
        .collect()
}

/// 按行切片（不丢尾行是否带 `\n` 的信息）。
fn split_lines_preserve_trailing(s: &str) -> (Vec<&str>, bool) {
    let has_trailing = s.ends_with('\n');
    let lines: Vec<&str> = s.lines().collect();
    (lines, has_trailing)
}

/// 三级定位替换：
/// 1. 精确匹配（含纯 CRLF → LF 往返可逆容错）；
/// 2. 忽略行尾空白匹配（纯 LF 或纯 CRLF）；
/// 3. 缩进归一化匹配（多行、`!replace_all`、唯一命中时生效，自动对齐目标缩进）。
pub(crate) fn apply_edit_detailed(
    text: &str,
    old: &str,
    new: &str,
    replace_all: bool,
    rel: &str,
) -> Result<(String, usize, usize, MatchMode), String> {
    let mut work = text.to_string();
    let mut w_old = old.to_string();
    let mut w_new = new.to_string();
    let mut crlf = false;
    let pure_crlf =
        text.contains("\r\n") && text.replace("\r\n", "\n").replace('\n', "\r\n") == text;
    let pure_lf_or_crlf = !text.contains('\r') || pure_crlf;

    if text.matches(old).count() == 0 && pure_crlf && !old.contains('\r') {
        let lf = text.replace("\r\n", "\n");
        w_new = new.replace("\r\n", "\n");
        work = lf;
        w_old = old.to_string();
        crlf = true;
    }

    // 级别 1：精确匹配
    let n = work.matches(w_old.as_str()).count();
    if n > 0 {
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
        return Ok((out, if replace_all { n } else { 1 }, line, MatchMode::Exact));
    }

    // 级别 2 / 3 仅在纯 LF 或纯 CRLF 且无内嵌 \r 时启用，避免破坏混合行尾
    if pure_lf_or_crlf && !old.contains('\r') {
        if pure_crlf && !crlf {
            work = text.replace("\r\n", "\n");
            w_new = new.replace("\r\n", "\n");
            crlf = true;
        }
        let (hay_lines, hay_trailing) = split_lines_preserve_trailing(&work);
        let (old_lines, _) = split_lines_preserve_trailing(&w_old);
        let (new_lines, _) = split_lines_preserve_trailing(&w_new);

        // 级别 2：忽略行尾空白按行匹配
        let trim_hits = find_trim_end_matches(&hay_lines, &old_lines);
        if !trim_hits.is_empty() {
            if trim_hits.len() > 1 && !replace_all {
                return Err(format!(
                    "old_string 在 {rel} 中（忽略行尾空白后）出现 {} 次，不唯一：上下各多带几行上下文让它唯一，或置 replace_all=true 全部替换",
                    trim_hits.len()
                ));
            }
            let first_line = trim_hits[0] + 1;
            let mut result_lines: Vec<String> = Vec::with_capacity(hay_lines.len());
            let mut pos = 0usize;
            let mut count = 0usize;
            let targets: &[usize] = if replace_all {
                &trim_hits
            } else {
                &trim_hits[..1]
            };
            for &hit in targets {
                if hit < pos {
                    continue; // 避免重叠匹配
                }
                for &hl in &hay_lines[pos..hit] {
                    result_lines.push(hl.to_string());
                }
                for &nl in &new_lines {
                    result_lines.push(nl.to_string());
                }
                pos = hit + old_lines.len();
                count += 1;
            }
            for &hl in &hay_lines[pos..] {
                result_lines.push(hl.to_string());
            }
            let mut out = result_lines.join("\n");
            if hay_trailing && !out.is_empty() {
                out.push('\n');
            }
            let out = if crlf { out.replace('\n', "\r\n") } else { out };
            return Ok((out, count, first_line, MatchMode::TrimEnd));
        }

        // 级别 3：公共缩进归一化（多行且非 replace_all，唯一命中才生效）
        if !replace_all && old_lines.len() >= 2 {
            let indent_hits = find_indent_normalized_matches(&hay_lines, &old_lines);
            if indent_hits.len() == 1 {
                let hit = indent_hits[0];
                let window = &hay_lines[hit..hit + old_lines.len()];
                let target_indent_len = min_common_indent_bytes(window).unwrap_or(0);
                let sample_line = window
                    .iter()
                    .find(|l| !l.trim().is_empty())
                    .copied()
                    .unwrap_or("");
                let target_prefix = &sample_line[..target_indent_len.min(sample_line.len())];
                let reindented = reindent_replacement(&new_lines, &old_lines, target_prefix);

                let mut result_lines: Vec<String> = Vec::with_capacity(hay_lines.len());
                for &hl in &hay_lines[..hit] {
                    result_lines.push(hl.to_string());
                }
                result_lines.extend(reindented);
                for &hl in &hay_lines[hit + old_lines.len()..] {
                    result_lines.push(hl.to_string());
                }
                let mut out = result_lines.join("\n");
                if hay_trailing && !out.is_empty() {
                    out.push('\n');
                }
                let out = if crlf { out.replace('\n', "\r\n") } else { out };
                return Ok((out, 1, hit + 1, MatchMode::IndentNormalized));
            }
            if indent_hits.len() > 1 {
                return Err(format!(
                    "old_string 在 {rel} 中（按缩进归一化后）出现 {} 次，不唯一：上下各多带几行上下文让它唯一",
                    indent_hits.len()
                ));
            }
        }
    }

    Err(format!(
        "old_string 未命中 {rel}{}：old_string 必须与文件内容逐字一致（含缩进、空行与换行），先 read_file/read_page 取准确片段再试",
        near_line_hint(&work, old)
    ))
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

    #[test]
    fn read_file_adds_line_numbers_and_supports_slice() {
        let dir = std::env::temp_dir().join(format!("pawch-fs-lines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let content: String = (1..=12).map(|i| format!("line-{i}\n")).collect();
        std::fs::write(dir.join("n.txt"), &content).unwrap();

        let full = super::read_file(&dir, r#"{"path":"n.txt"}"#, 10_000, false).unwrap();
        assert!(
            full.contains(" 1| line-1") && full.contains("12| line-12"),
            "{full}"
        );

        let sliced = super::read_file(
            &dir,
            r#"{"path":"n.txt","start_line":3,"end_line":5}"#,
            10_000,
            false,
        )
        .unwrap();
        assert!(
            sliced.contains("第 3-5 行")
                && sliced.contains("3| line-3")
                && sliced.contains("5| line-5")
                && !sliced.contains("2| line-2"),
            "{sliced}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_file_supports_atomic_batch_and_preview() {
        let dir = std::env::temp_dir().join(format!("pawch-fs-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let orig = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\n";
        std::fs::write(dir.join("b.txt"), orig).unwrap();

        // 中间失败必须整批取消、磁盘零改动
        let err = edit_file(
            &dir,
            r#"{"path":"b.txt","edits":[{"old_string":"l2","new_string":"L2"},{"old_string":"nope","new_string":"X"}]}"#,
            false,
        )
        .unwrap_err();
        assert!(
            err.contains("原子批量编辑已取消") && err.contains("edits[1]"),
            "{err}"
        );
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), orig);

        // 全部成功则一次落盘并附带行号预览
        let ok = edit_file(
            &dir,
            r#"{"path":"b.txt","edits":[{"old_string":"l2","new_string":"L2"},{"old_string":"l7","new_string":"L7"}]}"#,
            false,
        )
        .unwrap();
        assert!(
            ok.contains("2 处替换") && ok.contains("2| L2") && ok.contains("7| L7"),
            "{ok}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("b.txt")).unwrap(),
            "l1\nL2\nl3\nl4\nl5\nl6\nL7\nl8\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_edit_detailed_supports_trim_end_and_indent_normalization() {
        // 级别 2：忽略行尾空白
        let text = "fn a() {  \n    let x = 1;\n}\n";
        let (out, count, line, mode) = super::apply_edit_detailed(
            text,
            "fn a() {\n    let x = 1;",
            "fn a() {\n    let x = 2;",
            false,
            "a.rs",
        )
        .unwrap();
        assert_eq!(mode, super::MatchMode::TrimEnd);
        assert_eq!((count, line), (1, 1));
        assert!(out.contains("let x = 2;"));

        // 级别 3：缩进归一化 + 自动对齐目标缩进
        let text2 = "mod m {\n    fn demo() {\n        let a = 1;\n        let b = 2;\n    }\n}\n";
        let (out2, count2, line2, mode2) = super::apply_edit_detailed(
            text2,
            "let a = 1;\nlet b = 2;",
            "let a = 10;\nlet b = 20;",
            false,
            "m.rs",
        )
        .unwrap();
        assert_eq!(mode2, super::MatchMode::IndentNormalized);
        assert_eq!((count2, line2), (1, 3));
        assert!(
            out2.contains("        let a = 10;\n        let b = 20;"),
            "{out2}"
        );
    }

    #[test]
    fn quick_syntax_diagnostic_catches_invalid_json_and_toml() {
        let json_path = std::path::Path::new("cfg.json");
        assert!(super::quick_syntax_diagnostic(json_path, r#"{"ok":true}"#).is_none());
        let je = super::quick_syntax_diagnostic(json_path, r#"{"ok": }"#).unwrap();
        assert!(je.contains("JSON 语法错误"), "{je}");

        let toml_path = std::path::Path::new("cfg.toml");
        assert!(super::quick_syntax_diagnostic(toml_path, "name = \"pawch\"\n").is_none());
        let te = super::quick_syntax_diagnostic(toml_path, "name = [unclosed").unwrap();
        assert!(te.contains("TOML 语法错误"), "{te}");

        // 非目标后缀直接跳过
        assert!(super::quick_syntax_diagnostic(std::path::Path::new("note.txt"), "{{{").is_none());
    }

    #[test]
    fn read_file_streams_line_range_for_files_over_2mb() {
        let dir = std::env::temp_dir().join(format!("pawch-big-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.log");
        // 写入 ~2.4 MB 文本（约 25,000 行）
        let mut buf = String::with_capacity(2_500_000);
        for i in 1..=25_000 {
            buf.push_str(&format!(
                "line-{i:05}-payload-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n"
            ));
        }
        assert!(buf.len() as u64 > super::READ_FILE_MAX_BYTES);
        std::fs::write(&path, &buf).unwrap();

        // 整读仍被 2MB 上限拦截
        let err = super::read_file(&dir, r#"{"path":"big.log"}"#, 12_000, false).unwrap_err();
        assert!(err.contains("上限 2MB"), "{err}");

        // 带 start_line/end_line 时流式读取目标区间成功
        let ok = super::read_file(
            &dir,
            r#"{"path":"big.log","start_line":12345,"end_line":12347}"#,
            12_000,
            false,
        )
        .unwrap();
        assert!(ok.contains("12345| line-12345-payload"), "{ok}");
        assert!(ok.contains("12347| line-12347-payload"), "{ok}");
        assert!(!ok.contains("line-12348"), "{ok}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
