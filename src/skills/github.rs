//! GitHub Skill 仓拉取、四级发现、缓存与整夹安全导入。

use super::{
    global_skills_root, is_symlink, list, parse_frontmatter, set_fm_name, sync_desc, valid_name,
};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GithubSkillSpec {
    pub owner: String,
    pub repo: String,
    pub branch: Option<String>,
    /// 技能所在目录路径（不含首尾 `/`；仓库根目录为空串）
    pub dir: String,
    /// 目标文件名（通常为 `SKILL.md`）
    pub file: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GithubSkillPreview {
    pub name: String,
    pub description: String,
    pub rel_dir: String,
    pub files: usize,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GithubInspectResult {
    pub cache_id: String,
    pub source: String,
    pub source_url: String,
    pub skills: Vec<GithubSkillPreview>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GithubInstalledSkill {
    pub name: String,
    pub dir: String,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GithubBatchImportResult {
    pub installed: Vec<GithubInstalledSkill>,
    pub count: usize,
    pub source_url: String,
}

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredGithubSkill {
    pub name: String,
    pub description: String,
    pub rel_dir: String,
    pub abs_dir: PathBuf,
    pub files: usize,
    pub priority: u8,
    pub depth: usize,
}

struct CachedGithubScan {
    temp_dir: PathBuf,
    created: std::time::Instant,
    source_url: String,
    skills: Vec<DiscoveredGithubSkill>,
}

static GITHUB_SCAN_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, CachedGithubScan>>,
> = std::sync::OnceLock::new();

fn github_scan_cache()
-> &'static std::sync::Mutex<std::collections::HashMap<String, CachedGithubScan>> {
    GITHUB_SCAN_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn sweep_github_scan_cache() {
    let Ok(mut map) = github_scan_cache().lock() else {
        return;
    };
    let ttl = std::time::Duration::from_secs(600);
    let expired: Vec<String> = map
        .iter()
        .filter(|(_, v)| v.created.elapsed() > ttl)
        .map(|(k, _)| k.clone())
        .collect();
    for k in expired {
        if let Some(old) = map.remove(&k) {
            let _ = fs::remove_dir_all(&old.temp_dir);
        }
    }
    // 最多保留 4 份未过期缓存，防止临时目录堆积
    while map.len() >= 4 {
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| v.created)
            .map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            if let Some(old) = map.remove(&k) {
                let _ = fs::remove_dir_all(&old.temp_dir);
            }
        } else {
            break;
        }
    }
}

fn raw_github_url(owner: &str, repo: &str, branch: &str, dir: &str, file: &str) -> String {
    if dir.is_empty() {
        format!("https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{file}")
    } else {
        format!("https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{dir}/{file}")
    }
}

const MAX_GITHUB_SKILL_BYTES: usize = 2 * 1024 * 1024;
const MAX_GITHUB_ZIP_BYTES: usize = 30 * 1024 * 1024;
const MAX_GITHUB_ZIP_ENTRIES: usize = 20_000;
const MAX_GITHUB_UNCOMPRESSED_BYTES: u64 = 250 * 1024 * 1024;
const MAX_SKILL_DIR_FILES: usize = 2000;

/// 解析 `tar -tvf` 单行清单里的大小与路径，做解压前 Zip Bomb / Zip Slip 预检。
pub(super) fn check_zip_listing_safe(listing: &str) -> Result<(usize, u64), String> {
    let mut entries = 0usize;
    let mut total_bytes = 0u64;
    for raw in listing.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        entries += 1;
        if entries > MAX_GITHUB_ZIP_ENTRIES {
            return Err("仓库归档文件条目过多，已拒绝解压".into());
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // 标准 bsdtar / GNU tar `-tvf` 输出：perms links owner group size month day time name
        // 其中 index 4 是字节大小（index 1..3 是 links/uid/gid）
        let size = tokens
            .get(4)
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        total_bytes = total_bytes.saturating_add(size);
        if total_bytes > MAX_GITHUB_UNCOMPRESSED_BYTES {
            return Err("仓库归档解压后体积超过 250 MB 上限，已拒绝解压".into());
        }
        if let Some(entry_path) = tokens.last().copied()
            && (entry_path.starts_with('/')
                || entry_path.starts_with('\\')
                || entry_path.split(['/', '\\']).any(|seg| seg == ".."))
        {
            return Err("仓库归档包含非法路径，已拒绝解压".into());
        }
    }
    Ok((entries, total_bytes))
}

fn check_zip_archive_safe(zip_path: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new("tar");
    cmd.arg("-tvf").arg(zip_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("无法预检归档清单: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("归档预检失败: {}", stderr.trim()));
    }
    let listing = String::from_utf8_lossy(&out.stdout);
    check_zip_listing_safe(&listing)?;
    Ok(())
}

/// 兼容带 `/` 的分支名（如 `release/v2`）：首项按单段分支，后续最多再试 2 级斜杠拼入分支。
pub(super) fn branch_dir_candidates(spec: &GithubSkillSpec) -> Vec<(Option<String>, String)> {
    let Some(ref br) = spec.branch else {
        return vec![(None, spec.dir.clone())];
    };
    let mut out = vec![(Some(br.clone()), spec.dir.clone())];
    if spec.dir.is_empty() {
        return out;
    }
    let parts: Vec<&str> = spec.dir.split('/').filter(|s| !s.is_empty()).collect();
    for k in 1..=parts.len().min(2) {
        let ext_branch = format!("{br}/{}", parts[..k].join("/"));
        let rest_dir = parts[k..].join("/");
        out.push((Some(ext_branch), rest_dir));
    }
    out
}

/// 统计与整夹拷贝时跳过的非技能构建/元目录。
fn is_copy_skip_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git" | ".github" | "node_modules" | "target" | "dist"
    )
}

/// 某目录内查找大小写不敏感的 `SKILL.md`（拒绝符号链接）。
fn find_skill_md_in_dir(dir: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if is_symlink(&p) || !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str())
            && name.eq_ignore_ascii_case("SKILL.md")
        {
            return Some(p);
        }
    }
    None
}

/// 统计目录内普通文件数（跳过 `.git` 与符号链接，封顶 `MAX_SKILL_DIR_FILES`）。
fn count_dir_files(dir: &Path) -> usize {
    fn walk(d: &Path, count: &mut usize) {
        if *count >= MAX_SKILL_DIR_FILES || is_symlink(d) {
            return;
        }
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if *count >= MAX_SKILL_DIR_FILES {
                return;
            }
            let p = e.path();
            if is_symlink(&p) {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str())
                && is_copy_skip_dir(name)
            {
                continue;
            }
            if p.is_dir() {
                walk(&p, count);
            } else if p.is_file() {
                *count += 1;
            }
        }
    }
    let mut n = 0;
    walk(dir, &mut n);
    n
}

fn rel_path_slash(base: &Path, target: &Path) -> String {
    target
        .strip_prefix(base)
        .unwrap_or(target)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 将清单里的相对路径安全解析到 `base` 内部（拒绝绝对路径、`..` 逃逸与符号链接）。
fn resolve_manifest_subpath(base: &Path, raw: &str) -> Option<PathBuf> {
    let cleaned = raw.trim().replace('\\', "/");
    if cleaned.is_empty() {
        return None;
    }
    let stripped = cleaned.trim_start_matches("./").trim_start_matches('/');
    if cleaned.starts_with('/') || cleaned.contains(':') {
        return None;
    }
    let mut out = base.to_path_buf();
    for seg in stripped.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if seg == ".." {
            return None;
        }
        out.push(seg);
        if is_symlink(&out) {
            return None;
        }
    }
    let canon_base = fs::canonicalize(base).ok()?;
    let canon_out = fs::canonicalize(&out).ok()?;
    if !canon_out.starts_with(&canon_base) {
        return None;
    }
    Some(out)
}

/// 将一个包含 SKILL.md 的目录构造成候选技能。
fn build_discovered_skill(
    scan_root: &Path,
    skill_dir: &Path,
    skill_md: &Path,
    priority: u8,
    fallback_repo_name: &str,
) -> Option<DiscoveredGithubSkill> {
    if is_symlink(skill_dir) || is_symlink(skill_md) {
        return None;
    }
    let content = fs::read_to_string(skill_md).ok()?;
    if content.trim().is_empty() {
        return None;
    }
    let (fm_name, fm_desc, _) = parse_frontmatter(&content);
    let rel_dir = rel_path_slash(scan_root, skill_dir);
    let folder_name = if rel_dir.is_empty() {
        fallback_repo_name
    } else {
        skill_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(fallback_repo_name)
    };
    let name = fm_name
        .as_deref()
        .map(sanitize_skill_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| sanitize_skill_name(folder_name));
    if name.is_empty() || valid_name(&name).is_err() {
        return None;
    }
    let depth = if rel_dir.is_empty() {
        0
    } else {
        rel_dir.split('/').count()
    };
    Some(DiscoveredGithubSkill {
        name,
        description: fm_desc.unwrap_or_default(),
        rel_dir,
        abs_dir: skill_dir.to_path_buf(),
        files: count_dir_files(skill_dir),
        priority,
        depth,
    })
}

/// 在 `dir` 下递归搜寻 SKILL.md（命中技能目录后不再向该技能内部深挖，深度上限 `max_depth`）。
fn scan_dir_for_skills(
    scan_root: &Path,
    dir: &Path,
    max_depth: usize,
    priority: u8,
    skip_dirs: &[&str],
    fallback_repo_name: &str,
    out: &mut Vec<DiscoveredGithubSkill>,
) {
    struct ScanCfg<'a> {
        scan_root: &'a Path,
        max_depth: usize,
        priority: u8,
        skip_dirs: &'a [&'a str],
        fallback_repo_name: &'a str,
    }
    fn walk(cfg: &ScanCfg<'_>, dir: &Path, depth: usize, out: &mut Vec<DiscoveredGithubSkill>) {
        if is_symlink(dir) || !dir.is_dir() {
            return;
        }
        if let Some(skill_md) = find_skill_md_in_dir(dir) {
            if let Some(s) = build_discovered_skill(
                cfg.scan_root,
                dir,
                &skill_md,
                cfg.priority,
                cfg.fallback_repo_name,
            ) {
                out.push(s);
            }
            // 已命中技能目录，不继续往该技能内部递归
            return;
        }
        if depth >= cfg.max_depth {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for child in children {
            if is_symlink(&child) || !child.is_dir() {
                continue;
            }
            let Some(fname) = child.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if cfg.skip_dirs.iter().any(|s| s.eq_ignore_ascii_case(fname)) {
                continue;
            }
            walk(cfg, &child, depth + 1, out);
        }
    }
    let cfg = ScanCfg {
        scan_root,
        max_depth,
        priority,
        skip_dirs,
        fallback_repo_name,
    };
    walk(&cfg, dir, 0, out);
}

/// 从 `.claude-plugin/plugin.json` 解析 `skills` 字段（支持字符串或字符串数组）。
fn read_plugin_json_skill_paths(plugin_root: &Path) -> Vec<PathBuf> {
    let manifest = plugin_root.join(".claude-plugin").join("plugin.json");
    if is_symlink(&manifest) || !manifest.is_file() {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(&manifest) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut raw_paths = Vec::new();
    match v.get("skills") {
        Some(serde_json::Value::String(s)) => raw_paths.push(s.as_str()),
        Some(serde_json::Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    raw_paths.push(s);
                }
            }
        }
        _ => {}
    }
    raw_paths
        .into_iter()
        .filter_map(|p| resolve_manifest_subpath(plugin_root, p))
        .collect()
}

/// 从 marketplace.json 解析 `plugins[*].source`（支持字符串或 `{ "path": "..." }`）。
fn read_marketplace_plugin_roots(scan_root: &Path, rel_manifest: &str) -> Vec<PathBuf> {
    let manifest = scan_root.join(rel_manifest);
    if is_symlink(&manifest) || !manifest.is_file() {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(&manifest) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(plugins) = v.get("plugins").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for p in plugins {
        let src = match p.get("source") {
            Some(serde_json::Value::String(s)) => Some(s.as_str()),
            Some(serde_json::Value::Object(obj)) => obj.get("path").and_then(|x| x.as_str()),
            _ => None,
        };
        if let Some(raw) = src
            && let Some(dir) = resolve_manifest_subpath(scan_root, raw)
            && dir.is_dir()
        {
            roots.push(dir);
        }
    }
    roots
}

/// 第 4 级：按 `name`（不区分大小写）去重，保留优先级更高、同级路径更浅的那个。
fn dedupe_discovered_skills(mut items: Vec<DiscoveredGithubSkill>) -> Vec<DiscoveredGithubSkill> {
    items.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then(a.depth.cmp(&b.depth))
            .then(a.rel_dir.cmp(&b.rel_dir))
    });
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let key = item.name.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(item);
        }
    }
    out
}

/// 四级优先级发现 + 去重（纯本地目录扫描，完整可单测）：
/// - 第 1 级：优先读 `.claude-plugin/plugin.json`、`.claude-plugin/marketplace.json`、`.agents/plugins/marketplace.json`
/// - 第 2 级：按社区约定目录扫描（根本身、`skills/`、`.claude/skills/`、`.agents/skills/`、`.codex/skills/`、`.pi/skills/`、`.cursor/skills/`）
/// - 第 3 级：兜底全仓递归（深度 ≤ 5，跳过构建/测试/模板/资源目录）
/// - 第 4 级：按 `name` 去重（保留优先级更高/路径更浅者）
pub(crate) fn discover_skills_in_dir(
    scan_root: &Path,
    fallback_repo_name: &str,
) -> (String, Vec<DiscoveredGithubSkill>) {
    // —— 第 1 级：插件清单（零误报，命中即停） ——
    let mut tier1 = Vec::new();
    let mut tier1_src = String::new();
    let plugin_paths = read_plugin_json_skill_paths(scan_root);
    if !plugin_paths.is_empty() {
        for p in &plugin_paths {
            scan_dir_for_skills(
                scan_root,
                p,
                3,
                1,
                &[".git"],
                fallback_repo_name,
                &mut tier1,
            );
        }
        if !tier1.is_empty() {
            tier1_src = ".claude-plugin/plugin.json".into();
        }
    }
    if tier1.is_empty() {
        for rel_manifest in [
            ".claude-plugin/marketplace.json",
            ".agents/plugins/marketplace.json",
        ] {
            let roots = read_marketplace_plugin_roots(scan_root, rel_manifest);
            for pr in &roots {
                let sub_paths = read_plugin_json_skill_paths(pr);
                if !sub_paths.is_empty() {
                    for sp in &sub_paths {
                        scan_dir_for_skills(
                            scan_root,
                            sp,
                            3,
                            1,
                            &[".git"],
                            fallback_repo_name,
                            &mut tier1,
                        );
                    }
                } else {
                    scan_dir_for_skills(
                        scan_root,
                        pr,
                        3,
                        1,
                        &[".git"],
                        fallback_repo_name,
                        &mut tier1,
                    );
                }
            }
            if !tier1.is_empty() {
                tier1_src = rel_manifest.into();
                break;
            }
        }
    }
    if !tier1.is_empty() {
        return (tier1_src, dedupe_discovered_skills(tier1));
    }

    // —— 第 2 级：社区约定目录（存在就扫，深度 ≤ 3，命中即停） ——
    let mut tier2 = Vec::new();
    // 根本身（单技能仓）
    if let Some(root_md) = find_skill_md_in_dir(scan_root)
        && let Some(s) =
            build_discovered_skill(scan_root, scan_root, &root_md, 2, fallback_repo_name)
    {
        tier2.push(s);
    }
    const CONVENTION_DIRS: [&str; 6] = [
        "skills",
        ".claude/skills",
        ".agents/skills",
        ".codex/skills",
        ".pi/skills",
        ".cursor/skills",
    ];
    for rel in CONVENTION_DIRS {
        let dir = scan_root.join(rel);
        if !is_symlink(&dir) && dir.is_dir() {
            scan_dir_for_skills(
                scan_root,
                &dir,
                3,
                2,
                &[".git"],
                fallback_repo_name,
                &mut tier2,
            );
        }
    }
    if !tier2.is_empty() {
        return ("convention".into(), dedupe_discovered_skills(tier2));
    }

    // —— 第 3 级：兜底全仓递归（深度 ≤ 5，跳过干扰目录） ——
    const RECURSIVE_SKIP: [&str; 9] = [
        ".git",
        ".github",
        "node_modules",
        "target",
        "dist",
        "tests",
        "fixtures",
        "assets",
        "templates",
    ];
    let mut tier3 = Vec::new();
    scan_dir_for_skills(
        scan_root,
        scan_root,
        5,
        3,
        &RECURSIVE_SKIP,
        fallback_repo_name,
        &mut tier3,
    );
    ("recursive".into(), dedupe_discovered_skills(tier3))
}

/// 安全整夹拷贝：将 `src_dir` 完整拷进 `dst_dir`（含 data/、references/、scripts/），
/// 跳过 `.git` 与所有符号链接，并将顶层小写 `skill.md` 规范化为 `SKILL.md`。
pub(crate) fn copy_skill_dir_safe(
    src_dir: &Path,
    dst_dir: &Path,
    skill_name: &str,
) -> Result<usize, String> {
    if is_symlink(src_dir) || !src_dir.is_dir() {
        return Err("源技能目录无效".into());
    }
    if is_symlink(dst_dir) {
        return Err("目标技能目录是符号链接，拒绝写入".into());
    }
    // 准备全新 staging 目录，全部拷贝成功后再替换目标，避免半截残留
    let parent = dst_dir
        .parent()
        .ok_or_else(|| "无法定位用户技能目录".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("创建技能根目录失败: {e}"))?;
    let stage = parent.join(format!(
        ".tmp-import-{}-{}",
        skill_name,
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&stage).map_err(|e| format!("创建临时目录失败: {e}"))?;

    fn copy_rec(src: &Path, dst: &Path, is_root: bool, copied: &mut usize) -> Result<(), String> {
        let rd = fs::read_dir(src).map_err(|e| format!("读取目录失败: {e}"))?;
        for entry in rd.flatten() {
            if *copied >= MAX_SKILL_DIR_FILES {
                return Err(format!("技能目录文件数超过上限（{MAX_SKILL_DIR_FILES}）"));
            }
            let p = entry.path();
            if is_symlink(&p) {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if is_copy_skip_dir(fname) {
                continue;
            }
            if p.is_dir() {
                let sub_dst = dst.join(fname);
                fs::create_dir_all(&sub_dst).map_err(|e| format!("创建子目录失败: {e}"))?;
                copy_rec(&p, &sub_dst, false, copied)?;
            } else if p.is_file() {
                let meta = fs::metadata(&p).map_err(|e| format!("读取文件信息失败: {e}"))?;
                if meta.len() as usize > MAX_GITHUB_SKILL_BYTES {
                    continue;
                }
                let out_name = if is_root && fname.eq_ignore_ascii_case("SKILL.md") {
                    "SKILL.md"
                } else {
                    fname
                };
                fs::copy(&p, dst.join(out_name))
                    .map_err(|e| format!("复制文件 {fname} 失败: {e}"))?;
                *copied += 1;
            }
        }
        Ok(())
    }

    let mut copied = 0usize;
    if let Err(e) = copy_rec(src_dir, &stage, true, &mut copied) {
        let _ = fs::remove_dir_all(&stage);
        return Err(e);
    }
    // 校验顶层 SKILL.md 存在且把 frontmatter name 同步成目标技能名
    let stage_md = stage.join("SKILL.md");
    if let Ok(raw) = fs::read_to_string(&stage_md) {
        let (_, fm_desc, _) = parse_frontmatter(&raw);
        let desc = fm_desc
            .unwrap_or_default()
            .trim()
            .replace(['\r', '\n'], " ");
        let body = raw.trim_start();
        let normalized = if body.starts_with("---") {
            let synced = sync_desc(body, &desc);
            set_fm_name(&synced, skill_name)
        } else {
            format!("---\nname: {skill_name}\ndescription: {desc}\n---\n\n{body}")
        };
        let _ = crate::fsx::write_atomic_str(&stage_md, &normalized);
    }

    if dst_dir.exists() {
        fs::remove_dir_all(dst_dir).map_err(|e| {
            let _ = fs::remove_dir_all(&stage);
            format!("清理旧技能目录失败: {e}")
        })?;
    }
    if let Err(e) = fs::rename(&stage, dst_dir) {
        let _ = fs::remove_dir_all(&stage);
        return Err(format!("写入目标技能目录失败: {e}"));
    }
    Ok(copied)
}

/// 清理 `%TEMP%` 里遗留超过 30 分钟的 `pawch-gh-skill-*` 扫描缓存目录（防上次扫描未导入直接退出残留）。
fn sweep_stale_github_temp() {
    let cutoff = std::time::Duration::from_secs(1800);
    let Ok(rd) = fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("pawch-gh-skill-") {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|d| d > cutoff)
            .unwrap_or(false);
        if stale {
            let _ = fs::remove_dir_all(&p);
        }
    }
}

/// 流式读取 HTTP 响应体，超过 `limit` 字节立即中断（防 chunked 无 Content-Length 时整包吃爆内存）。
async fn read_bytes_capped(resp: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    use futures_util::StreamExt;
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("下载归档失败: {e}"))?;
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err("LIMIT_EXCEEDED".into());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn download_and_scan_github(
    url: &str,
) -> Result<(PathBuf, String, String, Vec<DiscoveredGithubSkill>), String> {
    sweep_stale_github_temp();
    let spec = parse_github_skill_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("pawch-agent")
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    let temp_dir =
        std::env::temp_dir().join(format!("pawch-gh-skill-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&temp_dir).map_err(|e| format!("创建临时目录失败: {e}"))?;

    // 情况 A：raw.githubusercontent.com 单文件直拉；GitHub blob/ 链接改走 ZIP 以保留同级 data/scripts 目录
    let is_raw_file = url.contains("raw.githubusercontent.com");
    if is_raw_file {
        let branch = spec.branch.as_deref().unwrap_or("main");
        let raw_url = raw_github_url(&spec.owner, &spec.repo, branch, &spec.dir, &spec.file);
        let resp = client.get(&raw_url).send().await.map_err(|e| {
            let _ = fs::remove_dir_all(&temp_dir);
            format!("拉取文件失败: {e}")
        })?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(format!("未找到 {}（HTTP {code}）", spec.file));
        }
        let bytes = resp.bytes().await.map_err(|e| {
            let _ = fs::remove_dir_all(&temp_dir);
            format!("读取文件内容失败: {e}")
        })?;
        if bytes.len() > MAX_GITHUB_SKILL_BYTES {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err("SKILL.md 超过大小上限".into());
        }
        let fallback_name = spec
            .dir
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&spec.repo);
        let skill_dir = temp_dir.join(sanitize_skill_name(fallback_name));
        fs::create_dir_all(&skill_dir).map_err(|e| format!("创建临时技能目录失败: {e}"))?;
        let md_path = skill_dir.join("SKILL.md");
        fs::write(&md_path, &bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
        let discovered = build_discovered_skill(&temp_dir, &skill_dir, &md_path, 1, fallback_name)
            .ok_or_else(|| {
                let _ = fs::remove_dir_all(&temp_dir);
                "拉取到的 SKILL.md 内容无效".to_string()
            })?;
        return Ok((temp_dir, "direct".into(), raw_url, vec![discovered]));
    }

    // 情况 B：仓库首页、tree 目录或 blob 文件 → 直接下载仓库 ZIP（保留同级附属目录，并支持含 `/` 的分支名）
    let mut zip_bytes: Option<(String, String, Vec<u8>)> = None;
    let mut last_err = String::new();
    'probe: for (cand_branch, cand_dir) in branch_dir_candidates(&spec) {
        let zip_urls: Vec<String> = match &cand_branch {
            Some(br) => vec![
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/{}",
                    spec.owner, spec.repo, br
                ),
                format!(
                    "https://github.com/{}/{}/archive/{}.zip",
                    spec.owner, spec.repo, br
                ),
            ],
            None => vec![
                format!(
                    "https://github.com/{}/{}/archive/HEAD.zip",
                    spec.owner, spec.repo
                ),
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/main",
                    spec.owner, spec.repo
                ),
                format!(
                    "https://codeload.github.com/{}/{}/zip/refs/heads/master",
                    spec.owner, spec.repo
                ),
            ],
        };
        for zu in &zip_urls {
            match client.get(zu).send().await {
                Ok(resp) if resp.status().is_success() => {
                    if let Some(cl) = resp.content_length()
                        && cl as usize > MAX_GITHUB_ZIP_BYTES
                    {
                        let _ = fs::remove_dir_all(&temp_dir);
                        return Err(
                            "仓库归档超过 30 MB 上限，请改贴具体子目录或 SKILL.md 链接".into()
                        );
                    }
                    match read_bytes_capped(resp, MAX_GITHUB_ZIP_BYTES).await {
                        Ok(b) => {
                            zip_bytes = Some((zu.clone(), cand_dir, b));
                            break 'probe;
                        }
                        Err(e) if e == "LIMIT_EXCEEDED" => {
                            let _ = fs::remove_dir_all(&temp_dir);
                            return Err(
                                "仓库归档超过 30 MB 上限，请改贴具体子目录或 SKILL.md 链接".into(),
                            );
                        }
                        Err(e) => last_err = e,
                    }
                }
                Ok(resp) => last_err = format!("HTTP {}", resp.status().as_u16()),
                Err(e) => last_err = format!("网络请求失败: {e}"),
            }
        }
    }

    let (source_url, resolved_dir, bytes) = match zip_bytes {
        Some(v) => v,
        None => {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(format!("无法下载该 GitHub 仓库归档（{last_err}）"));
        }
    };

    let zip_path = temp_dir.join("repo.zip");
    let extract_dir = temp_dir.join("extracted");
    fs::write(&zip_path, &bytes).map_err(|e| {
        let _ = fs::remove_dir_all(&temp_dir);
        format!("写入临时归档失败: {e}")
    })?;
    if let Err(e) = check_zip_archive_safe(&zip_path) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(e);
    }
    if let Err(e) = crate::tools::extract_zip(&zip_path, &extract_dir) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(format!("解压仓库归档失败: {e}"));
    }
    let _ = fs::remove_file(&zip_path);

    // GitHub ZIP 顶层通常只有一个 `<repo>-<ref>/` 目录
    let repo_root = fs::read_dir(&extract_dir)
        .ok()
        .and_then(|rd| {
            let dirs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && !is_symlink(p))
                .collect();
            (dirs.len() == 1).then(|| dirs[0].clone())
        })
        .unwrap_or_else(|| extract_dir.clone());

    let scan_root = if resolved_dir.is_empty() {
        repo_root.clone()
    } else {
        match resolve_manifest_subpath(&repo_root, &resolved_dir) {
            Some(p) if p.is_dir() => p,
            _ => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(format!("仓库中未找到子目录 {resolved_dir}"));
            }
        }
    };

    let fallback_name = resolved_dir
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&spec.repo);
    let (source, skills) = discover_skills_in_dir(&scan_root, fallback_name);
    if skills.is_empty() {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err("未在该仓库中发现任何 SKILL.md".into());
    }
    Ok((temp_dir, source, source_url, skills))
}

/// 扫描 GitHub 仓库并返回候选技能清单（支持多技能勾选导入，结果短时缓存供导入复用）。
pub async fn inspect_from_github(url: &str) -> Result<GithubInspectResult, String> {
    sweep_github_scan_cache();
    let (temp_dir, source, source_url, skills) = download_and_scan_github(url).await?;
    let existing: std::collections::HashSet<String> = list()
        .into_iter()
        .map(|s| s.name.to_ascii_lowercase())
        .collect();
    let previews: Vec<GithubSkillPreview> = skills
        .iter()
        .map(|s| GithubSkillPreview {
            name: s.name.clone(),
            description: s.description.clone(),
            rel_dir: s.rel_dir.clone(),
            files: s.files,
            exists: existing.contains(&s.name.to_ascii_lowercase()),
        })
        .collect();
    let cache_id = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(mut map) = github_scan_cache().lock() {
        map.insert(
            cache_id.clone(),
            CachedGithubScan {
                temp_dir,
                created: std::time::Instant::now(),
                source_url: source_url.clone(),
                skills,
            },
        );
    }
    Ok(GithubInspectResult {
        cache_id,
        source,
        source_url,
        skills: previews,
    })
}

/// 从 GitHub 一键导入一个或多个 Skill（优先复用 `cache_id`，整夹安全拷贝到 `<data_dir>/skills/<name>`）。
pub async fn import_from_github(
    url: &str,
    selected: Option<&[String]>,
    name_override: Option<&str>,
    cache_id: Option<&str>,
) -> Result<GithubBatchImportResult, String> {
    let cached = cache_id.and_then(|cid| {
        github_scan_cache()
            .lock()
            .ok()
            .and_then(|mut map| map.remove(cid))
    });

    let (temp_dir, source_url, discovered) = match cached {
        Some(c) => (c.temp_dir, c.source_url, c.skills),
        None => {
            let (td, _, su, sk) = download_and_scan_github(url).await?;
            (td, su, sk)
        }
    };

    let selected_set: Option<std::collections::HashSet<String>> = selected
        .filter(|arr| !arr.is_empty())
        .map(|arr| arr.iter().map(|s| s.to_ascii_lowercase()).collect());

    let targets: Vec<&DiscoveredGithubSkill> = discovered
        .iter()
        .filter(|s| match &selected_set {
            Some(set) => set.contains(&s.name.to_ascii_lowercase()),
            None => true,
        })
        .collect();

    if targets.is_empty() {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err("未选中任何待导入技能".into());
    }

    let custom_name = name_override
        .map(str::trim)
        .filter(|s| !s.is_empty() && targets.len() == 1);
    if let Some(cn) = custom_name {
        valid_name(cn)?;
    }

    let mut installed = Vec::new();
    let root = global_skills_root();
    for s in targets {
        let final_name = custom_name.unwrap_or(&s.name);
        let dst = root.join(final_name);
        match copy_skill_dir_safe(&s.abs_dir, &dst, final_name) {
            Ok(files) => installed.push(GithubInstalledSkill {
                name: final_name.to_string(),
                dir: dst.display().to_string(),
                files,
            }),
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(format!("导入「{final_name}」失败: {e}"));
            }
        }
    }

    let _ = fs::remove_dir_all(&temp_dir);
    let count = installed.len();
    Ok(GithubBatchImportResult {
        installed,
        count,
        source_url,
    })
}

/// 解析 GitHub 链接（白名单仅限 `github.com` / `raw.githubusercontent.com` 的 HTTPS 地址）。
///
/// 支持四种常见格式：
/// - `https://github.com/<owner>/<repo>`
/// - `https://github.com/<owner>/<repo>/tree/<ref>/<dir...>`
/// - `https://github.com/<owner>/<repo>/blob/<ref>/<path...>/SKILL.md`
/// - `https://raw.githubusercontent.com/<owner>/<repo>/<ref>/<path...>/SKILL.md`
pub(crate) fn parse_github_skill_url(raw: &str) -> Result<GithubSkillSpec, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入 GitHub 链接".into());
    }
    let url = reqwest::Url::parse(trimmed)
        .map_err(|_| "链接格式不正确，请粘贴完整的 https://github.com/... 地址".to_string())?;
    if url.scheme() != "https" {
        return Err("仅支持 HTTPS GitHub 链接".into());
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let segs: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    for seg in &segs {
        if *seg == ".." || *seg == "." || seg.contains('\\') {
            return Err("链接路径包含非法段".into());
        }
    }
    match host.as_str() {
        "raw.githubusercontent.com" => {
            if segs.len() < 4 {
                return Err("raw.githubusercontent.com 链接不完整".into());
            }
            let owner = segs[0].to_string();
            let repo = segs[1].to_string();
            let branch = Some(segs[2].to_string());
            let file_segs = &segs[3..];
            let file = file_segs.last().copied().unwrap_or("SKILL.md").to_string();
            let dir = if file_segs.len() > 1 {
                file_segs[..file_segs.len() - 1].join("/")
            } else {
                String::new()
            };
            Ok(GithubSkillSpec {
                owner,
                repo,
                branch,
                dir,
                file,
            })
        }
        "github.com" => {
            if segs.len() < 2 {
                return Err("GitHub 链接至少需包含仓库路径（github.com/<owner>/<repo>）".into());
            }
            let owner = segs[0].to_string();
            let repo = segs[1].trim_end_matches(".git").to_string();
            if repo.is_empty() {
                return Err("无法解析仓库名".into());
            }
            if segs.len() == 2 {
                return Ok(GithubSkillSpec {
                    owner,
                    repo,
                    branch: None,
                    dir: String::new(),
                    file: "SKILL.md".into(),
                });
            }
            match segs[2] {
                "tree" => {
                    if segs.len() < 4 {
                        return Err("GitHub tree 链接缺少分支名".into());
                    }
                    let branch = Some(segs[3].to_string());
                    let dir = if segs.len() > 4 {
                        segs[4..].join("/")
                    } else {
                        String::new()
                    };
                    Ok(GithubSkillSpec {
                        owner,
                        repo,
                        branch,
                        dir,
                        file: "SKILL.md".into(),
                    })
                }
                "blob" => {
                    if segs.len() < 5 {
                        return Err("GitHub blob 链接缺少文件路径".into());
                    }
                    let branch = Some(segs[3].to_string());
                    let file_segs = &segs[4..];
                    let file = file_segs.last().copied().unwrap_or("SKILL.md").to_string();
                    let dir = if file_segs.len() > 1 {
                        file_segs[..file_segs.len() - 1].join("/")
                    } else {
                        String::new()
                    };
                    Ok(GithubSkillSpec {
                        owner,
                        repo,
                        branch,
                        dir,
                        file,
                    })
                }
                _ => Err(
                    "暂不支持该 GitHub 路径类型，请粘贴仓库首页、tree 目录或 SKILL.md 文件链接"
                        .into(),
                ),
            }
        }
        _ => Err("仅支持 github.com 或 raw.githubusercontent.com 链接".into()),
    }
}

/// 将推断出的技能名清洗为合法目录名（小写/连字符，最多 64 字符）。
pub(crate) fn sanitize_skill_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in raw.trim().chars() {
        let keep = c.is_ascii_alphanumeric()
            || c == '_'
            || c == '-'
            || c == '.'
            || (!c.is_ascii() && !c.is_whitespace() && !c.is_control());
        if keep {
            out.push(c);
            prev_dash = false;
        } else if (c.is_whitespace() || c == '/' || c == ':') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    out.trim_matches(|c| c == '-' || c == '.').to_string()
}
