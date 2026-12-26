//! 工作区切换与文件面板端点（files/file/changes/shell/picker）（自 server.rs 按域拆出）

use super::*;

/// @ 选择器的跳过名单（**故意**比文件面板 list_workspace_dir 多一个 `.agent`——
/// @ 是「挑个文件引用进对话」，项目记忆/影子仓库不该往里混；文件面板是「看项目
/// 结构」，特意让 `.agent` 可见（2026-10-30）。两边口径不同是有意的。）
const FILES_SKIP_DIRS: [&str; 9] = [
    ".git",
    ".agent",
    ".attachments",
    ".workbuddy",
    "node_modules",
    "target",
    "dist",
    "logs",
    "__pycache__",
];

/// 有界平铺遍历（@ 选择器/文件清单共用）：深度 12 层封顶防 junction 成环，
/// 符号链接不跟随（2026-10-08 修，口径见 list_workspace_files 注释）。
/// 每个文件经 `fmt` 生成清单字符串（主目录出相对路径，额外根出绝对路径）。
fn walk_files_bounded(
    root: &std::path::Path,
    files: &mut Vec<String>,
    sizes: &mut std::collections::HashMap<String, u64>,
    max: usize,
    fmt: &dyn Fn(&str, &std::path::Path) -> String,
) {
    let mut stack: Vec<(std::path::PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if files.len() >= max {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if files.len() >= max {
                break;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let p = e.path();
            let ft = e.file_type().ok();
            if ft.map(|t| t.is_symlink()).unwrap_or(false) {
                continue;
            }
            if ft.map(|t| t.is_dir()).unwrap_or(false) {
                if FILES_SKIP_DIRS.contains(&name.as_str()) || rel.matches('/').count() >= 12 {
                    continue;
                }
                stack.push((p, child_rel));
            } else {
                let key = fmt(&child_rel, &p);
                if let Ok(meta) = e.metadata() {
                    sizes.insert(key.clone(), meta.len());
                }
                files.push(key);
            }
        }
    }
}

/// GET /api/workspace/files —— 工作区文件路径列表（「@ 添加上下文」选择器数据源；有界遍历）。
/// 多文件夹项目（2026-11-04）：额外根里的文件也在清单里，用绝对路径引用（工具/预览都认）。
pub(super) async fn list_workspace_files() -> Json<Value> {
    const MAX_FILES: usize = 500;
    let ws = crate::tools::workspace_root();
    let mut files: Vec<String> = Vec::new();
    let mut sizes: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    walk_files_bounded(&ws, &mut files, &mut sizes, MAX_FILES, &|rel, _| {
        rel.to_string()
    });
    for root in crate::tools::workspace_extra_roots() {
        if files.len() >= MAX_FILES {
            break;
        }
        walk_files_bounded(&root, &mut files, &mut sizes, MAX_FILES, &|_rel, abs| {
            abs.display().to_string()
        });
    }
    files.sort();
    let truncated = files.len() >= MAX_FILES;
    Json(json!({ "files": files, "sizes": sizes, "truncated": truncated }))
}

/// GET /api/workspace/stat?path=xx —— 返回工作区单个文件的字节大小（供输入框引用文件芯片展示体积）。
pub(super) async fn stat_workspace_file(
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let rel = params
        .get("path")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    if rel.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 path" })),
        ));
    }
    let res = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        let p = crate::tools::resolve_workspace_path(&rel)?;
        let meta = std::fs::metadata(&p).map_err(|e| format!("读取文件信息失败: {e}"))?;
        if !meta.is_file() {
            return Err("不是文件".into());
        }
        Ok(meta.len())
    })
    .await;
    match res {
        Ok(Ok(size)) => Ok(Json(json!({ "ok": true, "size": size }))),
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, Json(json!({ "error": e })))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

/// GET /api/workspace/file?path=xx —— 读工作区文本文件内容（「预览」标签数据源；沿用 read_file 的越界防护与截断）
pub(super) async fn read_workspace_file(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err = |e: String| (StatusCode::BAD_REQUEST, Json(json!({ "error": e })));
    let path = params.get("path").map(|s| s.trim()).unwrap_or("");
    if path.is_empty() {
        return Err(err("缺少 path".into()));
    }
    let sandbox_cfg = (*state.sandbox_cfg).clone();
    let cpu_percent = crate::sandbox::SANDBOX_CPU_PERCENT; // 固定值（2026-10-06 撤可调项）
    let exec = crate::tools::ExecConfig {
        max_chars: 200_000,
        sandbox: sandbox_cfg,
        unsandboxed: false,
        fs_unconfined: false,
        cpu_percent,
        workspace: crate::tools::workspace_root(),
        cancel: None,
        ask: None,
    };
    match crate::tools::execute(&exec, "read_file", &json!({ "path": path }).to_string()).await {
        Ok(content) => Ok(Json(json!({ "ok": true, "content": content }))),
        Err(e) => Err(err(e)),
    }
}

/// GET /api/workspace/dir?path=xx —— 列工作区某个目录的**直接子项**（「项目文件」树面板数据源）：
/// 折叠/展开按需拉一层，不把整棵树铺开。path 缺省/空 = 工作区根。
/// 跳过 SKIP_DIRS 那批噪音目录；每类最多 500 项，超了带 truncated。
pub(super) async fn list_workspace_dir(
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    const MAX_ENTRIES: usize = 500;
    // 2026-10-30 真机实测「项目文件应该可以看到 .agent」：`.agent`（项目记忆 index/
    // AGENTS.md/影子仓库）从跳过名单里移出——那是用户自己的项目状态，不是构建噪声。
    // 其余仍是纯噪声/体量炸弹，继续跳过。
    const SKIP_DIRS: [&str; 8] = [
        ".git",
        ".attachments",
        ".workbuddy",
        "node_modules",
        "target",
        "dist",
        "logs",
        "__pycache__",
    ];
    let rel = params
        .get("path")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let dir = crate::tools::resolve_workspace_path(&rel)?;
        if !dir.is_dir() {
            return Err(format!("不是目录: {rel}"));
        }
        let rd = std::fs::read_dir(&dir).map_err(|e| format!("读取目录失败: {e}"))?;
        let mut dirs: Vec<String> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        let mut file_sizes: std::collections::HashMap<String, u64> =
            std::collections::HashMap::new();
        let mut truncated = false;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                if dirs.len() >= MAX_ENTRIES {
                    truncated = true;
                    continue;
                }
                dirs.push(name);
            } else {
                if files.len() >= MAX_ENTRIES {
                    truncated = true;
                    continue;
                }
                if let Ok(meta) = e.metadata() {
                    file_sizes.insert(name.clone(), meta.len());
                }
                files.push(name);
            }
        }
        dirs.sort();
        files.sort();
        // 多文件夹项目（2026-11-04）：根层把额外根也列出来（虚拟目录项，path 为绝对路径，
        // 面板展开时直接拿它当 path 再查本端点）。额外根的子层走同一个 resolve_workspace_path。
        let mut extra_roots: Vec<Value> = Vec::new();
        if rel.is_empty() {
            for r in crate::tools::workspace_extra_roots() {
                let name = r
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| r.display().to_string());
                extra_roots.push(json!({ "name": name, "path": r.display().to_string() }));
            }
        }
        Ok(json!({
            "ok": true,
            "dirs": dirs,
            "files": files,
            "file_sizes": file_sizes,
            "extra_roots": extra_roots,
            "truncated": truncated
        }))
    })
    .await;
    match res {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, Json(json!({ "error": e })))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

/// GET /api/workspace/raw?path=xx —— 原样直出工作区文件字节（图片预览用）。
/// 只给浏览器渲染，不解析成文本；工作区边界与 read_file 同一套硬拦，单文件上限 8MB。
/// 2026-11-14 加 Range 分段支持（206）：视频/音频标签 seek 靠它——没有 Range 响应
/// 时 WebView2 拖进度条无效（只能从头顺序播）；浏览器媒体栈总带 Range 头，所以
/// 大于 8MB 的音视频也能播（无 Range 的直开仍守 8MB 上限）。单片读取封顶 8MB，
/// 开放式区间（bytes=0-）按窗切，不整文件进内存。
pub(super) async fn read_workspace_raw(
    Query(params): Query<std::collections::HashMap<String, String>>,
    req_headers: axum::http::HeaderMap,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    const RANGE_CHUNK: u64 = 8 * 1024 * 1024;
    let path = params
        .get("path")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 path" })),
        ));
    }
    let range_header = req_headers
        .get(axum::http::header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let res = tokio::task::spawn_blocking(move || -> Result<RawReply, String> {
        let full = crate::tools::resolve_workspace_path(&path)?;
        let meta = std::fs::metadata(&full).map_err(|e| format!("读取失败: {e}"))?;
        if !meta.is_file() {
            return Err(format!("不是文件: {path}"));
        }
        let total = meta.len();
        let ext = full
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ct = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            "bmp" => "image/bmp",
            "ico" => "image/x-icon",
            "avif" => "image/avif",
            // 文档与媒体直出（预览面板内嵌渲染：PDF 走浏览器自带查看器、音视频走原生标签）
            "pdf" => "application/pdf",
            "mp4" | "m4v" => "video/mp4",
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "ogg" => "audio/ogg",
            "m4a" => "audio/mp4",
            "flac" => "audio/flac",
            _ => "application/octet-stream",
        };
        // 同源 XSS 防护（2026-10-08 修）：SVG 从应用源 Serve，用户点开 markdown 里的
        // raw 链接（同标签页导航）即执行其中脚本 → 可读 /api/settings、POST /api/shell。
        // CSP 禁脚本执行；<img> 内嵌走图片上下文，本来就不跑脚本，渲染不受影响。
        let csp = if ext == "svg" {
            Some("default-src 'none'; style-src 'unsafe-inline'; img-src data: *")
        } else {
            None
        };
        // Range 解析失败/没带 = 当无 Range 处理；start 越界 = 416
        match resolve_byte_range(range_header.as_deref(), total) {
            ByteRange::Valid(start, end) => {
                // 开放式区间按窗切：媒体栈拿到 206 会按需续要，不整文件进内存
                let end = end.min(start.saturating_add(RANGE_CHUNK - 1));
                let data = read_file_slice(&full, start, end)?;
                Ok(RawReply::Slice {
                    ct,
                    csp,
                    start,
                    end,
                    total,
                    data,
                })
            }
            ByteRange::Unsatisfiable => Ok(RawReply::RangeUnsatisfiable(total)),
            ByteRange::Absent => {
                if total > MAX_BYTES {
                    return Err(format!("文件过大（{} 字节，上限 8MB）", total));
                }
                let bytes = std::fs::read(&full).map_err(|e| format!("读取失败: {e}"))?;
                Ok(RawReply::Full {
                    ct,
                    csp,
                    data: bytes,
                })
            }
        }
    })
    .await;
    match res {
        Ok(Ok(reply)) => {
            use axum::http::{HeaderMap, HeaderValue};
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            );
            // 禁 MIME 嗅探：无扩展名/错扩展名的文件不能被浏览器当成 text/html 渲染
            headers.insert(
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            headers.insert(
                axum::http::header::ACCEPT_RANGES,
                HeaderValue::from_static("bytes"),
            );
            let status;
            match reply {
                RawReply::Full { ct, csp, data } => {
                    status = StatusCode::OK;
                    headers.insert(
                        axum::http::header::CONTENT_TYPE,
                        HeaderValue::from_static(ct),
                    );
                    if let Some(c) = csp {
                        headers.insert(
                            axum::http::header::CONTENT_SECURITY_POLICY,
                            HeaderValue::from_static(c),
                        );
                    }
                    Ok((status, headers, data).into_response())
                }
                RawReply::Slice {
                    ct,
                    csp,
                    start,
                    end,
                    total,
                    data,
                } => {
                    status = StatusCode::PARTIAL_CONTENT;
                    headers.insert(
                        axum::http::header::CONTENT_TYPE,
                        HeaderValue::from_static(ct),
                    );
                    if let Some(c) = csp {
                        headers.insert(
                            axum::http::header::CONTENT_SECURITY_POLICY,
                            HeaderValue::from_static(c),
                        );
                    }
                    headers.insert(
                        axum::http::header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes {start}-{end}/{total}"))
                            .unwrap_or(HeaderValue::from_static("bytes */*")),
                    );
                    Ok((status, headers, data).into_response())
                }
                RawReply::RangeUnsatisfiable(total) => {
                    headers.insert(
                        axum::http::header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{total}"))
                            .unwrap_or(HeaderValue::from_static("bytes */*")),
                    );
                    Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers, Vec::new()).into_response())
                }
            }
        }
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, Json(json!({ "error": e })))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

/// raw 端点的三种回复形态：整文件 200 / 区间 206 / 越界 416。
enum RawReply {
    Full {
        ct: &'static str,
        csp: Option<&'static str>,
        data: Vec<u8>,
    },
    Slice {
        ct: &'static str,
        csp: Option<&'static str>,
        start: u64,
        end: u64,
        total: u64,
        data: Vec<u8>,
    },
    RangeUnsatisfiable(u64),
}

/// Range 头解析结果：可用的闭区间 / start 越界（416）/ 没带或非法（按整发处理）。
enum ByteRange {
    Valid(u64, u64),
    Unsatisfiable,
    Absent,
}

/// 解析单段 Range（`bytes=a-b` / `bytes=a-` / `bytes=-n`），按 total 折算成闭区间。
/// 多段 Range 取第一段；解析不出来一律 Absent（当无 Range 整发，守 8MB 上限）。
fn resolve_byte_range(v: Option<&str>, total: u64) -> ByteRange {
    let Some(v) = v else { return ByteRange::Absent };
    let Some(spec) = v
        .trim()
        .strip_prefix("bytes=")
        .map(|s| s.split(',').next().unwrap_or("").trim())
    else {
        return ByteRange::Absent;
    };
    let Some((a, b)) = spec.split_once('-') else {
        return ByteRange::Absent;
    };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        // 后缀式：最后 N 字节；N ≥ total = 整个文件（RFC 9110）
        let Ok(n) = b.parse::<u64>() else {
            return ByteRange::Absent;
        };
        if n == 0 {
            return ByteRange::Absent;
        }
        if total == 0 {
            return ByteRange::Unsatisfiable;
        }
        match total.checked_sub(n) {
            Some(start) => ByteRange::Valid(start, total - 1),
            None => ByteRange::Valid(0, total - 1),
        }
    } else {
        let Ok(start) = a.parse::<u64>() else {
            return ByteRange::Absent;
        };
        if start >= total {
            return ByteRange::Unsatisfiable;
        }
        let end = if b.is_empty() {
            total - 1
        } else {
            match b.parse::<u64>() {
                Ok(e) => e.min(total - 1),
                Err(_) => return ByteRange::Absent,
            }
        };
        // bytes=10-5：末字节小于起点属不满足（RFC 9110；上限可越界，但不能反向）。
        // 不拦的话 read_file_slice 的 end-start 会下溢成超大分配（2026-12-01 审计）。
        if end < start {
            return ByteRange::Unsatisfiable;
        }
        ByteRange::Valid(start, end)
    }
}

/// 从文件第 start 字节起读到 end（含）——只把请求窗读进内存。
fn read_file_slice(full: &std::path::Path, start: u64, end: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    // 解析侧已拒绝 end < start，这里再兜一层：区间算术不许下溢成超大分配
    let len = end
        .checked_sub(start)
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| format!("非法字节区间: {start}-{end}"))?;
    let len = usize::try_from(len).map_err(|_| format!("区间过大: {start}-{end}"))?;
    let mut f = std::fs::File::open(full).map_err(|e| format!("读取失败: {e}"))?;
    f.seek(SeekFrom::Start(start))
        .map_err(|e| format!("读取失败: {e}"))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf)
        .map_err(|e| format!("读取失败: {e}"))?;
    Ok(buf)
}

/// GET /api/workspace/doc-slides?path=xx —— pptx 结构化分页（预览面板逐页渲染用）。
pub(super) async fn read_workspace_doc_slides(
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = params
        .get("path")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 path" })),
        ));
    }
    let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let full = crate::tools::resolve_workspace_path(&path).map_err(|e| e.to_string())?;
        let ext = full
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "pptx" {
            return Err(format!("只支持 pptx（这是 .{ext}）"));
        }
        crate::doctext::pptx_slides_json(&full).map_err(|e| e.to_string())
    })
    .await;
    match res {
        Ok(Ok(slides)) => {
            let v: Value = serde_json::from_str(&slides).unwrap_or_else(|_| json!([]));
            Ok(Json(json!({ "ok": true, "slides": v })))
        }
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, Json(json!({ "error": e })))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

#[derive(Deserialize)]
pub struct ShellReq {
    pub command: String,
    #[serde(default)]
    pub session_id: String,
}

/// GET /api/workspace/doc?path=xx —— Office 文档文本抽取（预览面板用）。
/// docx/pptx/xlsx/odt/ods/odp → 可读文本（doctext.rs，best-effort 去标签）；
/// 工作区边界与 raw 同一套硬拦，单文件上限 50MB（文档容器可以很大）。
pub(super) async fn read_workspace_doc(
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    const MAX_BYTES: u64 = 50 * 1024 * 1024;
    let path = params
        .get("path")
        .map(|s| s.trim())
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 path" })),
        ));
    }
    let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let full = crate::tools::resolve_workspace_path(&path).map_err(|e| e.to_string())?;
        let meta = std::fs::metadata(&full).map_err(|e| format!("读取失败: {e}"))?;
        if !meta.is_file() {
            return Err(format!("不是文件: {path}"));
        }
        if meta.len() > MAX_BYTES {
            return Err(format!("文件过大（{} 字节，上限 50MB）", meta.len()));
        }
        crate::doctext::extract(&full).map_err(|e| e.to_string())
    })
    .await;
    match res {
        Ok(Ok(text)) => Ok(Json(json!({ "ok": true, "text": text }))),
        Ok(Err(e)) => Err((StatusCode::BAD_REQUEST, Json(json!({ "error": e })))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )),
    }
}

/// POST /api/shell —— 终端面板：在沙箱内执行一条用户输入的命令（复用 shell 工具的沙箱与超时）
pub(super) async fn run_shell(
    State(state): State<AppState>,
    Json(req): Json<ShellReq>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let command = req.command.trim().to_string();
    if command.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "命令为空" })),
        ));
    }
    let sandbox_cfg = (*state.sandbox_cfg).clone();
    let cpu_percent = crate::sandbox::SANDBOX_CPU_PERCENT; // 固定值（2026-10-06 撤可调项）
    let ws = {
        let sid = req.session_id.trim();
        if !sid.is_empty()
            && let Some(f) = state.session.get(sid)
        {
            if let Some(wt) = f.worktree.as_ref()
                && std::path::Path::new(wt.path.trim()).is_dir()
            {
                std::path::PathBuf::from(wt.path.trim())
            } else {
                let sw = f.workspace.trim();
                if !sw.is_empty() && std::path::Path::new(sw).is_dir() {
                    std::path::PathBuf::from(sw)
                } else {
                    crate::tools::workspace_root()
                }
            }
        } else {
            crate::tools::workspace_root()
        }
    };
    let exec = crate::tools::ExecConfig {
        max_chars: 100_000,
        sandbox: sandbox_cfg,
        unsandboxed: false,
        fs_unconfined: false,
        cpu_percent,
        workspace: ws,
        cancel: None,
        ask: None,
    };
    match crate::tools::execute(&exec, "shell", &json!({ "command": command }).to_string()).await {
        Ok(output) => Ok(Json(json!({ "ok": true, "output": output }))),
        Err(e) => Ok(Json(json!({ "ok": false, "output": e }))),
    }
}

#[derive(Debug, Deserialize)]
pub struct WorkspaceRequest {
    pub path: String,
}

/// GET /api/workspace —— 当前工作区 + 最近列表。
pub(super) async fn get_workspace(State(state): State<AppState>) -> Json<Value> {
    let s = state.settings.read().unwrap_or_else(|e| e.into_inner());
    Json(json!({
        "current": crate::tools::workspace_root().display().to_string(),
        "recent": s.recent_workspaces,
    }))
}

/// 规范化工作区路径：Windows canonicalize 会加 `\\?\` 扩展前缀，显示与持久化都难看，剥掉。
pub(crate) fn canon_workspace(p: std::path::PathBuf) -> std::path::PathBuf {
    match p.canonicalize() {
        Ok(c) => {
            let s = c.display().to_string();
            match s.strip_prefix(r"\\?\") {
                Some(stripped) => std::path::PathBuf::from(stripped),
                None => c,
            }
        }
        Err(_) => p,
    }
}

/// 路径等价比较（Windows 大小写不敏感、斜杠方向与结尾分隔符归一）。
pub(super) fn same_workspace(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// 切换工作区（/api/workspace 与「打开会话」共用）：改全局根 → 记忆层热重开
/// → settings 持久化 + 最近列表 → MCP 同步 → 事件。调用方负责校验目录存在。
pub(crate) fn apply_workspace(state: &AppState, canon: &std::path::Path) -> Result<(), String> {
    // 持久化 + 最近列表（去重、新→旧、最多 8）：先落盘再改全局/内存状态，
    // 避免 save() 失败时内存与磁盘不一致。
    let cur = canon.display().to_string();
    // 2026-10-08 修：settings 写互斥（读-改-写整条链路持锁，防并发写者互覆盖）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    s.workspace = Some(cur.clone());
    s.recent_workspaces.retain(|w| *w != cur);
    s.recent_workspaces.insert(0, cur.clone());
    s.recent_workspaces.truncate(8);
    s.save().map_err(|e| e.to_string())?;
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
    let old = crate::tools::set_workspace_root(canon);
    // 后台异步预热新工作区代码索引（不阻塞切换响应，首次查询零等待）
    crate::db::code_index::spawn_warmup(canon.to_path_buf());
    // 工具插件注册表跟着工作区换：<新工作区>/plugins 的工具插件即刻可用，旧工作区的退场
    crate::plugin::wasm::rescan();
    // 记忆层重开：新项目的双层存储/index 登记/AGENTS.md 模板
    let new_mem = Arc::new(crate::memory::Memory::open(canon, &state.mem_cfg));
    new_mem.ensure_agents_template(canon);
    *state.memory.write().unwrap_or_else(|e| e.into_inner()) = new_mem.clone();
    state
        .memory_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(canon.to_path_buf(), new_mem);
    // 多文件夹项目（2026-11-04）：切到新项目，额外根跟着换（workspace_root 已在上面切换）
    crate::tools::sync_workspace_extra_from_settings(&s);
    // 存储一门/契约（027）：settings 变更即同步停用名单到工具插件（拒新调用）
    crate::plugin::wasm::set_disabled(&s.disabled_plugins);
    crate::mcp::sync_configs(&s.mcp_servers); // MCP 配置变更即同步管理器（幂等）
    // 开着的界面即时跟上：工作区/最近列表/项目名全来自 settings（前端 loadSettings 才有），
    // agent 经 settings 工具 action=workspace 切时不推这条，界面要重启才认新工作区。
    crate::server::ui_events::emit(json!({ "kind": "settings_changed", "keys": ["workspace"] }));
    observability::event(
        EventType::State,
        json!({ "kind": "workspace.switched", "from": old.display().to_string(), "to": cur }),
    );
    Ok(())
}

/// POST /api/workspace —— 切换工作区：校验目录存在 → 改全局根 → 记忆层热重开
/// （新项目 .agent/index/AGENTS.md 模板）→ settings 持久化 + 最近列表。
/// 进行中的任务不拦（前端流式期间禁用按钮）；切换只影响之后的工具调用。
pub(super) async fn set_workspace(
    State(state): State<AppState>,
    Json(req): Json<WorkspaceRequest>,
) -> (StatusCode, Json<Value>) {
    let path = req.path.trim();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "路径为空" })),
        );
    }
    let p = std::path::PathBuf::from(path);
    if !p.is_dir() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("目录不存在: {path}") })),
        );
    }
    let canon = canon_workspace(p);
    if let Err(e) = apply_workspace(&state, &canon) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        );
    }
    let recent = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .recent_workspaces
        .clone();
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "current": canon.display().to_string(), "recent": recent })),
    )
}

#[derive(Debug, Deserialize)]
pub struct FolderRequest {
    pub op: String,
    pub path: String,
}

/// canonical 后的父子包含判断（额外根的嵌套校验用）。
fn canon_contains(parent: &std::path::Path, child: &std::path::Path) -> bool {
    match (parent.canonicalize(), child.canonicalize()) {
        (Ok(p), Ok(c)) => c.starts_with(&p),
        _ => false,
    }
}

/// POST /api/workspace/folders —— 多文件夹项目（2026-11-04，对齐 ZCode）：
/// op=add 给当前项目添加额外根文件夹；op=remove 移除。
/// 额外根与主目录同权限参与文件工具/@ 引用/文件面板；git/产物/记忆/终端仍只在主目录。
pub(super) async fn workspace_folders(
    State(state): State<AppState>,
    Json(req): Json<FolderRequest>,
) -> (StatusCode, Json<Value>) {
    let err = |e: String| (StatusCode::BAD_REQUEST, Json(json!({ "error": e })));
    let path = req.path.trim().to_string();
    let cur = crate::tools::workspace_root();
    let key = cur.display().to_string();
    // settings 写互斥（读-改-写持锁，口径同 apply_workspace）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state
        .settings
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut folders: Vec<String> = s.workspace_folders.get(&key).cloned().unwrap_or_default();
    match req.op.as_str() {
        "add" => {
            let p = std::path::PathBuf::from(&path);
            if path.is_empty() || !p.is_dir() {
                return err(format!("目录不存在: {path}"));
            }
            let canon = canon_workspace(p);
            let canon_str = canon.display().to_string();
            if same_workspace(&canon_str, &key) {
                return err("这个目录就是项目主目录".into());
            }
            if folders.iter().any(|e| same_workspace(e, &canon_str)) {
                return err("这个文件夹已经在项目里".into());
            }
            // 嵌套检查：额外根与主目录/其他额外根不得互相包含——同一份文件从两个根
            // 进文件树会重复出现，守卫的「属于哪个根」口径也会混乱
            if canon_contains(&canon, &cur) {
                return err("这个文件夹包含项目主目录，不能加".into());
            }
            if canon_contains(&cur, &canon) {
                return err("这个文件夹在主目录里面，不用加".into());
            }
            for e in folders.iter() {
                let ep = std::path::PathBuf::from(e);
                if canon_contains(&canon, &ep) || canon_contains(&ep, &canon) {
                    return err(format!("与已有文件夹嵌套: {e}"));
                }
            }
            folders.push(canon_str.clone());
            folders.sort();
        }
        "remove" => {
            let before = folders.len();
            folders.retain(|e| !same_workspace(e, &path));
            if folders.len() == before {
                return err("这个文件夹不在项目里".into());
            }
        }
        _ => return err("未知 op，支持 add/remove".into()),
    }
    s.workspace_folders.insert(key, folders.clone());
    if let Err(e) = s.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        );
    }
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
    crate::tools::sync_workspace_extra_from_settings(&s);
    crate::server::ui_events::emit(
        json!({ "kind": "settings_changed", "keys": ["workspace_folders"] }),
    );
    observability::event(
        EventType::State,
        json!({ "kind": "workspace.folders_changed", "op": req.op, "path": path }),
    );
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "folders": folders })),
    )
}

/// POST /api/workspace/file —— UI 扩展写工作区文件（组件总线写操作；宿主侧已按 manifest
/// 权限 + 用户确认把关）。边界与工具的 write_file 一致：工作区内、512KB、原子写。
pub(super) async fn write_workspace_file(Json(req): Json<Value>) -> (StatusCode, Json<Value>) {
    let path = req
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let content = req
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少 path" })),
        );
    }
    if content.len() > 512 * 1024 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "内容过大（上限 512KB）" })),
        );
    }
    match crate::tools::write_workspace_relative(&path, &content) {
        Ok(bytes) => {
            observability::event(
                EventType::State,
                json!({ "kind": "ext.workspace_write", "path": path, "bytes": bytes }),
            );
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "path": path, "bytes": bytes })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

/// 选文件夹对话框的 owner 窗口句柄。
///
/// 对话框由 server 进程弹出，和壳窗口不是同一个进程：不设 owner 时它是后台进程
/// 自己创建的顶层窗口，Windows 的前台锁不许后台进程抢焦点，结果就落在应用窗口
/// 后面（真机实测「添加项目时弹出的文件资源管理器不在前台」）。rfd 的 Windows
/// 后端把 owner 原样传给 IFileDialog::Show(hwndOwner)——有 owner 的对话框由系统
/// 保证压在 owner 之上、随 owner 激活。
///
/// owner 取**当前前台窗口**：点按钮那一刻应用窗口就是前台，这也是跨进程能拿到的
/// 「用户正在看的窗口」（壳的 HWND 不归 server 管）。
#[cfg(windows)]
pub(super) struct OwnerWindow(windows_sys::Win32::Foundation::HWND);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for OwnerWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let hwnd = std::num::NonZeroIsize::new(self.0)
            .ok_or(raw_window_handle::HandleError::Unavailable)?;
        let raw = raw_window_handle::RawWindowHandle::Win32(
            raw_window_handle::Win32WindowHandle::new(hwnd),
        );
        // SAFETY: 句柄是刚取到的合法前台窗口；Win32 句柄不归 Rust 所有权管，
        // 只在下一次系统调用里用，不在这里释放。
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for OwnerWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawDisplayHandle::Windows(
            raw_window_handle::WindowsDisplayHandle::new(),
        );
        // SAFETY: WindowsDisplayHandle 是空标记（GDI 显示），不持有资源。
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(raw) })
    }
}

/// 当前前台窗口（拿不到返回 None = 退回不设 owner 的旧行为）。
#[cfg(windows)]
pub(super) fn dialog_owner() -> Option<OwnerWindow> {
    let hwnd = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    (hwnd != 0).then_some(OwnerWindow(hwnd))
}

/// 给 rfd 对话框绑 owner=前台应用窗口。不绑时后台进程弹的对话框会落在应用窗口后面
/// （见 OwnerWindow 注释）。数据页的导入/导出/迁移选择框统一走这里。
#[cfg(windows)]
pub(super) fn with_owner(dialog: rfd::FileDialog) -> rfd::FileDialog {
    match dialog_owner() {
        Some(owner) => dialog.set_parent(&owner),
        None => dialog,
    }
}

/// POST /api/workspace/picker —— 弹 Win 原生选文件夹窗口（rfd/IFileDialog），返回所选路径。
/// 用户取消时 canceled=true。对话框由本地 server 进程弹出，即系统原生窗口。
#[cfg(not(windows))]
pub(super) async fn pick_workspace() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({ "ok": false, "error": "当前平台（headless/unix）不支持原生文件夹选择弹窗" })),
    )
}

#[cfg(windows)]
pub(super) async fn pick_workspace() -> (StatusCode, Json<Value>) {
    let res = tokio::task::spawn_blocking(|| {
        let dialog = rfd::FileDialog::new();
        // 绑 owner=前台应用窗口，否则后台进程弹的对话框会落在应用窗口后面（见 OwnerWindow 注释）
        let dialog = match dialog_owner() {
            Some(owner) => dialog.set_parent(&owner),
            None => dialog,
        };
        dialog.pick_folder()
    })
    .await;
    match res {
        Ok(Some(path)) => {
            // Windows canonicalize 加 \\?\ 前缀难看；rfd 返回的是用户选择的原始路径，直接清洗
            let s = path.display().to_string();
            let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
            (StatusCode::OK, Json(json!({ "ok": true, "path": s })))
        }
        Ok(None) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "canceled": true })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

/// POST /api/workspace/remove —— 从侧边栏项目列表移除，并把这个工作区名下的会话一起删掉。
/// 目录本身不动（移除项目 ≠ 删文件夹）。会话必须跟着走：只移出列表的话，会话文件还在，
/// 侧栏会掉进「未分组」堆着一堆孤儿对话，看着像删了个寂寞（2026-11-05 口径：
/// 删工作区，那些会话就应该彻底消失）。
pub(super) async fn remove_workspace(
    State(state): State<AppState>,
    Json(req): Json<WorkspaceRequest>,
) -> (StatusCode, Json<Value>) {
    let path = req.path.trim();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "路径为空" })),
        );
    }
    // 2026-10-08 修：settings 写互斥（读-改-写整条链路持锁，防并发写者互覆盖）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state
        .settings
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    s.recent_workspaces.retain(|w| w != path);
    if let Err(e) = s.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        );
    }
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
    // 存储一门/契约（027）：settings 变更即同步停用名单到工具插件（拒新调用）
    crate::plugin::wasm::set_disabled(&s.disabled_plugins);
    crate::mcp::sync_configs(&s.mcp_servers); // MCP 配置变更即同步管理器（幂等）
    // 会话级联删除：归属按 same_workspace 比（规范化后精确相等，不做子目录扩张——
    // 子目录工作区是独立项目）。删除失败不拦整体，计数回报给前端/日志。
    let mut removed = 0usize;
    let mut failed = 0usize;
    for m in state.session.list() {
        if same_workspace(&m.workspace, path) {
            match state.session.delete(&m.id) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
    }
    observability::event(
        EventType::State,
        json!({ "kind": "workspace.removed", "path": path, "sessions_removed": removed, "sessions_failed": failed }),
    );
    (
        StatusCode::OK,
        Json(
            json!({ "ok": true, "recent": s.recent_workspaces, "sessions_removed": removed, "sessions_failed": failed }),
        ),
    )
}

/// 别名写入的纯部分（测试直达，不碰 save/广播）：路径先规范化再进表——侧栏渲染用的键是
/// settings 里规范化过的字符串（`workspaceAliases[path]` 精确匹配），模型随手写的正斜杠、
/// 大小写、尾分隔符对不上就会「改了却不显示」。空名 = 清除别名（回落目录名）。
/// 返回规范化后的键（调用方要拿去落日志/回报）。
pub(crate) fn alias_into(s: &mut Settings, path: &str, name: &str) -> String {
    let key = canon_workspace(std::path::PathBuf::from(path.trim()))
        .display()
        .to_string();
    let name = name.trim();
    if name.is_empty() {
        s.workspace_aliases.remove(&key);
    } else {
        s.workspace_aliases.insert(key.clone(), name.to_string());
    }
    key
}

/// 设置/清除工作区别名（侧边栏「重命名项目」与 agent 的 settings 工具 action=alias 共用）。
pub(crate) fn set_workspace_alias(state: &AppState, path: &str, name: &str) -> Result<(), String> {
    // 2026-10-08 修：settings 写互斥（读-改-写整条链路持锁，防并发写者互覆盖）
    let _w = state
        .settings_write
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut s = state
        .settings
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let key = alias_into(&mut s, path, name);
    let name = name.trim().to_string();
    s.save().map_err(|e| e.to_string())?;
    *state.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
    // 存储一门/契约（027）：settings 变更即同步停用名单到工具插件（拒新调用）
    crate::plugin::wasm::set_disabled(&s.disabled_plugins);
    crate::mcp::sync_configs(&s.mcp_servers); // MCP 配置变更即同步管理器（幂等）
    // 开着的界面即时跟上：侧栏项目名读 settings.workspace_aliases，不推这条事件，
    // agent/命令行改完落盘成功、界面还叫旧名，用户只能重启才看见（2026-10-05 真机实测）。
    crate::server::ui_events::emit(
        json!({ "kind": "settings_changed", "keys": ["workspace_aliases"] }),
    );
    observability::event(
        EventType::State,
        json!({ "kind": "workspace.aliased", "path": key, "name": name }),
    );
    Ok(())
}

/// POST /api/workspace/alias —— 侧边栏「重命名项目」：工作区显示别名；空名=清除别名。
pub(super) async fn alias_workspace(
    State(state): State<AppState>,
    Json(req): Json<WorkspaceAliasRequest>,
) -> (StatusCode, Json<Value>) {
    let path = req.path.trim();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "路径为空" })),
        );
    }
    if let Err(e) = set_workspace_alias(&state, path, &req.name) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        );
    }
    (StatusCode::OK, Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct WorkspaceAliasRequest {
    pub path: String,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TmpDir(std::path::PathBuf);
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(tag: &str) -> TmpDir {
        let p = std::env::temp_dir().join(format!("agent_alias_test_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("建临时目录");
        TmpDir(p)
    }

    /// 别名键必须规范化：模型/接口随手写的正斜杠、大小写、尾分隔符都得落到同一条键上，
    /// 否则「改了却不显示」（侧栏按 settings 里的规范化字符串精确匹配）——真机实测过。
    #[test]
    fn alias_path_variants_land_on_one_key() {
        let d = tmp("variants");
        let base = d.0.display().to_string();
        let mut s = Settings::default();

        let k1 = alias_into(&mut s, &base, "测试");
        let k2 = alias_into(&mut s, &base.replace('\\', "/"), "测试");
        let k3 = alias_into(&mut s, &format!("{base}\\"), "测试");
        let k4 = alias_into(&mut s, &base.to_uppercase(), "测试");

        assert_eq!(
            s.workspace_aliases.len(),
            1,
            "四种写法只能落一条键: {:?}",
            s.workspace_aliases
        );
        assert_eq!(k1, k2);
        assert_eq!(k1, k3);
        assert_eq!(k1, k4);
        assert_eq!(
            s.workspace_aliases.get(&k1).map(String::as_str),
            Some("测试")
        );
    }

    /// 空名 = 清除别名（回落显示文件夹名）；别的项目的别名不许被顺手抹掉。
    #[test]
    fn empty_name_clears_only_that_alias() {
        let a = tmp("a");
        let b = tmp("b");
        let mut s = Settings::default();
        let ka = alias_into(&mut s, &a.0.display().to_string(), "甲");
        let kb = alias_into(&mut s, &b.0.display().to_string(), "乙");

        alias_into(&mut s, &a.0.display().to_string(), "");

        assert!(
            !s.workspace_aliases.contains_key(&ka),
            "空名应清掉该项目的别名"
        );
        assert_eq!(s.workspace_aliases.len(), 1, "只清目标那一条");
        // 按 alias_into 返回的规范化键查，不拿原始路径比（CI 的 runner 路径
        // canonicalize 前后不一致，原始字符串当键会查空）
        assert_eq!(s.workspace_aliases.get(&kb).map(String::as_str), Some("乙"));
    }

    /// 目录已不在（移走/删了）也能起别名：规范化失败时原样用输入的路径当键，
    /// 侧栏最近列表里那条照样能改名（用户重命名时不会先校验目录存在）。
    #[test]
    fn missing_dir_still_gets_an_alias() {
        let gone = std::env::temp_dir()
            .join("agent_alias_test_does_not_exist_42")
            .display()
            .to_string();
        let mut s = Settings::default();
        let key = alias_into(&mut s, &gone, "搬走的项目");
        assert_eq!(key, gone);
        assert_eq!(
            s.workspace_aliases.get(&gone).map(String::as_str),
            Some("搬走的项目")
        );
    }

    /// 2026-10-08 修：SVG 直出必须带禁脚本的 CSP + nosniff——否则点开 markdown 里的
    /// raw 链接（同标签页导航）即执行 SVG 内脚本，可读 /api/settings、POST /api/shell。
    #[tokio::test]
    async fn raw_svg_gets_script_killing_csp_and_nosniff() {
        let dir = crate::tools::workspace_root().join(".p8-test-raw");
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(
            dir.join("x.svg"),
            "<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>",
        )
        .ok();
        let mut params = std::collections::HashMap::new();
        params.insert("path".to_string(), ".p8-test-raw/x.svg".to_string());
        let resp = read_workspace_raw(Query(params), axum::http::HeaderMap::new())
            .await
            .unwrap();
        let h = resp.headers();
        let csp = h
            .get(axum::http::header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok());
        assert!(
            csp.is_some_and(|c| c.contains("default-src 'none'")),
            "SVG 必须带禁脚本 CSP: {csp:?}"
        );
        assert_eq!(
            h.get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/svg+xml")
        );
        assert_eq!(
            h.get(axum::http::header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        // 非 SVG：nosniff 照带（禁 MIME 嗅探），但不加 CSP（不影响 PDF/音视频内嵌渲染）
        std::fs::write(dir.join("y.png"), [0x89, 0x50, 0x4e, 0x47]).ok();
        let mut p2 = std::collections::HashMap::new();
        p2.insert("path".to_string(), ".p8-test-raw/y.png".to_string());
        let resp2 = read_workspace_raw(Query(p2), axum::http::HeaderMap::new())
            .await
            .unwrap();
        assert!(
            resp2
                .headers()
                .get(axum::http::header::CONTENT_SECURITY_POLICY)
                .is_none(),
            "非 SVG 不加 CSP"
        );
        assert_eq!(
            resp2
                .headers()
                .get(axum::http::header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 2026-11-14 Range 分段：视频 seek 靠 206；开放式区间按窗切；越界 416；带 Range
    /// 不受 8MB 上限限制（媒体栈总带 Range，大视频也能播）。
    #[tokio::test]
    async fn raw_supports_byte_ranges_for_media_seek() {
        use axum::http::header;
        let dir = crate::tools::workspace_root().join(".p8-test-raw-range");
        std::fs::create_dir_all(&dir).ok();
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(dir.join("v.mp4"), &body).ok();
        let call = |rng: Option<&str>| {
            let mut p = std::collections::HashMap::new();
            p.insert("path".to_string(), ".p8-test-raw-range/v.mp4".to_string());
            let mut h = axum::http::HeaderMap::new();
            if let Some(r) = rng {
                h.insert(header::RANGE, axum::http::HeaderValue::from_str(r).unwrap());
            }
            async move { read_workspace_raw(Query(p), h).await.unwrap() }
        };

        // 开放式区间：206 + Content-Range + Accept-Ranges + 正确切片
        let resp = call(Some("bytes=100-")).await;
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        let cr = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cr.starts_with("bytes 100-"), "Content-Range: {cr}");
        assert!(resp.headers().get(header::ACCEPT_RANGES).is_some());
        let body_bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body_bytes, body[100..]);

        // 闭区间 + 后缀式
        let r = call(Some("bytes=10-19")).await;
        let b = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(b, body[10..20]);
        let r = call(Some("bytes=-5")).await;
        let b = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(b, body[body.len() - 5..]);

        // 越界 416 + 无 Range 守 8MB 上限语义不变（小文件 200）
        let r = call(Some("bytes=999999999-")).await;
        assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        let r = call(None).await;
        assert_eq!(r.status(), StatusCode::OK);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 2026-12-01 审计：bytes=10-5 不能回绕成超大分配（旧实现 end-start 下溢）。
    #[test]
    fn byte_range_rejects_reversed_bounds() {
        assert!(matches!(
            resolve_byte_range(Some("bytes=10-5"), 100),
            ByteRange::Unsatisfiable
        ));
        assert!(matches!(
            resolve_byte_range(Some("bytes=0-0"), 100),
            ByteRange::Valid(0, 0)
        ));
        assert!(matches!(
            resolve_byte_range(Some("bytes=0-9"), 100),
            ByteRange::Valid(0, 9)
        ));
        assert!(matches!(
            resolve_byte_range(Some("bytes=-10"), 100),
            ByteRange::Valid(90, 99)
        ));
        assert!(matches!(
            resolve_byte_range(Some("bytes=200-300"), 100),
            ByteRange::Unsatisfiable
        ));
    }
}
