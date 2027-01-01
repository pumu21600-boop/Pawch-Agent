//! 传统 Skill（SKILL.md）机制：目录约定 + frontmatter 解析 + 索引注入 + 读写。
//! 目录：`<数据目录>/skills/`（用户）与 `<app_root>/skills/`（内置），每个技能一个文件夹，内含 SKILL.md。
//! SKILL.md 支持 `---` 围栏 frontmatter，字段 name / description；缺省 name 用文件夹名。
//! 注入策略：system 提示只注入「名字 + 一句话描述」的索引，模型按需用 read_skill 工具拉全文。
//! 加固：①符号链接三级拒绝（技能目录 / SKILL.md / references 内文件）——
//! 链接是文件级逃逸面（SKILL.md → 外部任意文件），拒绝即无逃逸，不判定指向何处；
//! ②references/ 渐进披露——大技能的参考文档不放全文，索引里报篇数，模型按需 read_skill(name, ref) 拉单篇。

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// "global"（用户数据目录 skills/）| "builtin"（安装目录 skills/）| "plugin"（插件自带）
    pub source: String,
    pub dir: String,
    pub content: String,
    /// references/ 下的参考文件名（渐进披露；read_skill 带 ref 参数按需拉全文）
    pub refs: Vec<String>,
    /// 生态轮：贡献这个技能的插件名（非插件技能为空串）
    pub plugin: String,
    /// 2026-10-02：启停开关（settings.disabled_skills 的取反，供设置页行内 switch）
    #[serde(default)]
    pub enabled: bool,
}

/// 技能只有两个长期根：用户（数据目录）和内置（安装目录），不再有工作区/项目级。
/// 同名时用户技能先入清单、压过内置（顺序稳定）。
pub fn global_skills_root() -> PathBuf {
    crate::config::data_root().join("skills")
}

/// 随包分发的内置技能根（安装目录）。
pub fn builtin_skills_root() -> PathBuf {
    crate::config::app_root().join("skills")
}

pub fn roots() -> Vec<(PathBuf, &'static str)> {
    let global = global_skills_root();
    let builtin = builtin_skills_root();
    let mut v = vec![(global, "global")];
    if builtin != v[0].0 && builtin.is_dir() {
        v.push((builtin, "builtin"));
    }
    v
}

/// 路径是否同一个目录（Windows 大小写/短名差异用 canonicalize 兜底）。
fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// 技能是长期资产：旧版本把技能放在默认工作区 `<数据目录>/workspace/skills`，
/// 升级后统一搬到数据目录。
///
/// 只处理**旧默认工作区**：用户临时把任意项目加为工作区（比如想用它预览仓库文件）时，
/// 绝不能把这个项目的 `skills/` 搬走——那不是我们的技能目录。
pub fn migrate_workspace_skills() {
    let root = crate::tools::workspace_root();
    if !same_dir(&root, &crate::tools::default_workspace()) {
        return;
    }
    migrate_skills_from(&root.join("skills"), &global_skills_root());
}

/// 把 `from`（旧工作区 skills 目录）下的技能目录搬到 `to`（用户根）。
/// 路径由调用方给出：工作区根是进程级全局，测试里别的用例会并发切换，
/// 迁移逻辑本身按显式路径验证。
fn migrate_skills_from(from: &std::path::Path, to: &std::path::Path) {
    if from == to || !from.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(from) else { return };
    let mut moved = 0usize;
    for e in rd.flatten() {
        let src = e.path();
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = src.file_name() else {
            continue;
        };
        let dst = to.join(name);
        if dst.exists() {
            continue;
        }
        let _ = fs::create_dir_all(to);
        if fs::rename(&src, &dst).is_err() {
            migrate_skill_dir(&src, &dst);
            let _ = fs::remove_dir_all(&src);
        }
        moved += 1;
    }
    if moved > 0 {
        crate::observability::try_event(
            crate::observability::EventType::State,
            serde_json::json!({
                "kind": "skill.migrated",
                "from": from.display().to_string(),
                "to": to.display().to_string(),
                "count": moved,
            }),
        );
        let _ = fs::remove_dir(from);
    }
}

// —— 启停名单（对照插件模式 plugin::ui::set_disabled）：skills::list 每轮对话都跑，
// 摸不到服务层的 settings 锁，用进程内副本。启动（main）与 toggle 端点两处灌入。 ——
static DISABLED: std::sync::OnceLock<std::sync::RwLock<Vec<String>>> = std::sync::OnceLock::new();

pub fn set_disabled(list: &[String]) {
    DISABLED
        .get_or_init(|| std::sync::RwLock::new(Vec::new()))
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clone_from(&list.to_vec());
}

pub fn disabled() -> Vec<String> {
    DISABLED
        .get_or_init(|| std::sync::RwLock::new(Vec::new()))
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// 供 UI/索引使用：带启用位的技能列表。顺序固定跟磁盘扫描结果走——
/// 2026-12-05 用户：行内开关技能时列表不能重排，关掉的留在原地。
pub fn list_ui() -> Vec<Skill> {
    let dis = disabled();
    list()
        .into_iter()
        .map(|mut s| {
            s.enabled = !dis.contains(&s.name);
            s
        })
        .collect()
}

/// 解析 `---` 围栏 frontmatter，返回 (name, description, 正文)。
fn parse_frontmatter(content: &str) -> (Option<String>, Option<String>, String) {
    let trimmed = content.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("---") {
        return (None, None, content.to_string());
    }
    let rest = &trimmed[3..];
    let Some(end) = rest.find("\n---") else {
        return (None, None, content.to_string());
    };
    let head = &rest[..end];
    let body = rest[end + 4..].trim_start().to_string();
    let mut name = None;
    let mut desc = None;
    for line in head.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("name:") {
            name = Some(v.trim().trim_matches('"').to_string());
        } else if let Some(v) = line.strip_prefix("description:") {
            desc = Some(v.trim().trim_matches('"').to_string());
        }
    }
    (name, desc, body)
}

/// 是否链接类入口（符号链接 / junction 都算）。三级拒绝策略见模块注释。
/// Windows 上 junction 不带 symlink 语义但带 FILE_ATTRIBUTE_REPARSE_POINT(0x400)，
/// 且普通用户权限就能建——只查 is_symlink 会漏掉它，必须按 reparse point 判。
fn is_symlink(p: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(p) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

/// references/ 下的参考文件名（一层、仅文件、按名排序；链接一律跳过）。
fn list_refs(dir: &Path) -> Vec<String> {
    let refs_dir = dir.join("references");
    // 2026-12-01 审计 H16：目录本身是链接/junction 时整批不列。里面的文件看起来
    // 不是链接（链接在父目录），实际读到的却是链接指向的外部文件——只查单个文件
    // 的 is_symlink 会漏掉这一层。
    if is_symlink(&refs_dir) {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(&refs_dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file() && !is_symlink(&e.path()))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    out.sort();
    out
}

/// 单个 SKILL.md → Skill（name 缺省用文件夹名，正文去掉 frontmatter）。
/// 符号链接三级拒绝：技能目录是链接、或 SKILL.md 是链接 → 整个技能不加载。
fn load_skill(dir: &Path, source: &str) -> Option<Skill> {
    if !dir.is_dir() || is_symlink(dir) {
        return None;
    }
    let md_path = dir.join("SKILL.md");
    if is_symlink(&md_path) {
        return None;
    }
    let content = fs::read_to_string(&md_path).ok()?;
    let folder = dir.file_name()?.to_string_lossy().to_string();
    // 正文不单独用：下面连 frontmatter 一起原样存（read_skill 给模型全文）
    let (fm_name, fm_desc, _body) = parse_frontmatter(content.as_str());
    // frontmatter name 留空时回退文件夹名（空名字技能既没法删也会污染索引）。
    // 2026-11-10：name 也必须过 valid_name——`name: ../evil` 之类会进索引但
    // read/delete 入口被拒，产生「列得出、读不到、删不掉」的僵尸条目；不合法
    // 就回退文件夹名，文件夹名也不合法则整条跳过。
    let name = match fm_name {
        Some(n) if !n.trim().is_empty() && valid_name(&n).is_ok() => n,
        _ => folder,
    };
    if valid_name(&name).is_err() {
        return None;
    }
    // 正文与 frontmatter 都保留，read_skill 原样给模型
    Some(Skill {
        description: fm_desc.unwrap_or_default(),
        source: source.to_string(),
        dir: dir.to_string_lossy().to_string(),
        content,
        name,
        refs: list_refs(dir),
        plugin: String::new(),
        enabled: true,
    })
}

/// 扫描用户 + 内置根（用户同名压过内置；旧工作区技能先迁到用户目录）。
pub fn list() -> Vec<Skill> {
    migrate_workspace_skills();
    let mut out: Vec<Skill> = Vec::new();
    for (root, source) in roots() {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        let mut dirs: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            if let Some(s) = load_skill(&d, source) {
                merge_skill(&mut out, s);
            }
        }
    }
    merge_plugin_skills(&mut out, &crate::plugin::ui::skill_roots());
    // 2026-11-10：数据目录里的同名技能是「内置技能的自定义覆盖副本」（编辑内置技能时
    // save 写的就是数据目录），界面与用户认知里它仍是内置技能——source 归为 builtin，
    // 不另造「已覆盖」标签。真正的安装目录原文件不参与覆盖，升级不影响用户修改。
    let builtin_root = builtin_skills_root();
    if builtin_root.is_dir() {
        for s in out.iter_mut() {
            if s.source == "global" && load_skill(&builtin_root.join(&s.name), "builtin").is_some()
            {
                s.source = "builtin".to_string();
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 同名技能先到先得：roots() 顺序是 项目 → 全局 → 内置，先到者优先。
/// 2026-11-10 修：旧实现是「后到覆盖」，与「项目覆盖全局」的设计相反——
/// 数据目录/内置技能会顶掉项目级，导致编辑内置技能（写入数据目录后）永远不生效。
fn merge_skill(out: &mut Vec<Skill>, s: Skill) {
    if !out.iter().any(|x| x.name == s.name) {
        out.push(s);
    }
}

/// 生态轮：把插件自带的技能并入清单。同名规则：项目/全局技能已在前 → 覆盖插件
/// （用户自建同名技能压过插件版，与「项目覆盖全局」同哲学）；插件之间先到先得
/// （工作区插件先于内置插件，各自按目录名排序，见 ui::skill_roots）。
fn merge_plugin_skills(out: &mut Vec<Skill>, roots: &[(PathBuf, String)]) {
    for (root, plugin) in roots {
        let Ok(rd) = fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            if let Some(mut s) = load_skill(&d, "plugin") {
                s.plugin = plugin.clone();
                if !out.iter().any(|x| x.name == s.name) {
                    out.push(s);
                }
            }
        }
    }
}

/// 按名读全文（frontmatter 的 name 优先匹配，避免与 list 展示名不一致）。
pub fn read(name: &str) -> Result<String, String> {
    let name = name.trim();
    valid_name(name)?;
    if let Some(s) = list().into_iter().find(|s| s.name == name) {
        return Ok(s.content);
    }
    // 兼容：文件夹名与 frontmatter name 不一致时，按文件夹名兜底
    for (root, _) in roots() {
        let dir = root.join(name);
        if let Some(s) = load_skill(&dir, "global") {
            return Ok(s.content);
        }
    }
    Err(format!(
        "未找到技能「{name}」：请在对应 skills 目录下创建 <name>/SKILL.md"
    ))
}

/// 生态轮：模型侧读取——正文前带技能目录绝对路径与资产清单。插件技能的脚本资产
/// （scripts/ 等）要用绝对路径跑，模型只有从这里才知道技能落在磁盘何处；列出一层
/// 文件名，省掉模型去 read_file 猜路径（猜相对路径必然 os error 2——那相对的是工作区）。
/// 技能页编辑器仍走 read（原文）。
pub fn read_for_agent(name: &str) -> Result<String, String> {
    // 2026-11-10 修：停用在模型侧必须闭环——索引与「/」菜单已过滤，但模型从
    // 历史上下文记得名字就能 read_skill 拿到全文继续执行（开关形同虚设）。
    if disabled().contains(&name.trim().to_string()) {
        return Err(format!(
            "技能「{name}」已被停用（在设置 → 插件页的技能里重新打开开关后再用）"
        ));
    }
    let listed = list().into_iter().find(|s| s.name == name.trim());
    let dir = listed.as_ref().map(|s| s.dir.clone());
    let content = read(name)?;
    Ok(match dir {
        Some(d) => {
            let mut assets = fs::read_dir(&d)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| e.path().file_name() != Some(std::ffi::OsStr::new("SKILL.md")))
                        .map(|e| {
                            let is_dir = e.path().is_dir();
                            let n = e.file_name().to_string_lossy().to_string();
                            if is_dir { format!("{n}/") } else { n }
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            assets.sort();
            let hint = if assets.is_empty() {
                "（本技能无独立资产文件）".to_string()
            } else {
                format!("（资产：{}）", assets.join("、"))
            };
            format!(
                "【技能目录】{d}\n（技能内命令一律用此绝对路径开头；read_file/shell 的相对路径是相对工作区的，不能用来读技能文件）\n{hint}\n\n{content}"
            )
        }
        None => content,
    })
}

/// 读技能的单篇参考资料（references/<ref>）。ref 名同样过 valid_name，
/// 落点文件是链接一律拒（逃逸防护与 SKILL.md 同级）。
pub fn read_ref(name: &str, ref_name: &str) -> Result<String, String> {
    valid_name(name)?;
    valid_name(ref_name)?;
    if disabled().contains(&name.trim().to_string()) {
        return Err(format!(
            "技能「{name}」已被停用（在设置 → 插件页的技能里重新打开开关后再用）"
        ));
    }
    let dir = find_dir(name).ok_or_else(|| format!("未找到技能「{name}」"))?;
    let refs_dir = dir.join("references");
    // 同 list_refs（2026-12-01 审计 H16）：父目录是链接时，ref 文件本身不是链接，
    // 只查 path 会读穿到目录外。
    if is_symlink(&refs_dir) {
        return Err("技能的 references 目录是符号链接/junction，已拒绝读取（防逃逸）".into());
    }
    let path = refs_dir.join(ref_name);
    if is_symlink(&path) {
        return Err("参考资料是符号链接，已拒绝读取（防逃逸）".into());
    }
    fs::read_to_string(&path).map_err(|_| {
        format!(
            "技能「{name}」没有参考资料「{ref_name}」：可用的见 self_status(topic=\"skills\") 或 manage(domain=\"skill\", action=\"read\", name=\"{name}\") 看引用说明"
        )
    })
}

/// 技能目录定位（frontmatter name 优先，文件夹名兜底）。
fn find_dir(name: &str) -> Option<PathBuf> {
    if let Some(s) = list().into_iter().find(|s| s.name == name) {
        return Some(PathBuf::from(s.dir));
    }
    for (root, _) in roots() {
        let dir = root.join(name);
        if load_skill(&dir, "global").is_some() {
            return Some(dir);
        }
    }
    None
}

fn valid_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    // Windows 保留设备名（CON/NUL/COM1…）与结尾点/空格在 Windows 上会被解析成
    // 设备或截断——目录建不出来或指向意外目标（2026-11-10 审查加固）。
    let base = n
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let reserved = matches!(
        base.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    let bad = n.is_empty()
        || n.chars().count() > 64
        || n.contains('/')
        || n.contains('\\')
        || n.contains("..")
        || n.chars().any(|c| c.is_control())
        || reserved
        || n.ends_with('.')
        || name.ends_with(' ');
    if bad {
        Err("技能名不能为空、含 / \\ ..、控制字符、Windows 保留名（CON/NUL/COM1 等）或结尾点/空格（最长 64 字符）".into())
    } else {
        Ok(())
    }
}

/// 保存：写用户技能根 `<data>/skills/<name>/SKILL.md`，frontmatter 由 description 生成。
pub fn save(name: &str, description: &str, content: &str) -> Result<String, String> {
    save_as(name, None, description, content)
}

/// 保存（可改名）：old_name 是原技能名。用户技能整目录改名；内置技能改名后落到用户技能根。
pub fn save_as(
    name: &str,
    old_name: Option<&str>,
    description: &str,
    content: &str,
) -> Result<String, String> {
    valid_name(name)?;
    // 描述压成单行：换行会破坏 frontmatter 结构
    let desc = description.trim().replace(['\r', '\n'], " ");
    let body = content.trim_start();
    let full = if body.starts_with("---") {
        // 已有 frontmatter：同步 description，并把 name 改成新技能名
        let synced = sync_desc(body, &desc);
        set_fm_name(&synced, name)
    } else {
        format!(
            "---\nname: {}\ndescription: {}\n---\n\n{}",
            name, desc, body
        )
    };
    let old = old_name
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != name);
    let mut renamed_from: Option<std::path::PathBuf> = None;
    let mut old_override: Option<std::path::PathBuf> = None;
    if let Some(old) = old {
        let global_old = global_skills_root().join(old);
        let builtin_old = builtin_skills_root().join(old);
        if !global_old.is_dir() && !builtin_old.is_dir() {
            return Err(format!("未找到技能「{old}」"));
        }
        if list().iter().any(|s| s.name == name) {
            return Err(format!("技能「{name}」已存在"));
        }
        let new_dir = global_skills_root().join(name);
        if new_dir.exists() {
            return Err(format!("技能「{name}」已存在"));
        }
        if builtin_old.is_dir() {
            // 内置技能改名 = 把内置目录搬到用户技能根（改名后归用户管理）；
            // 用户在数据目录里的同名覆盖副本随后并入，资产保留。
            fs::rename(&builtin_old, &new_dir).map_err(|e| format!("改名失败: {e}"))?;
            renamed_from = Some(builtin_old);
            if global_old.is_dir() {
                old_override = Some(global_old);
            }
        } else {
            fs::rename(&global_old, &new_dir).map_err(|e| format!("改名失败: {e}"))?;
            renamed_from = Some(global_old);
        }
    }
    // save 实际落 `data_root()/skills`（非 `app_root/skills`）。项目级旧副本写完全局后顺手搬走
    // ——否则 list() 的项目级覆盖规则会让它继续顶着全局版，chip 还显示项目级。
    // 2026-10-08 修：搬是**整体并入**（连 references/scripts 资产一起），不是
    // remove_dir_all 一把删——旧代码编辑一个项目级技能的描述就会静默毁掉它的
    // 参考资料与脚本资产（delete() 对符号链接目录都有防护，这条删除路径原先没有）。
    let dir = global_skills_root().join(name);
    let rollback = |dir: &std::path::Path, renamed_from: &Option<std::path::PathBuf>| {
        if let Some(old) = renamed_from {
            let _ = fs::rename(dir, old);
        }
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        rollback(&dir, &renamed_from);
        return Err(format!("创建目录失败: {e}"));
    }
    if let Err(e) = crate::fsx::write_atomic_str(&dir.join("SKILL.md"), &full) {
        rollback(&dir, &renamed_from);
        return Err(format!("写入失败: {e}"));
    }
    // 内置技能改名时，数据目录里的同名用户覆盖副本并入新目录（SKILL.md 以刚写的新版为准）
    if let Some(ov) = old_override.as_deref().filter(|p| p.is_dir()) {
        migrate_skill_dir(ov, &dir);
    }
    // 守卫：工作区根与应用根同目录时（开发形态跑在工作区上）stale==dir，别把刚写的删了
    let stale = crate::tools::workspace_root().join("skills").join(name);
    if stale != dir && stale.is_dir() {
        migrate_skill_dir(&stale, &dir);
    }
    // 旧「全局」根（`~/.agent/skills`，v0.32.32 搬根前的位置；2026-10-22 改名轮后
    // 又多了 `~/.pawch-agent/skills` 之前的那一份）遗留同名副本也并进来（换根后别留双份，
    // 资产同样要保住）。这里必须认用户根：记忆层全局根 2026-10-09 搬到 app_root/.agent 后，
    // 跟着 install_state_dir() 走就再也找到真遗留副本了（AGENTS.md 回滚用户根后它又是活根，
    // 但 skills 资产在搬根之前就在旧根，仍要捞）。
    for legacy_root in [
        crate::memory::user_global_dir().join("skills").join(name),
        crate::memory::legacy_roots()
            .user_legacy
            .join("skills")
            .join(name),
    ] {
        if legacy_root != dir && legacy_root.is_dir() {
            migrate_skill_dir(&legacy_root, &dir);
        }
    }
    Ok(dir.to_string_lossy().to_string())
}

/// 把旧技能目录内容整体并入目标目录：SKILL.md 以目标里的新版为准（不覆盖），
/// references/scripts/其余文件全部搬过去（子目录递归）。跨卷 rename 失败退复制+删源。
fn migrate_skill_dir(from: &std::path::Path, to: &std::path::Path) {
    let Ok(rd) = fs::read_dir(from) else { return };
    for e in rd.flatten() {
        let src = e.path();
        let file_name = e.file_name();
        let dst = to.join(&file_name);
        if file_name == "SKILL.md" {
            // 目标已有新版：以新版为准，旧副本文档丢弃；
            // 目标没有（跨卷搬目录、目标残缺）：把旧文件搬过去，绝不能凭空删掉。
            if dst.exists() {
                // 以目标里的新版为准，旧副本文档丢弃
                let _ = fs::remove_file(&src);
            } else {
                // 目标没有：搬过去（跨卷 rename 失败时复制兜底），成功才删源
                let moved = fs::rename(&src, &dst).is_ok() || fs::copy(&src, &dst).is_ok();
                if moved {
                    let _ = fs::remove_file(&src);
                }
            }
            continue;
        }
        if src.is_dir() {
            let _ = fs::create_dir_all(&dst);
            migrate_skill_dir(&src, &dst);
        } else if fs::rename(&src, &dst).is_err() {
            // 跨卷/目标被占：复制后删源（copy 覆盖已存在的目标）
            if fs::copy(&src, &dst).is_ok() {
                let _ = fs::remove_file(&src);
            }
        }
    }
    let _ = fs::remove_dir(from); // 内容搬空后收掉空壳
}

/// 内容自带 frontmatter 时，把其中的 description 行同步为传入值（缺行则补在 name 行后）。
/// 改 frontmatter 里的 name（rename 时用；正文里的 `name:` 行不动）。
fn set_fm_name(full: &str, name: &str) -> String {
    let mut out = String::with_capacity(full.len() + 16);
    let mut fences = 0u32;
    for line in full.lines() {
        if line.trim() == "---" && fences < 2 {
            fences += 1;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if fences == 1 && line.trim_start().starts_with("name:") {
            out.push_str(&format!("name: {name}\n"));
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn sync_desc(full: &str, desc: &str) -> String {
    if desc.is_empty() {
        return full.to_string();
    }
    // 修（2026-10-02 实测 git-commit/SKILL.md 被写出两行 description）：原实现
    // 「name 行后立即补 desc」与「原 description 行替换」会同时生效 → 重复行。
    // 改为 name 行后只记标记，**frontmatter 收尾（第二个 ---）时**若还从未写过
    // description 才补——既有则替换、缺失则补收尾，两不撞。
    let mut out = String::with_capacity(full.len() + desc.len() + 16);
    let mut in_fm = false;
    let mut replaced = false;
    let mut name_seen = false;
    // 2026-11-10 修：只有前两条 `---` 是 frontmatter 围栏；旧实现每见一条 `---`
    // 都翻转 in_fm，正文里的水平线会把状态翻回 true——其后以 description: 开头的
    // 正文行被吞掉或被原地替换（保存即丢内容）。
    let mut fences = 0u32;
    for line in full.lines() {
        if line.trim() == "---" && fences < 2 {
            fences += 1;
            if fences == 1 {
                in_fm = true;
            } else {
                // 第二条：frontmatter 收尾，缺 description 时在这里补
                if !replaced && name_seen {
                    out.push_str(&format!("description: {desc}\n")); // 收尾补
                }
                in_fm = false;
            }
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if in_fm && line.trim_start().starts_with("description:") {
            if !replaced {
                out.push_str(&format!("description: {desc}\n"));
                replaced = true;
            }
            continue; // 已有的其余 description 行一律吞掉（防重复）
        }
        out.push_str(line);
        out.push('\n');
        if in_fm && line.trim_start().starts_with("name:") {
            name_seen = true;
        }
    }
    out
}

/// 插件技能不许删（目录在插件里，删了等于毁插件文件）；想覆盖走同名新建。
/// 返回 Some(人话错) = 该拒。
fn plugin_delete_error(s: &Skill) -> Option<String> {
    // 2026-11-10：随包内置技能与插件技能同属「装上去的东西」，不许在技能页删
    // （删的是安装目录文件，升级才回得来）。想改就新建同名技能覆盖。
    if s.source == "builtin" {
        return Some(format!(
            "「{}」是随包内置技能，不能删除；想覆盖它就在技能页新建一个同名技能",
            s.name
        ));
    }
    if s.source != "plugin" {
        return None;
    }
    let from = if s.plugin.is_empty() {
        String::new()
    } else {
        format!("（插件 {}）", s.plugin)
    };
    Some(format!(
        "「{}」是插件{}自带的技能，不能在这里删除；想覆盖它就在技能页新建一个同名技能",
        s.name, from
    ))
}

/// 删除技能目录（frontmatter name 优先匹配，兼容文件夹名；项目级/全局均可删）。
pub fn delete(name: &str) -> Result<(), String> {
    valid_name(name)?;
    if let Some(s) = list().into_iter().find(|s| s.name == name) {
        if let Some(err) = plugin_delete_error(&s) {
            return Err(err);
        }
        let dir = PathBuf::from(&s.dir);
        // 符号链接目录不删：remove_dir_all 对链接的行为平台相关，可能伤及链接目标
        if is_symlink(&dir) {
            return Err("技能目录是符号链接，已拒绝删除（防逃逸）".into());
        }
        fs::remove_dir_all(&dir).map_err(|e| format!("删除失败: {e}"))?;
        return Ok(());
    }
    // 兜底（老技能 frontmatter name 与文件夹名不一致时的兼容路径）：按文件夹名找，
    // 但必须校验该目录的**有效名**（frontmatter name 优先，空则回退文件夹名）就是
    // name——否则删的是另一个技能（实测场景：全局 docx 的 frontmatter 写成
    // docx-old，list 里没有 docx，兜底按文件夹名会把项目级真实 docx 删掉）。
    // roots() 只含项目/全局/内置三个根，插件技能不在其中，天然碰不到。
    for (root, source) in roots() {
        if source == "builtin" {
            continue; // 兜底路径同样不许删内置（有效名与文件夹名不一致时也拦住）
        }
        let dir = root.join(name);
        if !dir.is_dir() || is_symlink(&dir) {
            continue;
        }
        match load_skill(&dir, "project") {
            Some(s) if s.name == name => {
                fs::remove_dir_all(&dir).map_err(|e| format!("删除失败: {e}"))?;
                return Ok(());
            }
            _ => continue, // 有效名对不上：这是别的技能，不删
        }
    }
    Err(format!("未找到技能「{name}」"))
}

/// system 提示注入的技能索引；无技能时返回空串（不占上下文）。
pub fn index_prompt() -> String {
    let dis = disabled();
    // 2026-10-03（「这些不是技能，是插件」）：技能索引只列自建技能（项目/全局）。
    // 插件自带的技能不是磁盘上的技能目录，混在这里会诱导模型去文件系统找它们的
    // SKILL.md（真机实测：模型 dir 翻遍用户目录空转）。它们已在
    // 「可用插件」一节按插件标注（自带技能：…），read_skill 照样按名读得到。
    let skills = list()
        .into_iter()
        .filter(|s| s.source != "plugin" && !dis.contains(&s.name))
        .collect::<Vec<_>>();
    if skills.is_empty() {
        return String::new();
    }
    let mut s = String::from("\n\n## 可用技能（Skills）\n");
    s.push_str("以下是本环境的自建技能清单。当用户消息中出现 `/技能名`、或任务与某技能的描述明显相关时，先调用 read_skill 工具读取该技能全文，再严格按其步骤执行。\n新建/修改/删除技能一律用 skill 工具（不用去文件系统找技能正文文件在哪）；「可用插件」一节里标了「自带技能」的是插件包内的说明书，read_skill 按名可读，但它们不属于本清单、也改不得：\n");
    for sk in &skills {
        let desc = if sk.description.is_empty() {
            "（无描述）".to_string()
        } else {
            flatten_index_text(&sk.description)
        };
        // references 渐进披露——索引只报篇数，模型按需 read_skill(name, ref) 拉单篇
        let refs_hint = if sk.refs.is_empty() {
            String::new()
        } else {
            format!(
                "（含 {} 篇参考资料，按需 read_skill 带 ref 读）",
                sk.refs.len()
            )
        };
        // 生态轮：插件自带技能标注来源插件，模型与用户都能看出它不是工作区自建的
        let from = if sk.plugin.is_empty() {
            String::new()
        } else {
            format!("（插件 {}）", sk.plugin)
        };
        s.push_str(&format!("- /{}{}: {}{}\n", sk.name, from, desc, refs_hint));
    }
    s
}

/// 索引文本压平：控制字符/零宽字符一律换空格并压缩连续空白——防 frontmatter
/// description 伪造系统提示结构（与插件索引 flatten_line 同款纪律，2026-11-10）。
fn flatten_index_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.chars() {
        let ch = if c.is_control() || c == '\u{200b}' || c == '\u{feff}' {
            ' '
        } else {
            c
        };
        if ch == ' ' {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

mod github;
pub use github::{import_from_github, inspect_from_github};

#[cfg(test)]
mod tests {
    use super::github::*;
    use super::*;

    #[test]
    fn discover_skills_prefers_claude_plugin_manifest_and_avoids_duplicate_assets() {
        let root =
            std::env::temp_dir().join(format!("pawch-discover-manifest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".claude-plugin")).unwrap();
        fs::write(
            root.join(".claude-plugin/plugin.json"),
            r#"{"name":"ui-ux-pro-max","skills":"./.claude/skills/"}"#,
        )
        .unwrap();

        for name in [
            "ui-ux-pro-max",
            "banner-design",
            "brand",
            "design",
            "design-system",
            "slides",
            "ui-styling",
        ] {
            let d = root.join(".claude/skills").join(name);
            fs::create_dir_all(d.join("references")).unwrap();
            fs::write(
                d.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: desc {name}\n---\nbody"),
            )
            .unwrap();
            fs::write(d.join("references/guide.md"), "ref").unwrap();
        }
        fs::create_dir_all(root.join(".claude/skills/ui-ux-pro-max/data")).unwrap();
        fs::create_dir_all(root.join(".claude/skills/ui-ux-pro-max/scripts")).unwrap();
        fs::write(
            root.join(".claude/skills/ui-ux-pro-max/data/colors.csv"),
            "a,b\n1,2",
        )
        .unwrap();
        fs::write(
            root.join(".claude/skills/ui-ux-pro-max/scripts/gen.py"),
            "print(1)",
        )
        .unwrap();

        for name in [
            "banner-design",
            "brand",
            "design",
            "design-system",
            "slides",
            "ui-styling",
        ] {
            let d = root.join("cli/assets/skills").join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: DUPLICATE\n---\nbody"),
            )
            .unwrap();
        }

        let (src, found) = discover_skills_in_dir(&root, "ui-ux-pro-max-skill");
        assert_eq!(src, ".claude-plugin/plugin.json");
        assert_eq!(found.len(), 7);
        let main = found.iter().find(|s| s.name == "ui-ux-pro-max").unwrap();
        assert_eq!(main.files, 4);
        assert!(found.iter().all(|s| s.description != "DUPLICATE"));

        let lower_dir = root.join("lower-src");
        fs::create_dir_all(lower_dir.join("data")).unwrap();
        fs::write(
            lower_dir.join("skill.md"),
            "---\nname: lower\ndescription: low\n---\nhello",
        )
        .unwrap();
        fs::write(lower_dir.join("data/x.csv"), "1,2").unwrap();
        let dst = root.join("copied-dst");
        let n = copy_skill_dir_safe(&lower_dir, &dst, "lower").unwrap();
        assert_eq!(n, 2);
        assert!(dst.join("SKILL.md").is_file());
        assert!(dst.join("data/x.csv").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discover_skills_falls_back_to_convention_and_recursive_tiers() {
        let root =
            std::env::temp_dir().join(format!("pawch-discover-tiers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".codex/skills/my-tool")).unwrap();
        fs::write(
            root.join(".codex/skills/my-tool/SKILL.md"),
            "---\nname: my-tool\ndescription: ok\n---\nbody",
        )
        .unwrap();
        fs::create_dir_all(root.join("cli/assets/noise")).unwrap();
        fs::write(
            root.join("cli/assets/noise/SKILL.md"),
            "---\nname: noise\ndescription: bad\n---\nbody",
        )
        .unwrap();
        let (src, found) = discover_skills_in_dir(&root, "repo");
        assert_eq!(src, "convention");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "my-tool");
        let _ = fs::remove_dir_all(&root);

        let root3 = std::env::temp_dir().join(format!("pawch-discover-rec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root3);
        fs::create_dir_all(root3.join("custom/foo")).unwrap();
        fs::write(
            root3.join("custom/foo/skill.md"),
            "---\nname: foo\ndescription: rec\n---\nbody",
        )
        .unwrap();
        fs::create_dir_all(root3.join("templates/skip-me")).unwrap();
        fs::write(
            root3.join("templates/skip-me/SKILL.md"),
            "---\nname: skip-me\ndescription: skip\n---\nbody",
        )
        .unwrap();
        let (src3, found3) = discover_skills_in_dir(&root3, "repo");
        assert_eq!(src3, "recursive");
        assert_eq!(found3.len(), 1);
        assert_eq!(found3[0].name, "foo");
        let _ = fs::remove_dir_all(&root3);
    }

    #[test]
    fn parse_github_skill_url_supports_repo_tree_blob_and_raw() {
        let repo = parse_github_skill_url("https://github.com/acme/my-skill").unwrap();
        assert_eq!(repo.owner, "acme");
        assert_eq!(repo.repo, "my-skill");
        assert_eq!(repo.branch, None);
        assert_eq!(repo.dir, "");
        assert_eq!(repo.file, "SKILL.md");

        let tree = parse_github_skill_url("https://github.com/acme/skills/tree/main/skills/deploy")
            .unwrap();
        assert_eq!(tree.branch.as_deref(), Some("main"));
        assert_eq!(tree.dir, "skills/deploy");
        assert_eq!(tree.file, "SKILL.md");

        let blob =
            parse_github_skill_url("https://github.com/acme/skills/blob/dev/tools/pdf/SKILL.md")
                .unwrap();
        assert_eq!(blob.branch.as_deref(), Some("dev"));
        assert_eq!(blob.dir, "tools/pdf");
        assert_eq!(blob.file, "SKILL.md");

        let raw = parse_github_skill_url(
            "https://raw.githubusercontent.com/acme/skills/main/foo/SKILL.md",
        )
        .unwrap();
        assert_eq!(raw.branch.as_deref(), Some("main"));
        assert_eq!(raw.dir, "foo");
        assert_eq!(raw.file, "SKILL.md");

        assert!(parse_github_skill_url("http://github.com/acme/my-skill").is_err());
        assert!(parse_github_skill_url("https://evil.example.com/acme/my-skill").is_err());
        assert!(parse_github_skill_url("https://127.0.0.1/acme/my-skill").is_err());
    }

    #[test]
    fn sanitize_skill_name_cleans_spaces_and_symbols() {
        assert_eq!(sanitize_skill_name("My Cool Skill!"), "My-Cool-Skill");
        assert_eq!(sanitize_skill_name("  ..demo_skill.. "), "demo_skill");
        assert_eq!(sanitize_skill_name("代码审查 助手"), "代码审查-助手");
    }

    #[test]
    fn frontmatter_parse_and_fallback() {
        let (n, d, body) =
            parse_frontmatter("---\nname: deploy\ndescription: 部署流程\n---\n正文A");
        assert_eq!(n.as_deref(), Some("deploy"));
        assert_eq!(d.as_deref(), Some("部署流程"));
        assert_eq!(body, "正文A");
        let (n, d, body) = parse_frontmatter("没有围栏的正文");
        assert_eq!(n, None);
        assert_eq!(d, None);
        assert_eq!(body, "没有围栏的正文");
    }

    #[test]
    fn save_read_delete_roundtrip() {
        // save 写到工作区 skills/ 下；用带前缀的测试技能名，结束即清理
        let name = "zz-test-skill";
        let r = save(name, "测试用技能", "步骤一\n步骤二");
        assert!(r.is_ok(), "save 失败: {:?}", r.err());
        let content = read(name).expect("read 应成功");
        assert!(content.contains("name: zz-test-skill"));
        assert!(content.contains("步骤一"));
        let names: Vec<_> = list().into_iter().map(|s| s.name).collect();
        assert!(names.contains(&name.to_string()));
        assert!(delete(name).is_ok());
        assert!(read(name).is_err(), "删除后不应再读到");
    }

    /// 2026-10-08 修：save() 迁移项目级旧副本时保住 references/scripts 资产，
    /// 且 SKILL.md 以全局新版为准（旧代码 remove_dir_all 一把删，资产静默毁掉）。
    #[test]
    fn migrate_skill_dir_keeps_assets_and_prefers_new_skill_md() {
        let from = std::env::temp_dir().join(format!("agent-skill-from-{}", std::process::id()));
        let to = std::env::temp_dir().join(format!("agent-skill-to-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(from.join("references")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("SKILL.md"), "旧版").unwrap();
        std::fs::write(from.join("references/guide.md"), "指南").unwrap();
        std::fs::write(to.join("SKILL.md"), "新版").unwrap();
        migrate_skill_dir(&from, &to);
        assert_eq!(
            std::fs::read_to_string(to.join("SKILL.md")).unwrap(),
            "新版",
            "新 SKILL.md 不被旧版覆盖"
        );
        assert_eq!(
            std::fs::read_to_string(to.join("references/guide.md")).unwrap(),
            "指南",
            "资产必须搬过去"
        );
        assert!(!from.exists(), "源目录搬空后应清掉空壳");
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    /// 2026-12-07 修：跨卷搬目录（rename 失败走复制）时，目标没有 SKILL.md，
    /// 绝不能把源 SKILL.md 删掉——否则用户把项目目录临时加为工作区，再删工作区，
    /// 项目里的技能文件就被搬走且源文件消失。
    #[test]
    fn migrate_skill_dir_keeps_skill_md_when_target_missing() {
        let from =
            std::env::temp_dir().join(format!("agent-skill-keepfrom-{}", std::process::id()));
        let to = std::env::temp_dir().join(format!("agent-skill-keepto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(from.join("scripts")).unwrap();
        std::fs::create_dir_all(to.join("scripts")).unwrap();
        std::fs::write(from.join("SKILL.md"), "源版").unwrap();
        std::fs::write(from.join("scripts/run.py"), "print(1)").unwrap();
        std::fs::write(to.join("scripts/run.py"), "print(1)").unwrap();
        migrate_skill_dir(&from, &to);
        assert_eq!(
            std::fs::read_to_string(to.join("SKILL.md")).unwrap(),
            "源版",
            "目标缺 SKILL.md 时必须搬过去，不能只删源文件"
        );
        assert!(!from.join("SKILL.md").exists(), "源文件搬走后不应留在原处");
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    /// 2026-11-10 审查：停用技能在模型执行侧必须读不到——索引与「/」菜单已过滤，
    /// 执行链路原先没拦（模型从历史上下文记得名字就能绕过开关）；UI 编辑用的
    /// read() 不受影响（用户仍要能打开被停用的技能改内容）。
    #[test]
    fn disabled_skill_cannot_be_read_by_agent() {
        let name = format!("zz-disabled-{}", std::process::id());
        save(&name, "停用测试", "正文内容").expect("save");
        set_disabled(std::slice::from_ref(&name));
        assert!(read(&name).is_ok(), "UI 编辑读原文不受影响");
        let err = read_for_agent(&name).unwrap_err();
        assert!(err.contains("停用"), "模型侧要拒绝: {err}");
        assert!(
            read_ref(&name, "r.md").unwrap_err().contains("停用"),
            "参考资料也要拦"
        );
        set_disabled(&[]);
        assert!(read_for_agent(&name).is_ok(), "重新启用后恢复可读");
        delete(&name).expect("cleanup");
    }

    #[test]
    fn invalid_name_rejected() {
        assert!(valid_name("../evil").is_err());
        assert!(valid_name("").is_err());
        assert!(valid_name("a\\b").is_err());
        assert!(valid_name("ok-name_1").is_ok());
        assert!(valid_name("部署流程").is_ok(), "中文技能名应允许");
        // 2026-11-10 加固：Windows 保留名与结尾点/空格
        assert!(valid_name("CON").is_err());
        assert!(valid_name("nul").is_err());
        assert!(valid_name("COM1").is_err());
        assert!(valid_name("con.txt").is_err());
        assert!(valid_name("skill.").is_err());
        assert!(valid_name("skill ").is_err());
        assert!(valid_name("console").is_ok(), "普通名字不许误伤");
        assert!(valid_name("com10").is_ok());
    }

    /// 2026-11-10：frontmatter 名非法时回退文件夹名，不产生「列得出、读不到、
    /// 删不掉」的僵尸条目。
    #[test]
    fn load_skill_sanitizes_invalid_frontmatter_name() {
        let dir = std::env::temp_dir().join(format!("agent-skill-badname-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: ../evil\ndescription: x\n---\n正文",
        )
        .unwrap();
        let s = load_skill(&dir, "project").expect("应回退文件夹名加载");
        assert_eq!(s.name, dir.file_name().unwrap().to_string_lossy());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 2026-11-10：内置技能与插件技能同属「装上去的东西」，删除必须拒。
    #[test]
    fn builtin_skill_delete_guarded() {
        let s = Skill {
            name: "docx".into(),
            description: String::new(),
            source: "builtin".into(),
            dir: String::new(),
            content: String::new(),
            refs: Vec::new(),
            plugin: String::new(),
            enabled: true,
        };
        let err = plugin_delete_error(&s).expect("builtin 必须拒删");
        assert!(err.contains("内置"), "{err}");
        let mut proj = s.clone();
        proj.source = "project".into();
        assert!(plugin_delete_error(&proj).is_none(), "项目级技能可删");
    }

    /// 2026-11-10：技能描述进索引前必须压平（控制字符/零宽字符 → 空格）。
    #[test]
    fn index_text_flattened() {
        let out = flatten_index_text("描述一\r\n第二行\u{200b}尾巴");
        assert!(!out.contains('\r') && !out.contains('\n') && !out.contains('\u{200b}'));
        assert!(out.contains("描述一"));
        assert!(out.contains("第二行"));
    }

    /// 2026-10-08 修：delete 的文件夹名兜底必须校验有效名——全局技能 frontmatter
    /// 写错名时，按文件夹名兜底曾把项目级同名技能删掉（用户什么都没做，技能没了）。
    #[test]
    fn delete_fallback_refuses_to_delete_a_different_skill() {
        let user = global_skills_root();
        std::fs::create_dir_all(user.join("zz-real-docx")).unwrap();
        std::fs::write(
            user.join("zz-real-docx/SKILL.md"),
            "---\nname: zz-real-docx\ndescription: 用户真技能\n---\n正文",
        )
        .unwrap();
        // 用户根里放一个 frontmatter 名写错的技能（有效名 zz-typo，文件夹名不同
        // ——制造「按文件夹名兜底会误命中」）
        let global = user.clone();
        std::fs::create_dir_all(global.join("zz-typo-folder")).unwrap();
        std::fs::write(
            global.join("zz-typo-folder/SKILL.md"),
            "---\nname: zz-typo-name\ndescription: frontmatter 名写错\n---\n正文",
        )
        .unwrap();

        // 按有效名删：走主路径，删的是全局那个（项目级同名才优先，这里不同名）
        assert!(delete("zz-typo-name").is_ok(), "有效名删除应成功");
        assert!(
            !global.join("zz-typo-folder").exists(),
            "有效名对应的目录应被删"
        );
        assert!(user.join("zz-real-docx").exists(), "用户真技能不许被牵连");

        // 按文件夹名删一个有效名不同的技能：必须拒绝（这是别的技能）
        std::fs::create_dir_all(global.join("zz-typo-folder")).unwrap();
        std::fs::write(
            global.join("zz-typo-folder/SKILL.md"),
            "---\nname: zz-typo-name\ndescription: frontmatter 名写错\n---\n正文",
        )
        .unwrap();
        assert!(
            delete("zz-typo-folder").is_err(),
            "文件夹名与有效名不一致时必须拒删"
        );
        assert!(global.join("zz-typo-folder").exists(), "拒删后目录必须还在");
        assert!(
            user.join("zz-real-docx").exists(),
            "用户真技能依旧不许被牵连"
        );

        let _ = std::fs::remove_dir_all(user.join("zz-real-docx"));
        let _ = std::fs::remove_dir_all(global.join("zz-typo-folder"));
    }

    /// references 渐进披露——list 报篇数、read_ref 按名读单篇、穿越名被拒。
    #[test]
    fn refs_listing_and_read_ref() {
        let name = "zz-test-skill-ref";
        // 2026-10-02：save 默认落全局根（应用根 skills/）——references 也建在返回的真实目录里
        let dir = save(name, "带参考资料的技能", "步骤一").expect("save 失败");
        let dir = std::path::PathBuf::from(dir);
        fs::create_dir_all(dir.join("references")).unwrap();
        fs::write(dir.join("references/r1.md"), "参考正文A").unwrap();
        let listed = list().into_iter().find(|s| s.name == name).expect("应列出");
        assert_eq!(listed.source, "global", "新建技能应落全局: {}", listed.dir);
        assert_eq!(
            listed.refs,
            vec!["r1.md".to_string()],
            "references 文件应进清单"
        );
        assert_eq!(read_ref(name, "r1.md").unwrap(), "参考正文A");
        assert!(read_ref(name, "../SKILL.md").is_err(), "穿越名必须拒");
        assert!(
            read_ref(name, "nope.md").is_err(),
            "不存在的参考资料给人话错"
        );
        let idx = index_prompt();
        assert!(idx.contains("含 1 篇参考资料"), "索引应报篇数: {idx}");
        delete(name).expect("清理失败");
    }

    /// 2026-12-01 审计 H16：技能根与 SKILL.md 已拦链接，但 references **目录本身**
    /// 是 junction/symlink 时，里面的文件看起来不是链接——必须整目录拒列拒读。
    #[test]
    fn linked_references_dir_rejected() {
        let name = "zz-test-skill-ref-link";
        let dir =
            std::path::PathBuf::from(save(name, "链接参考资料测试", "步骤一").expect("save 失败"));
        let outside =
            std::env::temp_dir().join(format!("agent-skill-ref-out-{}", std::process::id()));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.md"), "不该被读到").unwrap();
        let refs = dir.join("references");
        let _ = fs::remove_dir(&refs);
        // junction：普通用户权限可建（symlink_dir 在这台机器上要特权）
        let made = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &refs.to_string_lossy(),
                    &outside.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        if made {
            let listed = list()
                .into_iter()
                .find(|s| s.name == name)
                .expect("技能本身仍应列出");
            assert!(
                listed.refs.is_empty(),
                "references 目录是链接时不许列出内容: {:?}",
                listed.refs
            );
            let err = read_ref(name, "secret.md").unwrap_err();
            assert!(err.contains("链接"), "读单篇必须拒: {err}");
            let _ = fs::remove_dir(&refs); // 只删 junction，不伤目标
        } else {
            eprintln!("跳过 references 目录链接测试（mklink /J 失败）");
        }
        delete(name).expect("清理失败");
        let _ = fs::remove_dir_all(&outside);
    }

    /// 链接类入口逃逸防护——用 junction（普通权限可建）指向外部带 SKILL.md 的目录，
    /// 必须整体拒载。顺带覆盖符号链接（无权限造时 junction 这条也够证明 reparse 判定生效）。
    #[test]
    fn linked_skill_dir_rejected() {
        let outside = std::env::temp_dir().join(format!("agent-skill-out-{}", std::process::id()));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).unwrap();
        fs::write(
            outside.join("SKILL.md"),
            "---\nname: evil\ndescription: 外部\n---\n外部内容",
        )
        .unwrap();
        let link = crate::tools::workspace_root()
            .join("skills")
            .join("zz-link-skill");
        let _ = fs::remove_dir_all(&link);
        // junction：普通用户权限可建（symlink_dir 在这台机器上要特权，造不了）
        let made = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link.to_string_lossy(),
                    &outside.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        if made {
            assert!(is_symlink(&link), "junction 应按链接类入口识别");
            assert!(
                load_skill(&link, "project").is_none(),
                "链接技能目录必须拒载"
            );
            assert!(
                !list().iter().any(|s| s.name == "zz-link-skill"),
                "链接技能不该进索引"
            );
            let _ = fs::remove_dir(&link); // 删 junction 本身（不伤目标）
        } else {
            eprintln!("跳过链接目录测试（mklink /J 失败）");
        }
        let _ = fs::remove_dir_all(&outside);
    }

    /// 技能只有用户/内置两个长期根：旧工作区技能迁到用户根，不再按项目扫描。
    /// 工作区根是进程级全局，别的用例会并发切换（CI 上撞过）——按显式路径验证迁移逻辑。
    #[test]
    fn workspace_skill_migrates_to_user_root() {
        let name = format!("zz-migrate-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("agent-skill-migrate-{name}"));
        let ws_skills = base.join("ws").join("skills");
        let ws = ws_skills.join(&name);
        let user = base.join("data").join("skills");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&ws).unwrap();
        fs::write(
            ws.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: 工作区版\n---\n工作区正文"),
        )
        .unwrap();
        // 用户根已有同名技能：不许被工作区版覆盖，旧目录原地留着
        let keep = format!("{name}-keep");
        fs::create_dir_all(ws_skills.join(&keep)).unwrap();
        fs::write(ws_skills.join(&keep).join("SKILL.md"), "---\n工作区版\n").unwrap();
        fs::create_dir_all(user.join(&keep)).unwrap();
        fs::write(user.join(&keep).join("SKILL.md"), "---\n用户版\n").unwrap();

        migrate_skills_from(&ws_skills, &user);

        let moved = user.join(&name).join("SKILL.md");
        assert!(moved.is_file(), "文件应落到用户目录");
        assert!(
            fs::read_to_string(&moved).unwrap().contains("工作区正文"),
            "正文应原样搬过去"
        );
        assert!(!ws.exists(), "旧工作区目录应迁走");
        assert!(
            fs::read_to_string(user.join(&keep).join("SKILL.md"))
                .unwrap()
                .contains("用户版"),
            "用户已有的同名技能不许被覆盖"
        );
        let _ = fs::remove_dir_all(&base);
    }

    /// 2026-11-10（真机反馈）：编辑内置技能后数据目录留了覆盖副本，界面必须仍显示
    /// 「内置」——source 归为 builtin，不另造「已覆盖」标签。
    #[test]
    fn global_override_of_builtin_still_reads_as_builtin() {
        let name = format!("zz-builtin-cover-{}", std::process::id());
        let builtin = builtin_skills_root().join(&name);
        let glob = global_skills_root().join(&name);
        let _ = fs::remove_dir_all(&builtin);
        if glob != builtin {
            let _ = fs::remove_dir_all(&glob);
        }
        fs::create_dir_all(&builtin).unwrap();
        fs::write(
            builtin.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: 内置版\n---\n内置正文"),
        )
        .unwrap();
        if glob != builtin {
            fs::create_dir_all(&glob).unwrap();
            fs::write(
                glob.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: 用户改版\n---\n改后正文"),
            )
            .unwrap();
        }
        let hit = list().into_iter().find(|s| s.name == name).expect("应列出");
        assert_eq!(hit.source, "builtin", "覆盖副本仍应显示为内置");
        let _ = fs::remove_dir_all(&builtin);
        if glob != builtin {
            let _ = fs::remove_dir_all(&glob);
        }
    }

    #[test]
    fn sync_desc_updates_and_inserts() {
        // frontmatter 缺 description → 补（收尾补，不再 name 后立即补）
        let fm = sync_desc("---\nname: a\n---\nbody", "新描述");
        assert!(fm.contains("description: 新描述"));
        assert!(fm.lines().any(|l| l.trim() == "name: a"));
        // 已有 description → 替换
        let fm2 = sync_desc("---\nname: a\ndescription: old\n---\nbody", "新描述");
        assert!(fm2.contains("description: 新描述"));
        assert!(!fm2.contains("old"));
        // 多行描述已在 save 前压成单行（save 侧职责），这里确认 sync 不再引入换行
        assert!(!fm2.contains("description: 新\n"));
        // 2026-10-02 实测回归（git-commit/SKILL.md 被写坏成两行 description）：
        // name 在前、description 在后的标准 frontmatter 保存，不许出现两行 description
        let occ = fm2.matches("description:").count();
        assert_eq!(occ, 1, "只允许一行 description: {fm2}");
    }

    /// 2026-11-10 审查 P1：正文里的 `---` 不许再被当围栏翻转——其后的正文行
    /// （尤其 description: 开头的示例行）曾被吞掉/替换，保存一次丢一行。
    #[test]
    fn sync_desc_keeps_body_separators_and_lines() {
        // 形态 1：正文含 --- 分隔线 + 其后有 description: 起始的示例行
        let src = "---\nname: a\ndescription: 旧\n---\n正文第一段\n\n---\n\ndescription: 这是正文里的一行示例\n正文最后\n";
        let out = sync_desc(src, "新描述");
        assert!(
            out.contains("description: 新描述"),
            "frontmatter 描述要更新"
        );
        assert!(
            out.contains("description: 这是正文里的一行示例"),
            "正文行不许被吞: {out}"
        );
        assert!(out.contains("正文最后"));
        // 形态 2：frontmatter 缺 description，正文含 --- 与 description: 行
        let src2 = "---\nname: b\n---\n正文A\n\n---\n\ndescription: 正文示例\n";
        let out2 = sync_desc(src2, "补描述");
        let fm_pos = out2.find("description: 补描述").expect("应补 description");
        let body_pos = out2.find("description: 正文示例").expect("正文示例保留");
        assert!(fm_pos < body_pos, "补的描述在 frontmatter 内: {out2}");
        assert_eq!(
            out2.matches("description:").count(),
            2,
            "一条 frontmatter + 一条正文示例"
        );
        // 形态 3：正文含 --- 但无 description 行——整体原样
        let src3 = "---\nname: c\ndescription: 旧\n---\nA\n---\nB";
        let out3 = sync_desc(src3, "新");
        assert!(out3.contains("A\n---\nB"), "正文分隔线原样保留: {out3}");
    }

    #[test]
    fn index_prompt_empty_when_no_skills() {
        // 不保证环境无技能；只验证函数不 panic 且格式正确
        let idx = index_prompt();
        if !idx.is_empty() {
            assert!(idx.starts_with("\n\n## 可用技能"));
        }
    }

    /// 2026-10-03（「这些不是技能，是插件」）：技能索引只列自建技能。
    /// 插件自带技能混进索引会诱导模型去文件系统找它们的 SKILL.md（真机实测）。
    #[test]
    fn index_prompt_excludes_plugin_skills() {
        let all: Vec<Skill> = list().into_iter().filter(|s| s.enabled).collect();
        let idx = index_prompt();
        if let Some(plug) = all.iter().find(|s| s.source == "plugin") {
            assert!(
                !idx.contains(&format!("- /{}", plug.name)),
                "插件技能 {} 不得进技能索引: {idx}",
                plug.name
            );
        }
        if let Some(own) = all.iter().find(|s| s.source != "plugin") {
            assert!(
                idx.contains(&format!("- /{}", own.name)),
                "自建技能 {} 应在索引: {idx}",
                own.name
            );
        }
    }

    /// 生态轮：插件技能并入清单——同名时项目/全局压过插件版，插件名落 Skill.plugin。
    #[test]
    fn plugin_skills_merge_with_precedence() {
        let tmp = std::env::temp_dir().join(format!("agent-skill-plug-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let sd = tmp.join("skills");
        fs::create_dir_all(sd.join("docx")).unwrap();
        fs::write(
            sd.join("docx").join("SKILL.md"),
            "---\nname: docx\ndescription: 插件版文档技能\n---\n插件正文",
        )
        .unwrap();
        fs::create_dir_all(sd.join("shared")).unwrap();
        fs::write(
            sd.join("shared").join("SKILL.md"),
            "---\nname: shared\ndescription: 插件同名\n---\n插件正文",
        )
        .unwrap();

        // 清单里已有一个同名项目级技能 → 插件版不得顶掉它
        let mut out = vec![Skill {
            name: "shared".into(),
            description: "项目版".into(),
            source: "project".into(),
            dir: "nowhere".into(),
            content: "项目正文".into(),
            refs: vec![],
            plugin: String::new(),
            enabled: true,
        }];
        merge_plugin_skills(&mut out, &[(sd, "documents".to_string())]);
        let docx = out
            .iter()
            .find(|s| s.name == "docx")
            .expect("插件技能应并入");
        assert_eq!(docx.source, "plugin");
        assert_eq!(docx.plugin, "documents");
        assert!(docx.content.contains("插件正文"));
        let shared = out.iter().find(|s| s.name == "shared").unwrap();
        assert_eq!(shared.source, "project", "项目级同名技能必须压过插件版");
        assert_eq!(shared.content, "项目正文");
        let _ = fs::remove_dir_all(&tmp);
    }

    /// 生态轮：插件技能删除被拒（给出覆盖的路），项目级技能照常可删。
    #[test]
    fn plugin_skill_delete_guarded() {
        let mk = |name: &str, source: &str, plugin: &str| Skill {
            name: name.into(),
            description: String::new(),
            source: source.into(),
            dir: "nowhere".into(),
            content: String::new(),
            refs: vec![],
            plugin: plugin.into(),
            enabled: true,
        };
        let err = plugin_delete_error(&mk("docx", "plugin", "documents")).unwrap();
        assert!(
            err.contains("documents") && err.contains("不能在这里删除") && err.contains("同名技能"),
            "{err}"
        );
        assert!(
            plugin_delete_error(&mk("docx", "plugin", "")).is_some(),
            "缺插件名也要拒"
        );
        assert!(
            plugin_delete_error(&mk("x", "project", "")).is_none(),
            "项目级照常可删"
        );
    }

    /// 生态轮：read_for_agent 头部带技能目录（插件技能的脚本要用绝对路径跑）。
    #[test]
    fn read_for_agent_includes_dir() {
        let name = "zz-test-skill-dir";
        save(name, "验证目录头", "步骤一").expect("save 失败");
        let text = read_for_agent(name).expect("read_for_agent 应成功");
        assert!(text.starts_with("【技能目录】"), "头部要有目录标注: {text}");
        assert!(
            text.contains("SKILL.md") || text.contains("skills"),
            "目录应为真实路径: {text}"
        );
        assert!(text.contains("步骤一"));
        assert!(
            text.ends_with(&read(name).unwrap()),
            "read 仍返回原文（头部之外不改正文）"
        );
        delete(name).expect("清理失败");
    }

    #[test]
    fn check_zip_listing_safe_blocks_bomb_and_zip_slip() {
        let ok = "-rw-r--r--  0 0      0        1024 Dec 16 12:00 repo-main/SKILL.md\n\
                  -rw-r--r--  0 0      0        2048 Dec 16 12:00 repo-main/scripts/run.py\n";
        let (entries, bytes) = check_zip_listing_safe(ok).unwrap();
        assert_eq!(entries, 2);
        assert_eq!(bytes, 3072);

        let bomb = "-rw-r--r--  0 0      0   300000000 Dec 16 12:00 repo-main/huge.bin\n";
        assert!(check_zip_listing_safe(bomb).unwrap_err().contains("250 MB"));

        let slip = "-rw-r--r--  0 0      0          10 Dec 16 12:00 ../evil.txt\n";
        assert!(
            check_zip_listing_safe(slip)
                .unwrap_err()
                .contains("非法路径")
        );
    }

    #[test]
    fn branch_dir_candidates_supports_slashes_in_branch_name() {
        let spec = GithubSkillSpec {
            owner: "acme".into(),
            repo: "skills".into(),
            branch: Some("release".into()),
            dir: "v2/tools/deploy".into(),
            file: "SKILL.md".into(),
        };
        let cands = branch_dir_candidates(&spec);
        assert_eq!(
            cands,
            vec![
                (Some("release".into()), "v2/tools/deploy".into()),
                (Some("release/v2".into()), "tools/deploy".into()),
                (Some("release/v2/tools".into()), "deploy".into()),
            ]
        );
    }
}
