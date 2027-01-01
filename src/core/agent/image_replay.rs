//! 图片的稳定引用与请求期重放（2026-11-30 P1）。
//!
//! 背景：工具截图/用户图片附件原来只以内联 base64 活在**当轮**内存里，落盘快照
//! 把图剥成文字——下一个用户轮从会话文件重建时，从第一张图那条消息起整段前缀
//! 与上一轮发出去的不一致，提示缓存全 miss（安卓/浏览器会话实测新用户轮只剩
//! 1–2%）。
//!
//! 现在分两步：
//! 1. **落盘留引用**：工具截图在回填那一刻把「发给模型的那一份字节」写入
//!    `<ws>/.attachments/tool-<safe>-<16位十六进制哈希>.png`（`safe` 截断 40 字符），消息上挂 `tool_images:[{path,mime}]`；
//!    用户图片附件本来就有 `attachments:[{name,mime,size,path}]`，直接复用。
//! 2. **请求期重放**：每轮组装请求时，把**最近 N 张**（`[context] replay_images`）
//!    图片按原顺序重新内联成同样的 data URI，更早的保持文字。这样「已发送过的
//!    历史」尽量跨轮逐字节一致（窗口内），同时不让几十上百张旧图把上下文撑爆。
//!
//! 窗口边界是刻意取舍：超过 N 张的会话，跨轮前缀仍会在第一张窗口外图片处断开，
//! 这是 token 成本与缓存命中之间的硬约束（全量重放最稳但上下文/费用爆炸）。

use std::collections::HashMap;
use std::path::Path;

use super::*;

/// 消息上的工具截图引用字段（只在内存/会话文件里，网关发送前按协议白名单剥掉，
/// OpenAI/Responses/Anthropic/Gemini 四套适配器都不会把它发给端点）。
pub(crate) const TOOL_IMAGES: &str = "tool_images";

/// 一张图片引用（会话文件里只存路径，不存字节）。
struct ImageRef {
    path: String,
    mime: String,
}

/// 工具截图落盘：写「发给模型的那一份字节」，返回工作区相对路径。
///
/// 文件名带内容哈希：同名 call id（中转/ mock 常复用 call-1）不会互相覆盖，
/// 相同字节重复截图也只落一份。失败返回 None（调用方按旧行为只留文字，不阻断）。
pub(crate) fn persist_tool_image(ws: &Path, call_id: &str, b64: &str) -> Option<String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    // FNV-1a：一次性的落盘哈希，几 MB 的图也就几毫秒
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let safe: String = call_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let safe = if safe.trim_matches('_').is_empty() {
        "shot".to_string()
    } else {
        safe
    };
    let rel = format!(".attachments/tool-{safe}-{h:016x}.png");
    let full = ws.join(&rel);
    if !full.exists() {
        std::fs::create_dir_all(full.parent()?).ok()?;
        // 工具截图同样不该被 `git add .` 带进仓库
        crate::server::chat::ensure_attachments_ignored(ws);
        std::fs::write(&full, &bytes).ok()?;
    }
    Some(rel)
}

/// 消息上的图片引用列表：tool 看 `tool_images`，user 看 `attachments` 里的图片。
fn image_refs(m: &Value) -> Vec<ImageRef> {
    let role = m.get("role").and_then(Value::as_str).unwrap_or("");
    let mut out = Vec::new();
    match role {
        "tool" => {
            if let Some(arr) = m.get(TOOL_IMAGES).and_then(Value::as_array) {
                for r in arr {
                    if let (Some(path), Some(mime)) = (
                        r.get("path").and_then(Value::as_str),
                        r.get("mime").and_then(Value::as_str),
                    ) {
                        out.push(ImageRef {
                            path: path.to_string(),
                            mime: mime.to_string(),
                        });
                    }
                }
            }
        }
        "user" => {
            if let Some(arr) = m.get("attachments").and_then(Value::as_array) {
                for a in arr {
                    let mime = a.get("mime").and_then(Value::as_str).unwrap_or("");
                    let Some(path) = a.get("path").and_then(Value::as_str) else {
                        continue;
                    };
                    if mime.starts_with("image/") && !path.is_empty() {
                        out.push(ImageRef {
                            path: path.to_string(),
                            mime: mime.to_string(),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// 只允许工作区内的 `.attachments/` 相对路径（会话文件是本地的，但不给路径穿越开口子）。
fn safe_rel(rel: &str) -> bool {
    rel.starts_with(".attachments/")
        && !rel.contains("..")
        && !rel.contains(':')
        && !rel.contains('\\')
        && rel.len() > ".attachments/".len()
}

/// 读文件并编码成 data URI（同一轮内同路径只读一次）。
fn data_uri(ws: &Path, r: &ImageRef, cache: &mut HashMap<String, String>) -> Option<String> {
    if !safe_rel(&r.path) {
        return None;
    }
    if let Some(u) = cache.get(&r.path) {
        return Some(u.clone());
    }
    let bytes = std::fs::read(ws.join(&r.path)).ok()?;
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let uri = format!("data:{};base64,{}", r.mime, b64);
    cache.insert(r.path.clone(), uri.clone());
    Some(uri)
}

/// 请求期重放：把 `msgs[start..]` 里最近 `max_images` 张图片引用重新内联。
///
/// - 只处理 content 还是**字符串**的消息（数组 = 本轮刚生成/已水合，原样保留）。
/// - 窗口按「从最新往回数」计算，每轮独立；图片文件缺失或路径不合法就跳过该张。
/// - `vision=false` 时关闭全部图片重放（工具截图与用户图片都不重放，看不到图的模型不白占上下文）。
pub(crate) fn hydrate_images(
    msgs: &mut [Value],
    ws: &Path,
    max_images: usize,
    vision: bool,
    start: usize,
) {
    if max_images == 0 || !vision || msgs.len() <= start {
        return;
    }
    // 1) 从最新往回数预算，记下 (消息下标 → 窗口内的引用下标)
    let mut budget = max_images;
    let mut active: HashMap<usize, Vec<usize>> = HashMap::new();
    for mi in (start..msgs.len()).rev() {
        if budget == 0 {
            break;
        }
        let refs = image_refs(&msgs[mi]);
        for ri in (0..refs.len()).rev() {
            if budget == 0 {
                break;
            }
            active.entry(mi).or_default().push(ri);
            budget -= 1;
        }
    }
    if active.is_empty() {
        return;
    }
    // 2) 逐条水合（引用下标按原顺序排列，图片块顺序与首次发送一致）
    let mut cache: HashMap<String, String> = HashMap::new();
    for (mi, mut ris) in active {
        ris.sort_unstable();
        let Some(text) = msgs[mi].get("content").and_then(Value::as_str) else {
            continue;
        };
        let refs = image_refs(&msgs[mi]);
        let mut parts = vec![json!({ "type": "text", "text": text })];
        let mut added = 0usize;
        for ri in ris {
            let Some(r) = refs.get(ri) else { continue };
            if let Some(uri) = data_uri(ws, r, &mut cache) {
                parts.push(json!({ "type": "image_url", "image_url": { "url": uri } }));
                added += 1;
            }
        }
        if added > 0 {
            msgs[mi]["content"] = json!(parts);
        }
    }
    // try_event：单测里也会直接调本函数（logger 未初始化时不该 panic）
    observability::try_event(
        EventType::State,
        json!({ "kind": "media.replayed", "messages": msgs.len(), "limit": max_images }),
    );
}

/// 单次发往模型的内联媒体总预算上限（40 MiB，与 `/api/chat` 40 MB body 限额协同）。
pub(crate) const MAX_INLINE_MEDIA_BYTES: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MediaCaps {
    pub vision: bool,
    pub audio: bool,
    pub video: bool,
    /// 为 true 时严格按模型能力标记降级不支持的媒体；测试未配置能力时可设为 false 只走 40 MiB 预算。
    pub enforce_caps: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MediaBudgetStats {
    pub total_bytes_before: usize,
    pub total_bytes_after: usize,
    pub degraded_unsupported: usize,
    pub evicted_budget: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    Image,
    Audio,
    Video,
}

impl MediaKind {
    fn cn(self) -> &'static str {
        match self {
            MediaKind::Image => "图片",
            MediaKind::Audio => "音频",
            MediaKind::Video => "视频",
        }
    }
}

fn protocol_can_carry(proto: crate::gateway::Protocol, kind: MediaKind) -> bool {
    use crate::gateway::Protocol;
    matches!(
        (proto, kind),
        (_, MediaKind::Image)
            | (
                Protocol::OpenAiCompletions | Protocol::OpenAiResponses | Protocol::GoogleGemini,
                MediaKind::Audio
            )
            | (
                Protocol::OpenAiCompletions | Protocol::GoogleGemini,
                MediaKind::Video
            )
    )
}

fn decoded_base64_len(raw: &str) -> usize {
    let trimmed = raw.trim();
    let payload = if let Some(idx) = trimmed.find(";base64,") {
        &trimmed[idx + 8..]
    } else if trimmed.starts_with("data:") {
        match trimmed.find(',') {
            Some(idx) => &trimmed[idx + 1..],
            None => trimmed,
        }
    } else {
        trimmed
    };
    let n = payload.as_bytes();
    let pad = n.iter().rev().take_while(|&&c| c == b'=').count();
    ((n.len() / 4) * 3).saturating_sub(pad.min(2))
}

fn inspect_media_part(part: &Value) -> Option<(MediaKind, usize)> {
    match part.get("type").and_then(Value::as_str)? {
        "image_url" => {
            let url = part.pointer("/image_url/url").and_then(Value::as_str)?;
            let bytes = if url.starts_with("data:") {
                decoded_base64_len(url)
            } else {
                0
            };
            Some((MediaKind::Image, bytes))
        }
        "input_image" => {
            let url = part.get("image_url").and_then(Value::as_str)?;
            let bytes = if url.starts_with("data:") {
                decoded_base64_len(url)
            } else {
                0
            };
            Some((MediaKind::Image, bytes))
        }
        "input_audio" => {
            let data = part.pointer("/input_audio/data").and_then(Value::as_str)?;
            Some((MediaKind::Audio, decoded_base64_len(data)))
        }
        "audio_url" => {
            let url = part.pointer("/audio_url/url").and_then(Value::as_str)?;
            let bytes = if url.starts_with("data:") {
                decoded_base64_len(url)
            } else {
                0
            };
            Some((MediaKind::Audio, bytes))
        }
        "video_url" => {
            let url = part.pointer("/video_url/url").and_then(Value::as_str)?;
            let bytes = if url.starts_with("data:") {
                decoded_base64_len(url)
            } else {
                0
            };
            Some((MediaKind::Video, bytes))
        }
        _ => None,
    }
}

/// 取消息上按序对应的媒体落盘路径（来自 `tool_images` 或 `attachments`），供淘汰/降级占位文本引用。
fn media_paths_for_msg(msg: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(arr) = msg.get(TOOL_IMAGES).and_then(Value::as_array) {
        for r in arr {
            if let Some(p) = r.get("path").and_then(Value::as_str)
                && !p.trim().is_empty()
            {
                paths.push(p.trim().to_string());
            }
        }
    }
    if let Some(arr) = msg.get("attachments").and_then(Value::as_array) {
        for a in arr {
            let mime = a.get("mime").and_then(Value::as_str).unwrap_or("");
            if mime.starts_with("image/")
                || mime.starts_with("audio/")
                || mime.starts_with("video/")
            {
                if let Some(p) = a.get("path").and_then(Value::as_str)
                    && !p.trim().is_empty()
                {
                    paths.push(p.trim().to_string());
                } else if let Some(n) = a.get("name").and_then(Value::as_str)
                    && !n.trim().is_empty()
                {
                    paths.push(n.trim().to_string());
                }
            }
        }
    }
    paths
}

fn placeholder_part(kind: MediaKind, reason: &str, path: Option<&str>) -> Value {
    let text = match path {
        Some(p) if !p.is_empty() => {
            format!("[历史{}已因{}省略，原文件：{}]", kind.cn(), reason, p)
        }
        _ => format!("[历史{}已因{}省略]", kind.cn(), reason),
    };
    json!({ "type": "text", "text": text })
}

/// 发送前执行模型能力降级 + 40 MiB 内联媒体总预算管控（只改动外发请求副本，绝不动磁盘文件或 UI 历史）。
///
/// 规则：
/// 1. 先按模型能力（vision/audio/video）与协议支持把不支持的媒体块降级为短文本占位；
/// 2. 统计剩余内联媒体总字节数，未超 `max_bytes`（40 MiB）直接放行；
/// 3. 超限时锁定最新一条真实用户消息（`role == "user"` 且非 `model_only`）的附件优先保底：
///    - 若仅最新用户消息自身就超 `max_bytes`，立即返回错误且不发送请求；
///    - 否则先扣掉最新用户消息，再把其余消息的媒体块按「最新 → 最旧」顺序装入剩余预算，
///      装不下的历史媒体在外发副本中替换为带路径的短文本占位。
pub(crate) fn enforce_media_budget(
    msgs: &mut [Value],
    max_bytes: usize,
    caps: MediaCaps,
    proto: crate::gateway::Protocol,
) -> Result<MediaBudgetStats, String> {
    let mut stats = MediaBudgetStats::default();

    // 1) 统计降级前字节数，并按模型能力/协议先降级不支持的媒体块
    for msg in msgs.iter_mut() {
        let paths = media_paths_for_msg(msg);
        let Some(parts) = msg.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut media_ord = 0usize;
        for part in parts.iter_mut() {
            let Some((kind, bytes)) = inspect_media_part(part) else {
                continue;
            };
            stats.total_bytes_before = stats.total_bytes_before.saturating_add(bytes);
            let path = paths.get(media_ord).map(String::as_str);
            media_ord += 1;

            let supported_by_cap = if !caps.enforce_caps {
                true
            } else {
                match kind {
                    MediaKind::Image => caps.vision,
                    MediaKind::Audio => caps.audio,
                    MediaKind::Video => caps.video,
                }
            };
            let supported_by_proto = protocol_can_carry(proto, kind);
            if !supported_by_cap || !supported_by_proto {
                let reason = if !supported_by_cap {
                    "当前模型未启用该媒体解析能力"
                } else {
                    "当前 API 协议不支持该媒体格式"
                };
                *part = placeholder_part(kind, reason, path);
                stats.degraded_unsupported += 1;
            }
        }
    }

    // 2) 扫描剩余内联媒体块并计算总量
    struct MediaLoc {
        msg_idx: usize,
        part_idx: usize,
        media_ord: usize,
        kind: MediaKind,
        bytes: usize,
    }
    let mut locs: Vec<MediaLoc> = Vec::new();
    let mut remaining_total = 0usize;
    for (mi, msg) in msgs.iter().enumerate() {
        let Some(parts) = msg.get("content").and_then(Value::as_array) else {
            continue;
        };
        let mut media_ord = 0usize;
        for (pi, part) in parts.iter().enumerate() {
            if let Some((kind, bytes)) = inspect_media_part(part) {
                if bytes > 0 {
                    locs.push(MediaLoc {
                        msg_idx: mi,
                        part_idx: pi,
                        media_ord,
                        kind,
                        bytes,
                    });
                    remaining_total = remaining_total.saturating_add(bytes);
                }
                media_ord += 1;
            }
        }
    }

    if remaining_total <= max_bytes {
        stats.total_bytes_after = remaining_total;
        return Ok(stats);
    }

    // 3) 锁定最新一条真实用户消息（非 model_only）优先保底
    let latest_real_user = msgs.iter().rposition(|m| {
        m.get("role").and_then(Value::as_str) == Some("user")
            && !m
                .get("model_only")
                .and_then(Value::as_bool)
                .unwrap_or(false)
    });
    let latest_user_bytes: usize = latest_real_user
        .map(|u_idx| {
            locs.iter()
                .filter(|l| l.msg_idx == u_idx)
                .map(|l| l.bytes)
                .sum()
        })
        .unwrap_or(0);

    if latest_user_bytes > max_bytes {
        let mb = latest_user_bytes as f64 / (1024.0 * 1024.0);
        let limit_mb = max_bytes as f64 / (1024.0 * 1024.0);
        return Err(format!(
            "当前消息附带的媒体总大小约 {mb:.1} MiB，超过 {limit_mb:.0} MiB 单次请求上限，无法发送；请精简或压缩附件后重试。"
        ));
    }

    // 4) 预留最新真实用户消息，其余媒体按「最新 → 最旧」回填预算，装不下的淘汰
    let mut used = latest_user_bytes;
    let mut evict: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    for loc in locs.iter().rev() {
        if Some(loc.msg_idx) == latest_real_user {
            continue;
        }
        if used.saturating_add(loc.bytes) <= max_bytes {
            used = used.saturating_add(loc.bytes);
        } else {
            evict.insert((loc.msg_idx, loc.part_idx));
        }
    }

    // 5) 在外发副本里把淘汰块替换成带原文件路径的短文本占位
    for loc in &locs {
        if !evict.contains(&(loc.msg_idx, loc.part_idx)) {
            continue;
        }
        let paths = media_paths_for_msg(&msgs[loc.msg_idx]);
        let path = paths.get(loc.media_ord).map(String::as_str);
        if let Some(parts) = msgs[loc.msg_idx]
            .get_mut("content")
            .and_then(Value::as_array_mut)
            && let Some(slot) = parts.get_mut(loc.part_idx)
        {
            *slot = placeholder_part(loc.kind, "超过 40 MiB 媒体总预算", path);
            stats.evicted_budget += 1;
        }
    }
    stats.total_bytes_after = used;

    observability::try_event(
        EventType::State,
        json!({
            "kind": "media.budget_enforced",
            "bytes_before": stats.total_bytes_before,
            "bytes_after": stats.total_bytes_after,
            "max_bytes": max_bytes,
            "degraded_unsupported": stats.degraded_unsupported,
            "evicted_budget": stats.evicted_budget,
        }),
    );
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_ws(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "agent-imgreplay-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn b64(bytes: &[u8]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn persist_then_replay_is_byte_exact() {
        let ws = temp_ws("roundtrip");
        let raw = b"fake-png-bytes";
        let b64txt = b64(raw);
        let rel = persist_tool_image(&ws, "call/1", &b64txt).expect("应落盘");
        assert!(
            rel.starts_with(".attachments/tool-call_1-"),
            "call id 要净化并带哈希: {rel}"
        );
        let mut msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({
                "role":"tool","tool_call_id":"c1","content":"已截图",
                "tool_images":[{"path":rel,"mime":"image/png"}]
            }),
        ];
        hydrate_images(&mut msgs, &ws, 8, true, 1);
        let parts = msgs[1]["content"].as_array().expect("应水合成数组");
        assert_eq!(parts[0], json!({"type":"text","text":"已截图"}));
        assert_eq!(parts[1]["type"], json!("image_url"));
        assert_eq!(
            parts[1].pointer("/image_url/url").and_then(Value::as_str),
            Some(format!("data:image/png;base64,{b64txt}").as_str()),
            "重放必须是落盘那一份字节"
        );
        // 再跑一次（模拟下一轮）结果不变——同一份内容逐字节稳定
        let once = msgs[1]["content"].to_string();
        hydrate_images(&mut msgs, &ws, 8, true, 1);
        assert_eq!(msgs[1]["content"].to_string(), once, "重复水合不许变body");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn window_keeps_newest_and_leaves_older_text() {
        let ws = temp_ws("window");
        let mut msgs = vec![json!({"role":"system","content":"sys"})];
        for i in 0..3 {
            let rel = persist_tool_image(&ws, &format!("c{i}"), &b64(format!("img{i}").as_bytes()))
                .unwrap();
            msgs.push(json!({
                "role":"tool","tool_call_id":format!("c{i}"),"content":format!("图{i}"),
                "tool_images":[{"path":rel,"mime":"image/png"}]
            }));
        }
        hydrate_images(&mut msgs, &ws, 2, true, 1);
        assert_eq!(msgs[1]["content"], json!("图0"), "窗口外保持文字");
        assert!(msgs[2]["content"].is_array(), "倒数第二张在窗口内");
        assert!(msgs[3]["content"].is_array(), "最新一张在窗口内");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn missing_file_and_unsafe_path_are_skipped() {
        let ws = temp_ws("missing");
        let mut msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({"role":"tool","tool_call_id":"c1","content":"图","tool_images":[
                {"path":".attachments/nope.png","mime":"image/png"}
            ]}),
            json!({"role":"tool","tool_call_id":"c2","content":"穿越","tool_images":[
                {"path":"../../etc/passwd","mime":"image/png"}
            ]}),
        ];
        hydrate_images(&mut msgs, &ws, 8, true, 1);
        assert_eq!(msgs[1]["content"], json!("图"), "文件缺失不水合、不 panic");
        assert_eq!(msgs[2]["content"], json!("穿越"), "路径穿越一律拒绝");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn user_image_attachment_replays_and_non_image_ignored() {
        let ws = temp_ws("user-att");
        let raw = b"user-image";
        let rel = ".attachments/cat.png".to_string();
        std::fs::create_dir_all(ws.join(".attachments")).unwrap();
        std::fs::write(ws.join(&rel), raw).unwrap();
        let mut msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({
                "role":"user","content":"看图",
                "attachments":[
                    {"name":"cat.png","mime":"image/png","size":raw.len(),"path":rel},
                    {"name":"a.pdf","mime":"application/pdf","size":9,"path":".attachments/a.pdf"}
                ]
            }),
        ];
        hydrate_images(&mut msgs, &ws, 8, true, 1);
        let parts = msgs[1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "只重放图片附件，文档不内联");
        assert_eq!(
            parts[1].pointer("/image_url/url").and_then(Value::as_str),
            Some(format!("data:image/png;base64,{}", b64(raw)).as_str())
        );
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn vision_off_disables_replay() {
        let ws = temp_ws("novision");
        let rel = persist_tool_image(&ws, "c1", &b64(b"x")).unwrap();
        let mut msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({"role":"tool","tool_call_id":"c1","content":"图","tool_images":[{"path":rel,"mime":"image/png"}]}),
        ];
        hydrate_images(&mut msgs, &ws, 8, false, 1);
        assert_eq!(msgs[1]["content"], json!("图"), "看不了图的模型不内联");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn already_array_content_is_left_alone() {
        let ws = temp_ws("array");
        let mut msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({"role":"tool","tool_call_id":"c1","content":[
                {"type":"text","text":"本轮截图"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AAA"}}
            ],"tool_images":[{"path":".attachments/x.png","mime":"image/png"}]}),
        ];
        let before = msgs[1]["content"].to_string();
        hydrate_images(&mut msgs, &ws, 8, true, 1);
        assert_eq!(
            msgs[1]["content"].to_string(),
            before,
            "本轮刚生成的数组原样保留"
        );
        let _ = std::fs::remove_dir_all(&ws);
    }

    fn fake_img_part(bytes_len: usize) -> Value {
        let raw = vec![0u8; bytes_len];
        let uri = format!("data:image/png;base64,{}", b64(&raw));
        json!({ "type": "image_url", "image_url": { "url": uri } })
    }

    #[test]
    fn media_budget_degrades_unsupported_and_evicts_oldest_preserving_latest_user() {
        let mut msgs = vec![
            json!({
                "role": "user",
                "attachments": [{ "name": "old.png", "mime": "image/png", "path": ".attachments/old.png" }],
                "content": [
                    { "type": "text", "text": "旧图" },
                    fake_img_part(600),
                ]
            }),
            json!({
                "role": "tool",
                "tool_call_id": "t1",
                "tool_images": [{ "path": ".attachments/mid.png", "mime": "image/png" }],
                "content": [
                    { "type": "text", "text": "中图" },
                    fake_img_part(500),
                ]
            }),
            json!({
                "role": "user",
                "attachments": [{ "name": "new.png", "mime": "image/png", "path": ".attachments/new.png" }],
                "content": [
                    { "type": "text", "text": "新图" },
                    fake_img_part(600),
                ]
            }),
        ];
        // 预算 1200 字节：最新用户消息 600B 保底，剩余 600B 回填中图 500B（合计 1100B），淘汰最旧 600B
        let st = enforce_media_budget(
            &mut msgs,
            1200,
            MediaCaps {
                vision: true,
                audio: false,
                video: false,
                enforce_caps: true,
            },
            crate::gateway::Protocol::OpenAiCompletions,
        )
        .expect("应在保底前提下裁剪通过");
        assert_eq!(st.evicted_budget, 1);
        assert_eq!(st.total_bytes_after, 1100);
        // 最旧图片已被替换成含原路径的文本占位
        let old_p1 = &msgs[0]["content"][1];
        assert_eq!(old_p1["type"], json!("text"));
        assert!(
            old_p1["text"]
                .as_str()
                .unwrap()
                .contains(".attachments/old.png"),
            "{old_p1}"
        );
        // 中图与最新用户图完整保留
        assert_eq!(msgs[1]["content"][1]["type"], json!("image_url"));
        assert_eq!(msgs[2]["content"][1]["type"], json!("image_url"));
    }

    #[test]
    fn media_budget_errors_when_latest_user_alone_exceeds_limit() {
        let mut msgs = vec![json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "超大附件" },
                fake_img_part(2000),
            ]
        })];
        let err = enforce_media_budget(
            &mut msgs,
            1000,
            MediaCaps {
                vision: true,
                audio: false,
                video: false,
                enforce_caps: true,
            },
            crate::gateway::Protocol::OpenAiCompletions,
        )
        .unwrap_err();
        assert!(err.contains("超过"), "{err}");
    }

    #[test]
    fn media_budget_degrades_by_model_capability_before_counting() {
        let mut msgs = vec![json!({
            "role": "user",
            "attachments": [{ "name": "pic.png", "mime": "image/png", "path": ".attachments/pic.png" }],
            "content": [
                { "type": "text", "text": "看图" },
                fake_img_part(5000),
            ]
        })];
        // 模型未开 vision，即使 5000 > 1000 也会先按能力降级为文本占位，不再报错
        let st = enforce_media_budget(
            &mut msgs,
            1000,
            MediaCaps {
                vision: false,
                audio: false,
                video: false,
                enforce_caps: true,
            },
            crate::gateway::Protocol::OpenAiCompletions,
        )
        .expect("降级后总媒体 0 字节应通过");
        assert_eq!(st.degraded_unsupported, 1);
        assert_eq!(st.total_bytes_after, 0);
        assert_eq!(msgs[0]["content"][1]["type"], json!("text"));
    }
}
