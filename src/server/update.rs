//! 版本更新（2026-11-12）：检查 GitHub Release、下载安装包（直连失败走镜像）、
//! SHA256 校验、静默覆盖安装并重启。
//!
//! 安装包是程序本体，用户数据不在这里：升级只覆盖安装目录，数据目录由指针带着走。
//! 下载线路测速打的是源码包替身，不碰安装包地址（那条地址到达跳转就计一次下载）。

use axum::{Json, http::StatusCode};
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const API_URL: &str = "https://api.github.com/repos/pumu21600-boop/Pawch-Agent/releases/latest";
/// GitHub API 走这个镜像（ghfast 对 api.github.com 返回 403，实测 gh-proxy 可以）
const API_MIRROR: &str = "https://gh-proxy.com/";
/// 测速替身：该 tag 的源码包。GitHub 只给**上传的 Release 资产**计下载数，自动生成的
/// 源码包不在其列——探测绝不能碰安装包的下载地址：到达跳转的请求哪怕被拒也会 +1
/// （2026-12-06 实测，带 Range 的请求被 CDN 回 501 仍计数，经镜像同样计数）。
const ARCHIVE_URL: &str = "https://github.com/pumu21600-boop/Pawch-Agent/archive/refs/tags";
/// 安装包下载的镜像前缀（顺序即自动模式顺序；可用 PAWCH_GITHUB_MIRROR 覆盖）
const MIRROR_DEFS: &[(&str, &str, &str)] = &[
    ("ghfast", "ghfast.top", "https://ghfast.top/"),
    ("gh-proxy", "gh-proxy.com", "https://gh-proxy.com/"),
    ("ghproxy-net", "ghproxy.net", "https://ghproxy.net/"),
    ("moeyy", "github.moeyy.xyz", "https://github.moeyy.xyz/"),
    ("ghproxy-cc", "ghproxy.cc", "https://ghproxy.cc/"),
    ("llkk", "gh.llkk.cc", "https://gh.llkk.cc/"),
    ("ghproxy-cn", "ghproxy.cn", "https://ghproxy.cn/"),
    (
        "gitproxy-click",
        "gitproxy.click",
        "https://gitproxy.click/",
    ),
    (
        "ghproxy-imciel",
        "ghproxy.imciel.com",
        "https://ghproxy.imciel.com/",
    ),
    ("gh-monlor", "gh.monlor.com", "https://gh.monlor.com/"),
    ("gh-proxy-org", "gh-proxy.org", "https://gh-proxy.org/"),
    ("gh-nxnow", "gh.nxnow.top", "https://gh.nxnow.top/"),
    ("ghproxy-link", "ghproxy.link", "https://ghproxy.link/"),
    ("gh-proxy-net", "gh-proxy.net", "https://gh-proxy.net/"),
];
const USER_AGENT: &str = "pawch-agent-updater";
/// 测速结果缓存时长：同一安装包在这段时间内重复测速直接回缓存，不再发一轮请求
const PROBE_TTL: Duration = Duration::from_secs(600);
/// 测速替身的取样上限：拿到这么多字节或过了这么久就断开（不为测速下完整包）
const PROBE_SAMPLE_BYTES: u64 = 128 * 1024;
const PROBE_SAMPLE_WINDOW: Duration = Duration::from_millis(1500);

fn mirror_defs() -> Vec<(String, String, String)> {
    if let Ok(m) = std::env::var("PAWCH_GITHUB_MIRROR") {
        let m = m.trim();
        if !m.is_empty() {
            let prefix = if m.ends_with('/') {
                m.to_string()
            } else {
                format!("{m}/")
            };
            return vec![("custom".to_string(), "自定义镜像".to_string(), prefix)];
        }
    }
    MIRROR_DEFS
        .iter()
        .map(|(id, label, prefix)| (id.to_string(), label.to_string(), prefix.to_string()))
        .collect()
}

fn mirrors() -> Vec<String> {
    mirror_defs()
        .into_iter()
        .map(|(_, _, prefix)| prefix)
        .collect()
}

fn client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("建 HTTP 客户端失败: {e}"))
}

#[derive(Clone)]
struct Asset {
    name: String,
    url: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone)]
struct Release {
    /// Release 的完整 tag（带 v），拼测速替身地址用
    tag: String,
    version: String,
    page_url: String,
    notes: String,
    setup: Asset,
    checksums_url: Option<String>,
    via_mirror: bool,
}

fn parse_version(s: &str) -> (u64, u64, u64) {
    let s = s.trim().trim_start_matches('v');
    let mut it = s.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

fn is_newer(latest: &str, current: &str) -> bool {
    parse_version(latest) > parse_version(current)
}

fn pick_asset(v: &Value, pred: impl Fn(&str) -> bool) -> Option<Asset> {
    let arr = v.get("assets")?.as_array()?;
    for a in arr {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if !pred(name) {
            continue;
        }
        return Some(Asset {
            name: name.to_string(),
            url: a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            size: a.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
            digest: a
                .get("digest")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
        });
    }
    None
}

async fn fetch_release_uncached() -> Result<Release, String> {
    let c = client(Duration::from_secs(15))?;
    let mut urls = vec![API_URL.to_string()];
    urls.push(format!("{API_MIRROR}{API_URL}"));
    let mut last_err = String::new();
    for (i, url) in urls.iter().enumerate() {
        match c
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => {
                let via_mirror = i > 0;
                let v: Value = r
                    .json()
                    .await
                    .map_err(|e| format!("解析 Release 失败: {e}"))?;
                let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("");
                if tag.is_empty() {
                    last_err = "Release 里没有 tag_name".into();
                    continue;
                }
                let setup = pick_asset(&v, |n| {
                    n.starts_with("Pawch-Agent-Setup-") && n.ends_with(".exe")
                })
                .ok_or("Release 里没有安装包资产")?;
                let checksums = pick_asset(&v, |n| n == "SHA256SUMS").map(|a| a.url);
                return Ok(Release {
                    tag: tag.to_string(),
                    version: tag.trim_start_matches('v').to_string(),
                    page_url: v
                        .get("html_url")
                        .and_then(|x| x.as_str())
                        .unwrap_or("https://github.com/pumu21600-boop/Pawch-Agent/releases")
                        .to_string(),
                    notes: v
                        .get("body")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(4000)
                        .collect(),
                    setup,
                    checksums_url: checksums,
                    via_mirror,
                });
            }
            Ok(r) => last_err = format!("HTTP {}", r.status()),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("检查更新失败：{last_err}"))
}

static CHECK_CACHE: Mutex<Option<(Instant, Value)>> = Mutex::new(None);

/// GET /api/update/check —— 查最新 Release（60 秒缓存，避免刷接口限流）。
pub(super) async fn update_check() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if let Ok(g) = CHECK_CACHE.lock()
        && let Some((at, v)) = g.as_ref()
        && at.elapsed() < Duration::from_secs(60)
    {
        return Ok(Json(v.clone()));
    }
    let rel = fetch_release_uncached()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))))?;
    let current = env!("CARGO_PKG_VERSION");
    let out = json!({
        "ok": true,
        "current": current,
        "latest": rel.version,
        "has_update": is_newer(&rel.version, current),
        "page_url": rel.page_url,
        "notes": rel.notes,
        "asset_name": rel.setup.name,
        "asset_size": rel.setup.size,
        "via_mirror": rel.via_mirror,
    });
    if let Ok(mut g) = CHECK_CACHE.lock() {
        *g = Some((Instant::now(), out.clone()));
    }
    Ok(Json(out))
}

#[derive(Clone, Serialize)]
struct MirrorProbe {
    id: String,
    label: String,
    url: String,
    direct: bool,
    available: bool,
    latency_ms: Option<u64>,
    speed_bps: Option<u64>,
    error: Option<String>,
}

/// 测速替身地址：该 tag 的源码包。测速只允许拼这个地址——安装包的下载地址一旦出现在
/// 测速里就会刷高 GitHub 的下载计数（见 ARCHIVE_URL 的说明）。
fn probe_url(tag: &str) -> String {
    format!("{ARCHIVE_URL}/{tag}.zip")
}

/// 替身必须是 zip（魔数 PK\x03\x04）。镜像失效时常回一个 200 的网页，靠文件头挡掉。
fn probe_body_is_zip(head: &[u8]) -> bool {
    head.starts_with(b"PK\x03\x04")
}

async fn probe_one(id: String, label: String, url: String, direct: bool) -> MirrorProbe {
    use futures_util::StreamExt;
    let started = Instant::now();
    let result: Result<(u64, u64), String> = async {
        let c = client(Duration::from_secs(9))?;
        let r = c.get(&url).send().await.map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status()));
        }
        let latency = started.elapsed().as_millis() as u64;
        let mut stream = r.bytes_stream();
        let mut bytes = 0u64;
        let mut head = Vec::new();
        let mut first_byte: Option<Instant> = None;
        loop {
            if bytes >= PROBE_SAMPLE_BYTES {
                break;
            }
            // 首字节之前最多等到「现在 + 取样窗口」；首字节之后从首字节起算——
            // 源码包要 GitHub 现生成，这段等待属于延迟，不能算进速度
            let deadline = first_byte.unwrap_or_else(Instant::now) + PROBE_SAMPLE_WINDOW;
            match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), stream.next())
                .await
            {
                Ok(Some(Ok(b))) => {
                    first_byte.get_or_insert_with(Instant::now);
                    bytes += b.len() as u64;
                    if head.len() < 4 {
                        let take = (4 - head.len()).min(b.len());
                        head.extend_from_slice(&b[..take]);
                    }
                }
                Ok(Some(Err(e))) => return Err(e.to_string()),
                Ok(None) => break,
                Err(_) => break,
            }
        }
        if bytes == 0 {
            return Err("无数据".to_string());
        }
        if !probe_body_is_zip(&head) {
            return Err("返回的不是文件".to_string());
        }
        let secs = first_byte
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0)
            .max(0.05);
        Ok((latency, (bytes as f64 / secs) as u64))
    }
    .await;
    match result {
        Ok((latency, speed)) => MirrorProbe {
            id,
            label,
            url,
            direct,
            available: true,
            latency_ms: Some(latency),
            speed_bps: Some(speed),
            error: None,
        },
        Err(e) => MirrorProbe {
            id,
            label,
            url,
            direct,
            available: false,
            latency_ms: None,
            speed_bps: None,
            error: Some(e),
        },
    }
}

/// 测速结果缓存（key = tag + 安装包名）：缓存期内重复测速直接回上一次结果，不再发一轮请求
static PROBE_CACHE: Mutex<Option<(Instant, String, Vec<MirrorProbe>)>> = Mutex::new(None);
/// 同一时刻只跑一轮测速：并发点进来、排到后面的请求直接吃缓存
static PROBE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn probe_cached(key: &str) -> Option<Vec<MirrorProbe>> {
    let g = PROBE_CACHE.lock().ok()?;
    let (at, k, v) = g.as_ref()?;
    (k == key && at.elapsed() < PROBE_TTL).then(|| v.clone())
}

/// GET /api/update/probe —— 并发探测各下载线路（延迟/速度/可用性）。
/// 打的是源码包替身、不碰安装包地址；结果缓存 PROBE_TTL。前端只在用户点「测速」时调，不自动触发。
pub(super) async fn update_probe() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let release = fetch_release_uncached()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))))?;
    let key = format!("{}|{}", release.tag, release.setup.name);
    let out = |mirrors: &[MirrorProbe]| {
        Json(json!({
            "ok": true,
            "asset_name": release.setup.name,
            "asset_size": release.setup.size,
            "mirrors": mirrors,
        }))
    };
    if let Some(m) = probe_cached(&key) {
        return Ok(out(&m));
    }
    let _run = PROBE_LOCK.lock().await;
    if let Some(m) = probe_cached(&key) {
        return Ok(out(&m));
    }
    let target = probe_url(&release.tag);
    let mut futs = Vec::new();
    for (id, label, prefix) in mirror_defs() {
        futs.push(probe_one(id, label, format!("{prefix}{target}"), false));
    }
    futs.push(probe_one(
        "direct".to_string(),
        "GitHub 直连".to_string(),
        target,
        true,
    ));
    let mut mirrors = join_all(futs).await;
    mirrors.sort_by(|a, b| {
        b.available
            .cmp(&a.available)
            .then_with(|| b.speed_bps.unwrap_or(0).cmp(&a.speed_bps.unwrap_or(0)))
    });
    if let Ok(mut g) = PROBE_CACHE.lock() {
        *g = Some((Instant::now(), key, mirrors.clone()));
    }
    Ok(out(&mirrors))
}

#[derive(Clone, Serialize, Default)]
struct DlState {
    running: bool,
    done: bool,
    error: Option<String>,
    bytes: u64,
    total: u64,
    path: Option<String>,
    verified: bool,
    version: String,
    used_mirror: bool,
    /// 下载代际：取消/新下载都换一代，旧任务的后写一律忽略
    #[serde(skip)]
    generation: u64,
}

static DL: Mutex<Option<DlState>> = Mutex::new(None);
static DL_GEN: AtomicU64 = AtomicU64::new(0);
const CANCEL_MSG: &str = "下载已取消";

fn set_dl_for(generation: u64, f: impl FnOnce(&mut DlState)) {
    if let Ok(mut g) = DL.lock()
        && let Some(st) = g.as_mut()
        && st.generation == generation
    {
        f(st);
    }
}

fn is_cancelled(generation: u64) -> bool {
    DL_GEN.load(Ordering::SeqCst) != generation
}

/// 取消等待：100ms 粒度检查代际，下载任务在 await 点及时退出。
async fn wait_cancel(generation: u64) {
    while !is_cancelled(generation) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn set_dl(f: impl FnOnce(&mut DlState)) {
    if let Ok(mut g) = DL.lock() {
        let st = g.get_or_insert_with(DlState::default);
        f(st);
    }
}

fn get_dl() -> DlState {
    DL.lock().ok().and_then(|g| g.clone()).unwrap_or_default()
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("读安装包失败: {e}"))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读安装包失败: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// 从 SHA256SUMS 文本里取指定文件名的 hash。
fn sums_lookup(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let hash = it.next()?;
        let file = it.next()?.trim_start_matches('*');
        if file == name && hash.len() == 64 {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn fetch_checksum(release: &Release) -> Option<String> {
    let url = release.checksums_url.as_ref()?;
    let c = client(Duration::from_secs(20)).ok()?;
    let mut urls = vec![url.clone()];
    for m in mirrors() {
        urls.push(format!("{m}{url}"));
    }
    for u in urls {
        if let Ok(r) = c.get(&u).send().await
            && r.status().is_success()
            && let Ok(t) = r.text().await
            && let Some(h) = sums_lookup(&t, &release.setup.name)
        {
            return Some(h);
        }
    }
    None
}

async fn download_to(
    url: &str,
    dest: &Path,
    total_hint: u64,
    generation: u64,
) -> Result<(), String> {
    use futures_util::StreamExt;
    use std::io::Write;
    let c = client(Duration::from_secs(900))?;
    // 镜像可能“连上了但永远不给数据”：响应头 20s 超时、每块数据 20s 无进展就换下一个源
    let send = tokio::time::timeout(Duration::from_secs(20), c.get(url).send());
    let r = tokio::select! {
        _ = wait_cancel(generation) => return Err(CANCEL_MSG.into()),
        res = send => match res {
            Ok(r) => r.map_err(|e| e.to_string())?,
            Err(_) => return Err("下载源 20 秒没有响应".into()),
        },
    };
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    let total = r.content_length().unwrap_or(total_hint);
    set_dl_for(generation, |s| {
        s.total = total;
        s.bytes = 0;
    });
    let mut f = std::fs::File::create(dest).map_err(|e| format!("建临时文件失败: {e}"))?;
    let mut stream = r.bytes_stream();
    loop {
        let next = tokio::select! {
            _ = wait_cancel(generation) => return Err(CANCEL_MSG.into()),
            res = tokio::time::timeout(Duration::from_secs(20), stream.next()) => match res {
                Ok(v) => v,
                Err(_) => return Err("下载源 20 秒没有数据".into()),
            },
        };
        let Some(chunk) = next else { break };
        let b = chunk.map_err(|e| format!("下载中断: {e}"))?;
        f.write_all(&b).map_err(|e| format!("写安装包失败: {e}"))?;
        let n = b.len() as u64;
        set_dl_for(generation, |s| s.bytes += n);
    }
    f.flush().map_err(|e| format!("写安装包失败: {e}"))?;
    Ok(())
}

/// POST /api/update/download —— 后台下载最新安装包 + SHA256 校验。
/// body 可带 `{ "mirror": "<probe id>" }`：选中线路优先，失败仍自动回退其它源。
pub(super) async fn update_download(
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if get_dl().running {
        return Ok(Json(
            json!({ "ok": true, "started": false, "reason": "already running" }),
        ));
    }
    let selected = req
        .get("mirror")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let release = fetch_release_uncached()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))))?;
    let dest_dir = crate::config::data_root().join("cache").join("updates");
    std::fs::create_dir_all(&dest_dir).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("建下载目录失败: {e}") })),
        )
    })?;
    // 上次进程被停/崩溃留下的 .part 清掉（当前没有在跑的下载；running 已在上面拦过）
    if let Ok(entries) = std::fs::read_dir(&dest_dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let dest = dest_dir.join(&release.setup.name);
    // 每代下载用独立 .part：取消后旧任务清理不会误删新任务的临时文件
    let generation = DL_GEN.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    let part = dest.with_file_name(format!("{}.{generation}.part", release.setup.name));
    set_dl(|s| {
        *s = DlState {
            running: true,
            total: release.setup.size,
            version: release.version.clone(),
            generation,
            ..DlState::default()
        }
    });
    tokio::spawn(async move {
        let mut used_mirror = false;
        let mut last_err = String::new();
        let mut ok = false;
        let mut cancelled = false;
        // 选中线路优先；未指定/自动时直连优先（镜像普遍不稳，避免先等 8 个镜像超时）
        let mut sources: Vec<(bool, String)> = Vec::new();
        if selected == "direct" || selected.is_empty() {
            sources.push((false, release.setup.url.clone()));
        } else if let Some((_, _, prefix)) = mirror_defs().iter().find(|(id, _, _)| id == &selected)
        {
            sources.push((true, format!("{prefix}{}", release.setup.url)));
        }
        for (id, _, prefix) in mirror_defs() {
            if id != selected {
                sources.push((true, format!("{prefix}{}", release.setup.url)));
            }
        }
        if selected != "direct" && !selected.is_empty() {
            sources.push((false, release.setup.url.clone()));
        }
        for (is_mirror, u) in sources.iter() {
            used_mirror = *is_mirror;
            match download_to(u, &part, release.setup.size, generation).await {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => {
                    last_err = e;
                    if is_cancelled(generation) {
                        cancelled = true;
                        break;
                    }
                }
            }
        }
        if cancelled || is_cancelled(generation) {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(CANCEL_MSG.into());
            });
            return;
        }
        if !ok {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(format!("下载失败：{last_err}"));
            });
            return;
        }
        if is_cancelled(generation) {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(CANCEL_MSG.into());
            });
            return;
        }
        let expected = match release.setup.digest.as_deref() {
            Some(d) => d.trim().trim_start_matches("sha256:").to_ascii_lowercase(),
            None => fetch_checksum(&release).await.unwrap_or_default(),
        };
        if is_cancelled(generation) {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(CANCEL_MSG.into());
            });
            return;
        }
        let actual = match sha256_file(&part) {
            Ok(h) => h,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                set_dl_for(generation, |s| {
                    s.running = false;
                    s.error = Some(e);
                });
                return;
            }
        };
        if is_cancelled(generation) {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(CANCEL_MSG.into());
            });
            return;
        }
        let verified = !expected.is_empty() && expected == actual;
        if !verified {
            let _ = std::fs::remove_file(&part);
            set_dl_for(generation, |s| {
                s.running = false;
                s.error = Some(if expected.is_empty() {
                    "拿不到官方 SHA256，拒绝自动安装（请手动下载）".into()
                } else {
                    "SHA256 校验失败，安装包已删除".into()
                });
            });
            return;
        }
        let _ = std::fs::rename(&part, &dest);
        set_dl_for(generation, |s| {
            s.running = false;
            s.done = true;
            s.verified = true;
            s.path = Some(dest.display().to_string());
            s.used_mirror = used_mirror;
        });
    });
    Ok(Json(json!({ "ok": true, "started": true })))
}

/// POST /api/update/cancel —— 取消正在进行的下载；旧任务在下一个 await 点退出。
pub(super) async fn update_cancel() -> Json<Value> {
    let new_gen = DL_GEN.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    let mut cancelled = false;
    if let Ok(mut g) = DL.lock()
        && let Some(st) = g.as_mut()
        && st.running
    {
        st.running = false;
        st.error = Some(CANCEL_MSG.into());
        st.generation = new_gen;
        cancelled = true;
    }
    Json(json!({ "ok": true, "cancelled": cancelled }))
}

/// GET /api/update/progress —— 下载进度（前端 400ms 轮询）。
pub(super) async fn update_progress() -> Json<Value> {
    Json(json!(get_dl()))
}

/// 不可信文本 → PowerShell 表达式（Base64 运行时解码）：弯引号不会截断字面量。
fn ps_quote(p: &Path) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(p.display().to_string().as_bytes());
    format!("([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}')))")
}

/// POST /api/update/install —— 停服务 → 静默覆盖安装 → 重启壳。
pub(super) async fn update_install() -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let st = get_dl();
    let Some(path) = st.path.clone().filter(|_| st.done && st.verified) else {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "安装包还没下载/校验完成" })),
        ));
    };
    let setup = PathBuf::from(path);
    if !setup.is_file() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "安装包文件不存在" })),
        ));
    }
    let install = crate::config::app_root();
    let data = crate::config::data_root();
    let exe = std::env::current_exe().unwrap_or_else(|_| install.join("pawch-agent.exe"));
    let script = format!(
        "$env:PAWCH_AGENT_DATA_DIR = {data_q}; \
         Remove-Item Env:AGENT_DATA_DIR -ErrorAction SilentlyContinue; \
         Start-Sleep -Milliseconds 900; \
         & {exe_q} stop | Out-Null; \
         Start-Sleep -Milliseconds 800; \
         Get-Process -Name 'Pawch Agent' -ErrorAction SilentlyContinue | Stop-Process -Force; \
         $setupArgs = '--silent --install-dir \"' + {install_q} + '\" --data-dir \"' + {data_q} + '\" --no-launch'; \
         Start-Process -FilePath {setup_q} -ArgumentList $setupArgs -Wait; \
         $shell = Join-Path {install_q} 'Pawch Agent.exe'; \
         if (Test-Path -LiteralPath $shell) {{ Start-Process -FilePath $shell -WorkingDirectory {install_q} }}",
        data_q = ps_quote(&data),
        exe_q = ps_quote(&exe),
        setup_q = ps_quote(&setup),
        install_q = ps_quote(&install),
    );
    spawn_ps(&script).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("启动安装失败: {e}") })),
        )
    })?;
    Ok(Json(json!({ "ok": true, "restarting": true })))
}

fn spawn_ps(script: &str) -> Result<(), String> {
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let stamp = std::process::id();
    let path = std::env::temp_dir().join(format!("pawch-update-{stamp}.ps1"));
    let log = std::env::temp_dir().join(format!("pawch-update-{stamp}.log"));
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    std::fs::write(&path, bytes).map_err(|e| format!("写更新脚本失败: {e}"))?;
    let out = std::fs::File::create(&log).map_err(|e| format!("建更新日志失败: {e}"))?;
    let err = out
        .try_clone()
        .map_err(|e| format!("复制日志句柄失败: {e}"))?;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&path)
        .stdout(out)
        .stderr(err)
        .creation_flags(0x0800_0000)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 PowerShell 失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("1.3.1", "1.3.0"));
        assert!(is_newer("v1.4.0", "1.3.9"));
        assert!(!is_newer("1.3.0", "1.3.0"));
        assert!(!is_newer("1.2.9", "1.3.0"));
    }

    #[test]
    fn sums_lookup_matches_binary_and_star() {
        let t = "abc  file-a\n".to_string() + &"d".repeat(64) + " *Pawch-Agent-Setup-1.3.0.exe\n";
        assert_eq!(
            sums_lookup(&t, "Pawch-Agent-Setup-1.3.0.exe"),
            Some("d".repeat(64))
        );
        assert_eq!(sums_lookup(&t, "other"), None);
    }

    #[test]
    fn probe_never_targets_release_assets() {
        // 测速替身只能是源码包：安装包的下载地址到达跳转就被 GitHub 记一次下载
        let url = probe_url("v1.7.2");
        assert_eq!(
            url,
            "https://github.com/pumu21600-boop/Pawch-Agent/archive/refs/tags/v1.7.2.zip"
        );
        assert!(!url.contains("/releases/download/"));
        for (_, _, prefix) in mirror_defs() {
            assert!(!prefix.contains("/releases/download/"));
        }
    }

    #[test]
    fn probe_body_rejects_html_and_exe() {
        assert!(probe_body_is_zip(b"PK\x03\x04\x14\x00"));
        assert!(!probe_body_is_zip(b"<!DOCTYPE html>"));
        assert!(!probe_body_is_zip(b"MZ\x90\x00"));
        assert!(!probe_body_is_zip(b"P"));
    }
}
