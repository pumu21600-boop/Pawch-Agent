//! Git Worktree 可选隔离（同仓库多对话并发改代码时互不踩现场）。
//!
//! 隔离目录统一落在 `<data_root>/worktrees/<session_id>`，不污染用户项目根目录；
//! 会话元数据里仍保留 `repo_root` 作为归属工作区，仅将本会话运行时 `pinned_ws`、
//! Git 面板与终端面板切到 `worktree.path`。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
pub struct WorktreeInfo {
    /// 主仓库根目录（用于侧栏项目分组与合回目标）
    pub repo_root: String,
    /// Worktree 隔离目录路径
    pub path: String,
    /// Worktree 使用的临时分支名（如 `pawch/a1b2c3d4`）
    pub branch: String,
    /// 创建时的基线分支/提交
    pub base_branch: String,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct WorktreeStatus {
    pub exists: bool,
    pub repo_root: String,
    pub path: String,
    pub branch: String,
    pub base_branch: String,
    #[ts(type = "number")]
    pub dirty_count: usize,
    #[ts(type = "number")]
    pub ahead_commits: usize,
}

/// 去掉 Windows `std::fs::canonicalize` 产生的 `\\?\` 扩展路径前缀，避免 Git for Windows
/// 将 `--git-dir \\?\...` 传给配置读取器时触发 `unknown error occurred while reading the configuration files`。
pub(crate) fn strip_win_verbatim(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    p
}

/// 若 `dir` 是一个 git worktree（其 `.git` 为指向 `<repo>/.git/worktrees/<name>` 的文件），
/// 返回对应的主仓库根目录；否则返回 `None`。纯文件读取，零子进程开销。
pub fn main_repo_root(dir: &Path) -> Option<PathBuf> {
    let dot_git = dir.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&dot_git).ok()?;
    let raw = content.trim().strip_prefix("gitdir:")?.trim();
    let gitdir = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        dir.join(raw)
    };
    let worktrees_dir = gitdir.parent()?;
    if worktrees_dir.file_name().and_then(|n| n.to_str()) != Some("worktrees") {
        return None;
    }
    let dot_git_dir = worktrees_dir.parent()?;
    if dot_git_dir.file_name().and_then(|n| n.to_str()) != Some(".git") {
        return None;
    }
    let repo_root = dot_git_dir.parent()?;
    if repo_root.is_dir() {
        Some(strip_win_verbatim(repo_root.to_path_buf()))
    } else {
        None
    }
}

/// 读取 `repo_root` 中指定分支当前的 commit hash；分支不存在或失败返回 `None`。
pub fn branch_head(repo_root: &Path, branch: &str) -> Option<String> {
    let bin = git_bin().ok()?;
    let b = branch.trim();
    if b.is_empty() || !repo_root.is_dir() {
        return None;
    }
    run_git(&bin, repo_root, &["rev-parse", "--verify", b])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 判断 Worktree 隔离分支是否已在本轮内干净地合并进了 `base_branch`：
/// 1. `base_branch` 的 HEAD 相对本轮开始前的 `base_head_before` 确实前进了（避免误删刚建好尚未改动的 Worktree）；
/// 2. `info.branch` 已是 `info.base_branch` 的祖先（`merge-base --is-ancestor` 为真，所有提交均已合入）；
/// 3. Worktree 工作区干净无未提交改动（`git status --porcelain` 为空，避免丢失脏文件）。
pub fn is_cleanly_merged(info: &WorktreeInfo, base_head_before: &str) -> bool {
    let wt_path = Path::new(&info.path);
    let repo_root = Path::new(&info.repo_root);
    if !wt_path.is_dir() || !repo_root.is_dir() || base_head_before.trim().is_empty() {
        return false;
    }
    let Ok(bin) = git_bin() else {
        return false;
    };
    let Some(base_after) = branch_head(repo_root, &info.base_branch) else {
        return false;
    };
    if base_after == base_head_before.trim() {
        return false;
    }
    if run_git(
        &bin,
        repo_root,
        &[
            "merge-base",
            "--is-ancestor",
            &info.branch,
            &info.base_branch,
        ],
    )
    .is_err()
    {
        return false;
    }
    // 忽略 Pawch 自身创建的 `.agent/`（影子仓库/截图目录），避免未配置 .gitignore 的仓库永远误判为脏工作区
    match run_git(&bin, wt_path, &["status", "--porcelain"]) {
        Ok(out) => out.lines().all(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return true;
            }
            let path = line.get(3..).unwrap_or(trimmed).trim().trim_matches('"');
            path == ".agent" || path.starts_with(".agent/") || path.starts_with(".agent\\")
        }),
        Err(_) => false,
    }
}

fn git_bin() -> Result<PathBuf, String> {
    crate::tools::git_exe()
}

fn run_git(bin: &Path, cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.current_dir(cwd).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .output()
        .map_err(|e| format!("执行 git {} 失败: {e}", args.join(" ")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("git {} 失败: {detail}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 解析工作区所属 Git 仓库顶层目录；非 Git 仓库返回明确错误。
pub fn repo_top_level(ws: &Path) -> Result<PathBuf, String> {
    let bin = git_bin()?;
    let top = run_git(&bin, ws, &["rev-parse", "--show-toplevel"])
        .map_err(|_| "当前工作区不是 Git 仓库，无法创建 Worktree 隔离分支".to_string())?;
    let p = PathBuf::from(top.trim());
    Ok(std::fs::canonicalize(&p).unwrap_or(p))
}

/// 在默认 `<data_root>/worktrees/<session_id>` 创建会话专属 Worktree。
pub fn create_worktree(ws: &Path, session_id: &str) -> Result<WorktreeInfo, String> {
    let root = crate::config::data_root().join("worktrees");
    create_worktree_at(ws, session_id, &root)
}

pub fn create_worktree_at(
    ws: &Path,
    session_id: &str,
    worktrees_root: &Path,
) -> Result<WorktreeInfo, String> {
    let bin = git_bin()?;
    let repo_root = repo_top_level(ws)?;
    if run_git(&bin, &repo_root, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Err(
            "当前 Git 仓库还没有任何提交，请先做一次初始提交后再启用 Worktree 隔离分支".to_string(),
        );
    }
    let base_branch = run_git(&bin, &repo_root, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|_| run_git(&bin, &repo_root, &["rev-parse", "--short", "HEAD"]))
        .map_err(|_| {
            "当前 Git 仓库还没有任何提交，请先做一次初始提交后再启用 Worktree 隔离分支".to_string()
        })?;

    std::fs::create_dir_all(worktrees_root).map_err(|e| format!("创建 worktrees 目录失败: {e}"))?;
    let wt_path = worktrees_root.join(session_id);
    if wt_path.exists() {
        return Err(format!("Worktree 目录已存在: {}", wt_path.display()));
    }

    let short: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let short = if short.is_empty() {
        "session".to_string()
    } else {
        short
    };
    let mut branch = format!("pawch/{short}");
    for suffix in 2..=20 {
        let check = run_git(
            &bin,
            &repo_root,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        );
        if check.is_err() {
            break;
        }
        branch = format!("pawch/{short}-{suffix}");
    }

    let wt_str = wt_path.to_string_lossy().to_string();
    run_git(
        &bin,
        &repo_root,
        &["worktree", "add", "-b", &branch, &wt_str, "HEAD"],
    )?;

    // 同步常见的未追踪本地环境变量文件，方便直接跑测试/脚本
    for env_name in [".env", ".env.local"] {
        let src = repo_root.join(env_name);
        let dst = wt_path.join(env_name);
        if src.is_file() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }

    let canon_wt = strip_win_verbatim(std::fs::canonicalize(&wt_path).unwrap_or(wt_path));
    let repo_root = strip_win_verbatim(repo_root);
    Ok(WorktreeInfo {
        repo_root: repo_root.display().to_string(),
        path: canon_wt.display().to_string(),
        branch,
        base_branch,
    })
}

fn is_agent_runtime_porcelain_line(line: &str) -> bool {
    let path = line.get(3..).unwrap_or("").trim().trim_matches('"');
    path == ".agent" || path.starts_with(".agent/") || path.starts_with(".agent\\")
}

/// 查询 Worktree 当前状态（是否存在、未提交文件数、领先提交数）。
pub fn status(info: &WorktreeInfo) -> WorktreeStatus {
    let wt_path = Path::new(&info.path);
    if !wt_path.is_dir() {
        return WorktreeStatus {
            exists: false,
            repo_root: info.repo_root.clone(),
            path: info.path.clone(),
            branch: info.branch.clone(),
            base_branch: info.base_branch.clone(),
            dirty_count: 0,
            ahead_commits: 0,
        };
    }
    let Ok(bin) = git_bin() else {
        return WorktreeStatus {
            exists: true,
            repo_root: info.repo_root.clone(),
            path: info.path.clone(),
            branch: info.branch.clone(),
            base_branch: info.base_branch.clone(),
            dirty_count: 0,
            ahead_commits: 0,
        };
    };
    let dirty_count = run_git(&bin, wt_path, &["status", "--porcelain"])
        .map(|s| {
            s.lines()
                .filter(|l| !l.trim().is_empty() && !is_agent_runtime_porcelain_line(l))
                .count()
        })
        .unwrap_or(0);
    let range = format!("{}..HEAD", info.base_branch);
    let ahead_commits = run_git(&bin, wt_path, &["rev-list", "--count", &range])
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    WorktreeStatus {
        exists: true,
        repo_root: info.repo_root.clone(),
        path: info.path.clone(),
        branch: info.branch.clone(),
        base_branch: info.base_branch.clone(),
        dirty_count,
        ahead_commits,
    }
}

/// 将 Worktree 中未提交的用户改动（跳过 `.agent` 运行时文件）自动暂存并提交到当前分支。
fn commit_worktree_changes(bin: &Path, wt_path: &Path, commit_msg: &str) -> Result<(), String> {
    let wt_dirty = run_git(bin, wt_path, &["status", "--porcelain"])?;
    let has_user_dirty = wt_dirty
        .lines()
        .any(|l| !l.trim().is_empty() && !is_agent_runtime_porcelain_line(l));
    if !has_user_dirty {
        return Ok(());
    }
    run_git(bin, wt_path, &["add", "-u"])?;
    let untracked = run_git(
        bin,
        wt_path,
        &["ls-files", "--others", "--exclude-standard"],
    )?;
    let to_add: Vec<&str> = untracked
        .lines()
        .map(str::trim)
        .filter(|p| {
            !p.is_empty()
                && *p != ".agent"
                && !p.starts_with(".agent/")
                && !p.starts_with(".agent\\")
        })
        .collect();
    for chunk in to_add.chunks(100) {
        let mut args = Vec::with_capacity(chunk.len() + 2);
        args.push("add");
        args.push("--");
        args.extend_from_slice(chunk);
        run_git(bin, wt_path, &args)?;
    }
    let staged = run_git(bin, wt_path, &["diff", "--cached", "--name-only"])?;
    if !staged.trim().is_empty() {
        run_git(bin, wt_path, &["commit", "-m", commit_msg])?;
    }
    Ok(())
}

/// 将 Worktree 中的改动自动提交并合并回主仓库当前分支；若无冲突则清理 Worktree 与临时分支。
pub fn merge_worktree(info: &WorktreeInfo) -> Result<String, String> {
    let bin = git_bin()?;
    let wt_path = Path::new(&info.path);
    let repo_root = Path::new(&info.repo_root);
    if !wt_path.is_dir() {
        return Err("Worktree 目录已不存在，无法合并".to_string());
    }
    if !repo_root.is_dir() {
        return Err("主仓库目录已不存在，无法合并".to_string());
    }

    commit_worktree_changes(
        &bin,
        wt_path,
        "chore(worktree): save session changes before merge",
    )?;

    let range = format!("HEAD..{}", info.branch);
    let ahead = run_git(&bin, repo_root, &["rev-list", "--count", &range])
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if ahead == 0 {
        remove_worktree(info, true)?;
        return Ok("Worktree 中没有新改动，已清理临时分支与目录".to_string());
    }

    let merge_msg = format!("Merge worktree branch {}", info.branch);
    if let Err(e) = run_git(
        &bin,
        repo_root,
        &["merge", "--no-ff", &info.branch, "-m", &merge_msg],
    ) {
        let conflicts = run_git(&bin, repo_root, &["diff", "--name-only", "--diff-filter=U"])
            .unwrap_or_default();
        let _ = run_git(&bin, repo_root, &["merge", "--abort"]);
        if !conflicts.trim().is_empty() {
            return Err(format!(
                "合并存在冲突（已回滚主仓库状态，Worktree 分支 {} 已保留）：\n{}",
                info.branch, conflicts
            ));
        }
        return Err(format!(
            "合并失败（Worktree 分支 {} 已保留）：{e}",
            info.branch
        ));
    }

    remove_worktree(info, true)?;
    Ok(format!(
        "已将分支 {} 合并回主仓库并清理 Worktree",
        info.branch
    ))
}

/// 子代理隔离 Worktree 结束时的收尾结果：
/// - `Clean`：无任何改动，已自动清理目录与临时分支；
/// - `Committed`：存在改动，已自动提交并保留分支，移除临时目录（绝不强行合并主工作区）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentWorktreeOutcome {
    Clean,
    Committed {
        branch: String,
        base_branch: String,
        commits: usize,
        diff_stat: String,
    },
}

/// 子代理结束时收尾 Worktree：
/// - 无新提交且无未提交改动 → 自动清理目录与临时分支，返回 `Clean`；
/// - 有改动 → 自动提交到临时分支、收集相对基线的 `diff --stat`，移除目录但保留分支，不合并主工作区。
pub fn finalize_subagent_worktree(
    info: &WorktreeInfo,
    label: &str,
) -> Result<SubagentWorktreeOutcome, String> {
    let bin = git_bin()?;
    let wt_path = Path::new(&info.path);
    if !wt_path.is_dir() {
        return Ok(SubagentWorktreeOutcome::Clean);
    }
    let st = status(info);
    if st.dirty_count == 0 && st.ahead_commits == 0 {
        remove_worktree(info, true)?;
        return Ok(SubagentWorktreeOutcome::Clean);
    }
    let clean_label: String = label
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(60)
        .collect();
    let msg = if clean_label.trim().is_empty() {
        "chore(subagent): save isolated worktree changes".to_string()
    } else {
        format!("chore(subagent): {}", clean_label.trim())
    };
    commit_worktree_changes(&bin, wt_path, &msg)?;
    let range = format!("{}..HEAD", info.base_branch);
    let commits = run_git(&bin, wt_path, &["rev-list", "--count", &range])
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if commits == 0 {
        remove_worktree(info, true)?;
        return Ok(SubagentWorktreeOutcome::Clean);
    }
    let diff_stat = run_git(&bin, wt_path, &["diff", "--stat", &range]).unwrap_or_default();
    remove_worktree(info, false)?;
    Ok(SubagentWorktreeOutcome::Committed {
        branch: info.branch.clone(),
        base_branch: info.base_branch.clone(),
        commits,
        diff_stat,
    })
}

/// 清理 Worktree 目录；`delete_branch = true` 时同时删除临时分支，`false` 时先提交未保存改动再保留分支。
pub fn remove_worktree(info: &WorktreeInfo, delete_branch: bool) -> Result<(), String> {
    let bin = git_bin()?;
    let repo_root = Path::new(&info.repo_root);
    let wt_path = Path::new(&info.path);
    if !delete_branch && wt_path.is_dir() {
        commit_worktree_changes(
            &bin,
            wt_path,
            "chore(worktree): save session changes before keeping branch",
        )?;
    }
    if repo_root.is_dir() {
        let wt_str = wt_path.to_string_lossy().to_string();
        if wt_path.exists() {
            let _ = run_git(&bin, repo_root, &["worktree", "remove", "--force", &wt_str]);
        }
        if wt_path.exists() {
            let _ = std::fs::remove_dir_all(wt_path);
        }
        let _ = run_git(&bin, repo_root, &["worktree", "prune"]);
        if delete_branch {
            let _ = run_git(&bin, repo_root, &["branch", "-D", &info.branch]);
        }
    } else if wt_path.exists() {
        std::fs::remove_dir_all(wt_path).map_err(|e| format!("清理 Worktree 目录失败: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_repo(dir: &Path) -> bool {
        let Ok(bin) = git_bin() else { return false };
        std::fs::create_dir_all(dir).unwrap();
        if run_git(&bin, dir, &["init"]).is_err() {
            return false;
        }
        let _ = run_git(&bin, dir, &["config", "user.email", "test@pawch.local"]);
        let _ = run_git(&bin, dir, &["config", "user.name", "Pawch Test"]);
        std::fs::write(dir.join("README.md"), "hello\n").unwrap();
        run_git(&bin, dir, &["add", "-A"]).unwrap();
        run_git(&bin, dir, &["commit", "-m", "init"]).unwrap();
        true
    }

    #[test]
    fn create_status_and_merge_roundtrip() {
        let tmp =
            std::env::temp_dir().join(format!("pawch-wt-merge-{}", uuid::Uuid::new_v4().simple()));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let info = create_worktree_at(&repo, "sess1234abcd", &wts).unwrap();
        assert!(Path::new(&info.path).is_dir());
        assert!(info.branch.starts_with("pawch/sess1234"));

        // 在 worktree 中改文件，主仓库不可见
        std::fs::write(Path::new(&info.path).join("feature.txt"), "from worktree\n").unwrap();
        assert!(!repo.join("feature.txt").exists());

        let st = status(&info);
        assert!(st.exists);
        assert_eq!(st.dirty_count, 1);

        let msg = merge_worktree(&info).unwrap();
        assert!(msg.contains("合并回主仓库"), "{msg}");
        assert!(
            repo.join("feature.txt").is_file(),
            "合并后主仓库应包含新文件"
        );
        assert!(
            !Path::new(&info.path).exists(),
            "合并后 worktree 目录应已清理"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn discard_removes_worktree_and_branch() {
        let tmp =
            std::env::temp_dir().join(format!("pawch-wt-drop-{}", uuid::Uuid::new_v4().simple()));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let info = create_worktree_at(&repo, "sessdrop99", &wts).unwrap();
        std::fs::write(Path::new(&info.path).join("tmp.txt"), "discard me\n").unwrap();
        remove_worktree(&info, true).unwrap();
        assert!(!Path::new(&info.path).exists());
        assert!(!repo.join("tmp.txt").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn merge_worktree_succeeds_when_agent_is_gitignored() {
        let tmp =
            std::env::temp_dir().join(format!("pawch-wt-ign-{}", uuid::Uuid::new_v4().simple()));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let bin = git_bin().unwrap();
        std::fs::write(repo.join(".gitignore"), ".agent\n").unwrap();
        let _ = run_git(&bin, &repo, &["add", ".gitignore"]);
        let _ = run_git(&bin, &repo, &["commit", "-m", "ignore .agent"]);

        let info = create_worktree_at(&repo, "sessign1", &wts).unwrap();
        let wt = Path::new(&info.path);
        std::fs::create_dir_all(wt.join(".agent/memory")).unwrap();
        std::fs::write(wt.join(".agent/memory/events.log"), "ev\n").unwrap();
        std::fs::write(wt.join("b.txt"), "hello b\n").unwrap();

        let st = status(&info);
        assert_eq!(st.dirty_count, 1);

        let msg = merge_worktree(&info).unwrap();
        assert!(msg.contains("合并回主仓库"), "{msg}");
        assert!(repo.join("b.txt").is_file(), "合并后主仓库应包含 b.txt");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn keep_branch_commits_uncommitted_changes_before_removing_worktree() {
        let tmp =
            std::env::temp_dir().join(format!("pawch-wt-keep-{}", uuid::Uuid::new_v4().simple()));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let bin = git_bin().unwrap();
        let info = create_worktree_at(&repo, "sesskeep1", &wts).unwrap();
        std::fs::write(Path::new(&info.path).join("kept.txt"), "keep me\n").unwrap();

        remove_worktree(&info, false).unwrap();
        assert!(!Path::new(&info.path).exists(), "Worktree 目录应已清理");
        assert!(!repo.join("kept.txt").exists(), "主仓库工作区不应被污染");

        let files = run_git(&bin, &repo, &["ls-tree", "-r", "--name-only", &info.branch]).unwrap();
        assert!(
            files.lines().any(|l| l.trim() == "kept.txt"),
            "保留的分支应包含未提交改动 kept.txt，实际: {files}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn finalize_subagent_worktree_cleans_or_commits_without_merging() {
        let tmp = std::env::temp_dir().join(format!(
            "pawch-wt-subagent-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let bin = git_bin().unwrap();

        // 1) 无改动：自动清理目录与临时分支
        let clean_info = create_worktree_at(&repo, "subclean1", &wts).unwrap();
        let out_clean = finalize_subagent_worktree(&clean_info, "只读调研").unwrap();
        assert_eq!(out_clean, SubagentWorktreeOutcome::Clean);
        assert!(!Path::new(&clean_info.path).exists());
        assert!(
            run_git(&bin, &repo, &["rev-parse", "--verify", &clean_info.branch]).is_err(),
            "无改动时应删除临时分支"
        );

        // 2) 有改动：自动提交并保留分支，绝不合并主工作区
        let dirty_info = create_worktree_at(&repo, "subdirty1", &wts).unwrap();
        std::fs::write(Path::new(&dirty_info.path).join("sub.txt"), "sub change\n").unwrap();
        let out_dirty = finalize_subagent_worktree(&dirty_info, "实现子模块").unwrap();
        match out_dirty {
            SubagentWorktreeOutcome::Committed {
                branch,
                commits,
                diff_stat,
                ..
            } => {
                assert_eq!(branch, dirty_info.branch);
                assert!(commits >= 1);
                assert!(diff_stat.contains("sub.txt"), "{diff_stat}");
            }
            other => panic!("expected Committed, got {other:?}"),
        }
        assert!(!Path::new(&dirty_info.path).exists(), "临时目录应已清理");
        assert!(!repo.join("sub.txt").exists(), "绝不强行合并主工作区");
        assert!(
            run_git(&bin, &repo, &["rev-parse", "--verify", &dirty_info.branch]).is_ok(),
            "改动分支应保留供主任务审阅合并"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn main_repo_root_resolves_worktree_to_repo_and_ignores_regular_repo() {
        let tmp = std::env::temp_dir().join(format!(
            "pawch-wt-mainroot-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        assert!(
            main_repo_root(&repo).is_none(),
            "主仓库 .git 是目录，不应被识别为 worktree"
        );
        let info = create_worktree_at(&repo, "shotroot1", &wts).unwrap();
        let resolved = main_repo_root(Path::new(&info.path)).expect("worktree 应解析回主仓库");
        let canon_repo = strip_win_verbatim(std::fs::canonicalize(&repo).unwrap_or(repo.clone()));
        let canon_res = strip_win_verbatim(std::fs::canonicalize(&resolved).unwrap_or(resolved));
        assert_eq!(canon_res, canon_repo);
        let _ = remove_worktree(&info, true);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn is_cleanly_merged_detects_shell_merge_and_guards_untouched_or_dirty() {
        let tmp = std::env::temp_dir().join(format!(
            "pawch-wt-cleanmerge-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let repo = tmp.join("repo");
        let wts = tmp.join("worktrees");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let bin = git_bin().unwrap();
        let info = create_worktree_at(&repo, "mergedetect1", &wts).unwrap();
        let before = branch_head(&repo, &info.base_branch).unwrap();

        // 1) 刚建好、主分支未动：绝不误判为已合并
        assert!(!is_cleanly_merged(&info, &before));

        // 2) 在 worktree 提交改动但还没合回主分支：仍为 false
        std::fs::write(Path::new(&info.path).join("feat.txt"), "hello\n").unwrap();
        run_git(&bin, Path::new(&info.path), &["add", "-A"]).unwrap();
        run_git(&bin, Path::new(&info.path), &["commit", "-m", "feat"]).unwrap();
        assert!(!is_cleanly_merged(&info, &before));

        // 3) 模拟 AI 在主仓执行 git merge pawch/...，但留下未提交脏文件：仍为 false
        run_git(&bin, &repo, &["merge", &info.branch]).unwrap();
        std::fs::write(Path::new(&info.path).join("dirty.txt"), "unsaved\n").unwrap();
        assert!(!is_cleanly_merged(&info, &before));

        // 4) 清理脏文件后：主分支已前进 + 隔离分支已合入 + 工作区干净 => true
        let _ = std::fs::remove_file(Path::new(&info.path).join("dirty.txt"));
        assert!(is_cleanly_merged(&info, &before));

        let _ = remove_worktree(&info, true);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
