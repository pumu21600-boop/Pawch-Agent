//! 工作区代码索引库（`<workspace>/.agent/index.db`）。
//!
//! 面向大仓库场景：
//! - `files`：文件清单与元数据（相对路径、大小、mtime、语言、行数），按 `(size, mtime_ms)` 增量同步。
//! - `files_fts`：SQLite FTS5 全文倒排索引（支持 BM25 排序与摘要片段）。
//! - `symbols`：多语言轻量符号表（fn / struct / enum / trait / class / interface / type / mod 等）。
//!
//! 文件发现优先走 `git ls-files -z --cached --others --exclude-standard`（原生遵守所有 `.gitignore`），
//! 非 git 目录自动回落目录遍历并跳过 `.git` / `.agent` / `node_modules` / `target` 等产物目录。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

const INDEX_SCHEMA_VERSION: &str = "4";
/// 查询前的增量同步冷却窗口（5 秒）：同一轮连续调 files/symbols/search 不重复全盘 stat；
/// 显式 `sync` / `stats` 或文件写入工具调用 `mark_dirty` 后会立即重新增量同步。
const SYNC_FRESH_TTL_MS: u64 = 5_000;
/// 纳入全文/符号索引的单文件体积上限（256 KB；超大生成文件仅记入 `files` 元数据）。
const MAX_INDEX_FILE_BYTES: u64 = 256 * 1024;
/// 事务批大小：大仓库首次建库分批提交，避免单事务内存峰值过高。
const TX_BATCH_SIZE: usize = 2000;

/// 非 git 目录遍历时默认跳过的常见构建/依赖目录名（小写比对）。
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".agent",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".venv",
    "venv",
    "vendor",
    ".gradle",
    ".idea",
    "coverage",
    "bin",
    "obj",
];

/// 已知二进制/大锁文件后缀（不读正文、不进 FTS/符号表，但仍记录在 `files` 元数据中）。
const SKIP_CONTENT_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svgz", "psd", "ai", "pdf", "zip", "gz",
    "tar", "tgz", "bz2", "xz", "7z", "rar", "zst", "exe", "dll", "so", "dylib", "lib", "a", "o",
    "obj", "pdb", "wasm", "class", "jar", "ttf", "otf", "woff", "woff2", "eot", "mp3", "wav",
    "ogg", "flac", "mp4", "mkv", "avi", "mov", "webm", "db", "sqlite", "sqlite3", "db-wal",
    "db-shm", "lock", "min.js", "min.css", "map",
];

/// `<workspace>/.agent/index.db` 路径。
pub fn index_db_path(ws: &Path) -> PathBuf {
    ws.join(".agent").join("index.db")
}

/// 按工作区路径归一化的进程内同步锁：并发工具调用（如模型同时发 stats/symbols/search）
/// 或后台预热与前台查询重叠时串行化建表与写事务，彻底消除 `database is locked`。
fn sync_lock_for(ws: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let key = ws
        .canonicalize()
        .unwrap_or_else(|_| ws.to_path_buf())
        .to_string_lossy()
        .to_lowercase();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    g.entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// 后台异步预热工作区代码索引（启动/切换工作区时调用，不阻塞主线程与前端响应）。
pub fn spawn_warmup(ws: PathBuf) {
    if !ws.is_dir() {
        return;
    }
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            let _ = ensure_fresh(&ws);
        });
    } else {
        std::thread::spawn(move || {
            let _ = ensure_fresh(&ws);
        });
    }
}

/// 打开并初始化工作区代码索引库（损坏时自动备份并重建）。
pub fn open_workspace_index(ws: &Path) -> anyhow::Result<Connection> {
    let db_file = index_db_path(ws);
    crate::db::open_or_recover_sqlite(&db_file, |conn| {
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        ensure_schema(conn)
    })
}

fn ensure_schema(conn: &Connection) -> rusqlite::Result<()> {
    // 快路径：schema 已是当前版本时不做任何 DDL / 写入，并发只读查询零写锁竞争
    if let Ok(Some(ver)) = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        && ver == INDEX_SCHEMA_VERSION
    {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )?;
    let cur_ver: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if cur_ver.as_deref() != Some(INDEX_SCHEMA_VERSION) {
        conn.execute_batch(
            "DROP TABLE IF EXISTS files_fts;
             DROP TABLE IF EXISTS symbols;
             DROP TABLE IF EXISTS files;",
        )?;
    }
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS files (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            rel_path TEXT NOT NULL UNIQUE,
            size     INTEGER NOT NULL,
            mtime_ms INTEGER NOT NULL,
            ext      TEXT NOT NULL DEFAULT '',
            lang     TEXT NOT NULL DEFAULT '',
            lines    INTEGER NOT NULL DEFAULT 0,
            indexed  INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_files_ext ON files(ext);
        CREATE INDEX IF NOT EXISTS idx_files_lang ON files(lang);

        CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
            rel_path,
            content,
            content='',
            contentless_delete=1,
            tokenize = 'unicode61 tokenchars ''_'''
        );

        CREATE TABLE IF NOT EXISTS symbols (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            rel_path  TEXT NOT NULL,
            name      TEXT NOT NULL,
            kind      TEXT NOT NULL,
            line      INTEGER NOT NULL,
            signature TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_symbols_name ON symbols(name COLLATE NOCASE);
        CREATE INDEX IF NOT EXISTS idx_symbols_path ON symbols(rel_path);
        ",
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![INDEX_SCHEMA_VERSION],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStats {
    pub total_files: usize,
    pub indexed_files: usize,
    pub added_or_updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub symbols_count: usize,
    pub used_git: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexOverview {
    pub db_path: String,
    pub db_bytes: u64,
    pub total_files: usize,
    pub indexed_files: usize,
    pub symbols_count: usize,
    pub languages: Vec<(String, usize)>,
    pub sync: SyncStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileHit {
    pub rel_path: String,
    pub lang: String,
    pub lines: usize,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolHit {
    pub rel_path: String,
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TextHit {
    pub rel_path: String,
    pub lang: String,
    pub line: usize,
    pub lines: usize,
    pub snippet: String,
    pub rank: f64,
}

/// 增量同步工作区到 `<workspace>/.agent/index.db`。
/// `force = true` 时清空旧索引并全量重建。
pub fn sync_workspace(ws: &Path, force: bool) -> anyhow::Result<SyncStats> {
    let lock = sync_lock_for(ws);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    sync_workspace_locked(ws, force)
}

fn sync_workspace_locked(ws: &Path, force: bool) -> anyhow::Result<SyncStats> {
    let t0 = Instant::now();
    let mut conn = open_workspace_index(ws)?;

    if force {
        let tx = conn.transaction()?;
        tx.execute_batch("DELETE FROM files; DELETE FROM files_fts; DELETE FROM symbols;")?;
        tx.commit()?;
    }

    // 1. 读出现有文件 (rel_path -> (id, size, mtime_ms))
    let mut existing: HashMap<String, (i64, i64, i64)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, rel_path, size, mtime_ms FROM files")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                (
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ),
            ))
        })?;
        for row in rows.flatten() {
            existing.insert(row.0, row.1);
        }
    }

    // 2. 发现工作区文件（git ls-files 优先，非 git 回落遍历）
    let (discovered, used_git) = discover_files(ws);
    let mut seen: HashSet<String> = HashSet::with_capacity(discovered.len());
    // (old_id, rel_path, abs_path, size, mtime_ms)
    let mut to_update: Vec<(Option<i64>, String, PathBuf, u64, i64)> = Vec::new();
    let mut unchanged = 0usize;

    for rel in discovered {
        if rel.is_empty() || is_internal_path(&rel) {
            continue;
        }
        let abs = ws.join(&rel);
        let Ok(meta) = std::fs::metadata(&abs) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        seen.insert(rel.clone());
        let old_id = if let Some(&(id, old_size, old_mtime)) = existing.get(&rel) {
            if old_size == size as i64 && old_mtime == mtime_ms {
                unchanged += 1;
                continue;
            }
            Some(id)
        } else {
            None
        };
        to_update.push((old_id, rel, abs, size, mtime_ms));
    }

    // 3. 删除磁盘上已不存在的旧记录（files_fts 走 rowid 主键 O(log N) 删除，杜绝全表扫描）
    let to_remove: Vec<(i64, String)> = existing
        .iter()
        .filter(|(k, _)| !seen.contains(*k))
        .map(|(k, &(id, _, _))| (id, k.clone()))
        .collect();
    let removed = to_remove.len();

    if !to_remove.is_empty() {
        for chunk in to_remove.chunks(TX_BATCH_SIZE) {
            let tx = conn.transaction()?;
            {
                let mut del_f = tx.prepare_cached("DELETE FROM files WHERE id = ?1")?;
                let mut del_fts = tx.prepare_cached("DELETE FROM files_fts WHERE rowid = ?1")?;
                let mut del_sym = tx.prepare_cached("DELETE FROM symbols WHERE rel_path = ?1")?;
                for (id, rel) in chunk {
                    del_f.execute(params![id])?;
                    del_fts.execute(params![id])?;
                    del_sym.execute(params![rel])?;
                }
            }
            tx.commit()?;
        }
    }

    // 4. 分批写入新增/变更文件（元数据 + FTS5 + 符号表）
    let added_or_updated = to_update.len();
    for chunk in to_update.chunks(TX_BATCH_SIZE) {
        let tx = conn.transaction()?;
        {
            let mut ins_f = tx.prepare_cached(
                "INSERT INTO files(rel_path, size, mtime_ms, ext, lang, lines, indexed)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut upd_f = tx.prepare_cached(
                "UPDATE files SET size = ?1, mtime_ms = ?2, ext = ?3, lang = ?4, lines = ?5, indexed = ?6
                 WHERE id = ?7",
            )?;
            let mut del_fts = tx.prepare_cached("DELETE FROM files_fts WHERE rowid = ?1")?;
            let mut ins_fts = tx.prepare_cached(
                "INSERT INTO files_fts(rowid, rel_path, content) VALUES(?1, ?2, ?3)",
            )?;
            let mut del_sym = tx.prepare_cached("DELETE FROM symbols WHERE rel_path = ?1")?;
            let mut ins_sym = tx.prepare_cached(
                "INSERT INTO symbols(rel_path, name, kind, line, signature) VALUES(?1, ?2, ?3, ?4, ?5)",
            )?;

            for (old_id, rel, abs, size, mtime_ms) in chunk {
                let ext = file_ext(rel);
                let lang = detect_lang(rel, &ext);
                let mut lines = 0usize;
                let mut indexed = 0i64;
                let mut text_opt: Option<String> = None;

                if *size <= MAX_INDEX_FILE_BYTES
                    && !should_skip_content(rel, &ext)
                    && let Ok(bytes) = std::fs::read(abs)
                    && !looks_binary(&bytes)
                    && let Ok(text) = String::from_utf8(bytes)
                {
                    lines = text.lines().count();
                    indexed = 1;
                    text_opt = Some(text);
                }

                let file_id = if let Some(id) = *old_id {
                    upd_f.execute(params![
                        *size as i64,
                        *mtime_ms,
                        ext,
                        lang,
                        lines as i64,
                        indexed,
                        id
                    ])?;
                    del_fts.execute(params![id])?;
                    del_sym.execute(params![rel])?;
                    id
                } else {
                    ins_f.execute(params![
                        rel,
                        *size as i64,
                        *mtime_ms,
                        ext,
                        lang,
                        lines as i64,
                        indexed
                    ])?;
                    tx.last_insert_rowid()
                };

                if let Some(text) = text_opt {
                    let fts_rel = segment_cjk(rel);
                    let fts_body = segment_cjk(&text);
                    ins_fts.execute(params![file_id, fts_rel, fts_body])?;
                    if !lang.is_empty() {
                        for sym in extract_symbols(lang, &text) {
                            ins_sym.execute(params![
                                rel,
                                sym.name,
                                sym.kind,
                                sym.line as i64,
                                sym.signature
                            ])?;
                        }
                    }
                }
            }
        }
        tx.commit()?;
    }

    let total_files: usize = conn
        .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
        .unwrap_or(0) as usize;
    let indexed_files: usize = conn
        .query_row("SELECT COUNT(*) FROM files WHERE indexed = 1", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;
    let symbols_count: usize = conn
        .query_row("SELECT COUNT(*) FROM symbols", [], |r| r.get::<_, i64>(0))
        .unwrap_or(0) as usize;

    let now_ms = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_default();
    let _ = conn.execute(
        "INSERT INTO meta(key, value) VALUES('last_sync_ms', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![now_ms],
    );

    Ok(SyncStats {
        total_files,
        indexed_files,
        added_or_updated,
        removed,
        unchanged,
        symbols_count,
        used_git,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

/// 同步并返回工作区代码索引概览（语言分布、文件数、符号数、库大小）。
pub fn overview(ws: &Path, force: bool) -> anyhow::Result<IndexOverview> {
    let sync = sync_workspace(ws, force)?;
    let conn = open_workspace_index(ws)?;
    let mut stmt = conn.prepare(
        "SELECT CASE WHEN lang = '' THEN '(other)' ELSE lang END AS l, COUNT(*) AS c
         FROM files
         GROUP BY l
         ORDER BY c DESC
         LIMIT 12",
    )?;
    let languages: Vec<(String, usize)> = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?
        .flatten()
        .collect();
    let db_file = index_db_path(ws);
    let db_bytes = std::fs::metadata(&db_file).map(|m| m.len()).unwrap_or(0);
    Ok(IndexOverview {
        db_path: db_file.display().to_string(),
        db_bytes,
        total_files: sync.total_files,
        indexed_files: sync.indexed_files,
        symbols_count: sync.symbols_count,
        languages,
        sync,
    })
}

fn is_fresh_now(ws: &Path) -> bool {
    if let Some(last) = last_sync_ms(ws) {
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        return now.saturating_sub(last) < SYNC_FRESH_TTL_MS;
    }
    false
}

/// 若距上次同步不足 `SYNC_FRESH_TTL_MS` 则跳过重复全盘 stat，否则加工作区同步锁做增量同步
/// （双重检查：并发查询同时到达时仅首个线程写库，其余等锁释放后直接走并发只读）。
fn ensure_fresh(ws: &Path) -> anyhow::Result<()> {
    if is_fresh_now(ws) {
        return Ok(());
    }
    let lock = sync_lock_for(ws);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    if is_fresh_now(ws) {
        return Ok(());
    }
    let _ = sync_workspace_locked(ws, false)?;
    Ok(())
}

/// 标记工作区索引为脏（`write_file`/`edit_file` 落盘后调用，确保紧接着的检索能立刻看到新内容）。
/// 仅当 `<workspace>/.agent/index.db` 已存在时才生效，不会为未建库的工作区新建文件。
pub fn mark_dirty(ws: &Path) {
    let db_file = index_db_path(ws);
    if !db_file.is_file() {
        return;
    }
    if let Ok(conn) = Connection::open(&db_file) {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(200));
        let _ = conn.execute("DELETE FROM meta WHERE key = 'last_sync_ms'", []);
    }
}

/// 按路径关键字/后缀/语言检索文件清单（自动增量同步，5 秒冷却防连续查询重复 stat）。
pub fn search_files(
    ws: &Path,
    query: &str,
    ext: Option<&str>,
    lang: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<FileHit>> {
    ensure_fresh(ws)?;
    let conn = open_workspace_index(ws)?;
    let limit = limit.clamp(1, 200) as i64;
    let q_like = format!("%{}%", escape_like(&query.trim().to_lowercase()));
    let ext_norm = ext
        .map(|s| s.trim().trim_start_matches('.').to_lowercase())
        .filter(|s| !s.is_empty());
    let lang_norm = lang
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let mut stmt = conn.prepare(
        "SELECT rel_path, lang, lines, size
         FROM files
         WHERE (?1 = '%%' OR LOWER(rel_path) LIKE ?1 ESCAPE '\\')
           AND (?2 IS NULL OR ext = ?2)
           AND (?3 IS NULL OR lang = ?3)
         ORDER BY LENGTH(rel_path) ASC, rel_path ASC
         LIMIT ?4",
    )?;
    let rows = stmt
        .query_map(params![q_like, ext_norm, lang_norm, limit], |r| {
            Ok(FileHit {
                rel_path: r.get(0)?,
                lang: r.get(1)?,
                lines: r.get::<_, i64>(2)? as usize,
                size: r.get::<_, i64>(3)? as u64,
            })
        })?
        .flatten()
        .collect();
    Ok(rows)
}

/// 按符号名检索函数/结构体/类/接口/类型定义（精确匹配 > 前缀匹配 > 子串匹配）。
pub fn search_symbols(
    ws: &Path,
    query: &str,
    kind: Option<&str>,
    path_prefix: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<SymbolHit>> {
    ensure_fresh(ws)?;
    let conn = open_workspace_index(ws)?;
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 200) as i64;
    let q_lower = q.to_lowercase();
    let q_prefix = format!("{}%", escape_like(&q_lower));
    let q_like = format!("%{}%", escape_like(&q_lower));
    let kind_norm = kind
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let path_like = path_prefix
        .map(|s| {
            s.trim()
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string()
        })
        .filter(|s| !s.is_empty() && s != ".")
        .map(|s| format!("{}%", escape_like(&s.to_lowercase())));

    let mut stmt = conn.prepare(
        "SELECT rel_path, name, kind, line, signature
         FROM symbols
         WHERE LOWER(name) LIKE ?1 ESCAPE '\\'
           AND (?2 IS NULL OR kind = ?2)
           AND (?3 IS NULL OR LOWER(rel_path) LIKE ?3 ESCAPE '\\')
         ORDER BY
           CASE
             WHEN LOWER(name) = ?4 THEN 0
             WHEN LOWER(name) LIKE ?5 ESCAPE '\\' THEN 1
             ELSE 2
           END,
           LENGTH(name) ASC,
           rel_path ASC,
           line ASC
         LIMIT ?6",
    )?;
    let rows = stmt
        .query_map(
            params![q_like, kind_norm, path_like, q_lower, q_prefix, limit],
            |r| {
                Ok(SymbolHit {
                    rel_path: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    line: r.get::<_, i64>(3)? as usize,
                    signature: r.get(4)?,
                })
            },
        )?
        .flatten()
        .collect();
    Ok(rows)
}

/// FTS5 全文倒排检索（contentless FTS5 瘦身 + BM25 排序 + 磁盘提取精确命中行号与片段）。
pub fn search_text(
    ws: &Path,
    query: &str,
    path_prefix: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<TextHit>> {
    ensure_fresh(ws)?;
    let conn = open_workspace_index(ws)?;
    let terms = extract_query_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let fts_q = build_fts_query_from_terms(&terms);
    let limit = limit.clamp(1, 100) as i64;
    let path_like = path_prefix
        .map(|s| {
            s.trim()
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string()
        })
        .filter(|s| !s.is_empty() && s != ".")
        .map(|s| format!("{}%", escape_like(&s.to_lowercase())));

    let mut stmt = conn.prepare(
        "SELECT
             f.rel_path,
             COALESCE(f.lang, ''),
             COALESCE(f.lines, 0),
             bm25(files_fts, 4.0, 1.0) AS score
         FROM files_fts
         JOIN files f ON f.id = files_fts.rowid
         WHERE files_fts MATCH ?1
           AND (?2 IS NULL OR LOWER(f.rel_path) LIKE ?2 ESCAPE '\\')
         ORDER BY score ASC
         LIMIT ?3",
    )?;
    let terms_lower: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
    let raw_rows: Vec<(String, String, usize, f64)> = stmt
        .query_map(params![fts_q, path_like, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as usize,
                r.get::<_, f64>(3)?,
            ))
        })?
        .flatten()
        .collect();

    let hits = raw_rows
        .into_iter()
        .map(|(rel_path, lang, lines, rank)| {
            let (line, snippet) = extract_disk_snippet(&ws.join(&rel_path), &terms_lower);
            TextHit {
                rel_path,
                lang,
                line,
                lines,
                snippet,
                rank,
            }
        })
        .collect();
    Ok(hits)
}

/// 从磁盘文件提取命中最密集的一行（精确行号 + 裁剪摘要）。
fn extract_disk_snippet(path: &Path, terms_lower: &[String]) -> (usize, String) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (1, String::new());
    };
    let mut best_line = 1usize;
    let mut best_hits = 0usize;
    let mut best_text = "";
    for (idx, raw) in text.lines().enumerate() {
        let lower = raw.to_lowercase();
        let h = terms_lower
            .iter()
            .filter(|t| lower.contains(t.as_str()))
            .count();
        if h > best_hits {
            best_hits = h;
            best_line = idx + 1;
            best_text = raw;
            if h == terms_lower.len() {
                break;
            }
        }
    }
    (best_line, trim_sig(best_text))
}

/// 读取最近同步时间戳（毫秒）；库尚未建立时直接返回 `None`（不触发建库/写锁）。
pub fn last_sync_ms(ws: &Path) -> Option<u64> {
    let db_file = index_db_path(ws);
    if !db_file.is_file() {
        return None;
    }
    let conn = Connection::open(&db_file).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
    conn.query_row(
        "SELECT value FROM meta WHERE key = 'last_sync_ms'",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|s| s.parse::<u64>().ok())
}

// —— 文件发现 ——

fn discover_files(ws: &Path) -> (Vec<String>, bool) {
    if let Some(files) = discover_via_git(ws) {
        return (files, true);
    }
    let mut out = Vec::new();
    walk_dir(ws, ws, &mut out);
    (out, false)
}

fn discover_via_git(ws: &Path) -> Option<Vec<String>> {
    // 只有工作区自身或其祖先是 git 仓库才走 git ls-files；
    // 先快速检查 `.git` 存在（常见仓库），避免非 git 目录白起一次子进程
    if !ws.join(".git").exists() {
        return None;
    }
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    use std::process::{Command, Stdio};
    let out = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(ws)
        .stdin(Stdio::null())
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut files = Vec::new();
    for raw in out.stdout.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        if let Ok(s) = std::str::from_utf8(raw) {
            files.push(s.replace('\\', "/"));
        }
    }
    Some(files)
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk_dir(root, &path, out);
        } else if ft.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn is_internal_path(rel: &str) -> bool {
    let lower = rel.to_lowercase();
    lower == ".agent"
        || lower.starts_with(".agent/")
        || lower == ".git"
        || lower.starts_with(".git/")
}

fn file_ext(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default()
}

fn should_skip_content(rel: &str, ext: &str) -> bool {
    if SKIP_CONTENT_EXTS.contains(&ext) {
        return true;
    }
    let lower = rel.to_lowercase();
    lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with("package-lock.json")
        || lower.ends_with("pnpm-lock.yaml")
        || lower.ends_with("yarn.lock")
        || lower.ends_with("cargo.lock")
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(4096)];
    sample.contains(&0)
}

fn detect_lang(rel: &str, ext: &str) -> &'static str {
    match ext {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "svelte" => "svelte",
        "vue" => "vue",
        "py" | "pyi" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "swift" => "swift",
        "rb" => "ruby",
        "php" => "php",
        "sh" | "bash" | "zsh" => "shell",
        "ps1" | "psm1" => "powershell",
        "sql" => "sql",
        "html" | "htm" => "html",
        "css" | "scss" | "less" => "css",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        _ => {
            let name = Path::new(rel)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            match name.as_str() {
                "dockerfile" => "dockerfile",
                "makefile" => "makefile",
                _ => "",
            }
        }
    }
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

/// 在 CJK 字符前后插入空格，使 FTS5 `unicode61` 能对中文/日文/韩文按字建立倒排索引，
/// 同时完整保留英文/数字/下划线标识符不被拆散（仅用于写入无正文副本的 `files_fts`）。
fn segment_cjk(text: &str) -> String {
    if !text.chars().any(is_cjk) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for ch in text.chars() {
        if is_cjk(ch) {
            out.push(' ');
            out.push(ch);
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

/// 将用户输入切分为检索词元：连续 ASCII/下划线归为一个词，连续 CJK 归为一个词（便于短语匹配和磁盘摘要匹配）。
fn extract_query_terms(raw: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_is_cjk: Option<bool> = None;
    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            let cjk = is_cjk(ch);
            if cur_is_cjk.is_some() && cur_is_cjk != Some(cjk) && !cur.is_empty() {
                terms.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
            cur_is_cjk = Some(cjk);
        } else if !cur.is_empty() {
            terms.push(std::mem::take(&mut cur));
            cur_is_cjk = None;
        }
    }
    if !cur.is_empty() {
        terms.push(cur);
    }
    terms
}

/// 将词元转为安全的 FTS5 查询串：
/// - 英文/标识符保持 `"open_log_db"`；
/// - 连续中文转为 FTS5 精确短语 `"权 限 校 验"`，既不漏任意中文子串，也不把散落各处的单字误拼命中。
fn build_fts_query_from_terms(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| {
            let body = if t.chars().any(is_cjk) {
                t.chars()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                t.replace('"', "\"\"")
            };
            format!("\"{body}\"")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
fn build_fts_query(raw: &str) -> String {
    build_fts_query_from_terms(&extract_query_terms(raw))
}

// —— 轻量多语言符号提取器（纯行扫描，零外部 AST 依赖）——

struct RawSymbol {
    name: String,
    kind: &'static str,
    line: usize,
    signature: String,
}

fn extract_symbols(lang: &str, text: &str) -> Vec<RawSymbol> {
    match lang {
        "rust" => extract_rust_symbols(text),
        "typescript" | "tsx" | "javascript" | "jsx" | "svelte" | "vue" => {
            extract_js_ts_symbols(text)
        }
        "python" => extract_python_symbols(text),
        "go" => extract_go_symbols(text),
        "java" | "kotlin" | "csharp" | "c" | "cpp" | "swift" => extract_c_family_symbols(text),
        _ => Vec::new(),
    }
}

fn take_ident(s: &str) -> Option<&str> {
    let s = s.trim_start();
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        if i == 0 {
            if ch.is_alphabetic() || ch == '_' || ch == '$' {
                end = ch.len_utf8();
            } else {
                return None;
            }
        } else if ch.is_alphanumeric() || ch == '_' || ch == '$' {
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    if end > 0 { Some(&s[..end]) } else { None }
}

fn trim_sig(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() <= 140 {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(137).collect();
        s.push_str("...");
        s
    }
}

fn strip_rust_vis_and_mods(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("pub") {
            let r = rest.trim_start();
            if r.starts_with('(') {
                if let Some(close) = r.find(')') {
                    s = &r[close + 1..];
                    continue;
                }
            } else if rest.starts_with(char::is_whitespace) {
                s = r;
                continue;
            }
        }
        let mut matched = false;
        for kw in ["async ", "unsafe ", "const ", "extern "] {
            if let Some(rest) = s.strip_prefix(kw) {
                // `const NAME: ...` 本身是常量声明，仅在后面紧跟 `fn ` 或 `unsafe ` 时剥离
                if kw == "const "
                    && !rest.trim_start().starts_with("fn ")
                    && !rest.trim_start().starts_with("unsafe ")
                {
                    continue;
                }
                s = rest;
                // 处理 `extern "C" fn`
                if kw == "extern " && s.trim_start().starts_with('"') {
                    let t = s.trim_start();
                    if let Some(end_q) = t[1..].find('"') {
                        s = &t[end_q + 2..];
                    }
                }
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    s.trim_start()
}

fn extract_rust_symbols(text: &str) -> Vec<RawSymbol> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let s = strip_rust_vis_and_mods(trimmed);
        let found: Option<(&'static str, &str)> = if let Some(r) = s.strip_prefix("fn ") {
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = s.strip_prefix("struct ") {
            take_ident(r).map(|n| ("struct", n))
        } else if let Some(r) = s.strip_prefix("enum ") {
            take_ident(r).map(|n| ("enum", n))
        } else if let Some(r) = s.strip_prefix("trait ") {
            take_ident(r).map(|n| ("trait", n))
        } else if let Some(r) = s.strip_prefix("type ") {
            take_ident(r).map(|n| ("type", n))
        } else if let Some(r) = s.strip_prefix("mod ") {
            take_ident(r).map(|n| ("mod", n))
        } else if let Some(r) = s.strip_prefix("const ") {
            take_ident(r).map(|n| ("const", n))
        } else if let Some(r) = s.strip_prefix("static ") {
            let r = r.trim_start().strip_prefix("mut ").unwrap_or(r);
            take_ident(r).map(|n| ("const", n))
        } else if let Some(r) = s.strip_prefix("macro_rules!") {
            take_ident(r).map(|n| ("macro", n))
        } else {
            None
        };
        if let Some((kind, name)) = found {
            out.push(RawSymbol {
                name: name.to_string(),
                kind,
                line: idx + 1,
                signature: trim_sig(raw),
            });
        }
    }
    out
}

fn extract_js_ts_symbols(text: &str) -> Vec<RawSymbol> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('*')
            || trimmed.starts_with("/*")
        {
            continue;
        }
        let mut s = trimmed;
        for prefix in [
            "export default ",
            "export ",
            "declare ",
            "abstract ",
            "async ",
        ] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start();
            }
        }
        let found: Option<(&'static str, &str)> = if let Some(r) = s.strip_prefix("function ") {
            let r = r.trim_start().strip_prefix('*').unwrap_or(r);
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = s.strip_prefix("class ") {
            take_ident(r).map(|n| ("class", n))
        } else if let Some(r) = s.strip_prefix("interface ") {
            take_ident(r).map(|n| ("interface", n))
        } else if let Some(r) = s.strip_prefix("type ") {
            take_ident(r).map(|n| ("type", n))
        } else if let Some(r) = s.strip_prefix("enum ") {
            take_ident(r).map(|n| ("enum", n))
        } else if let Some(r) = s.strip_prefix("const ").or_else(|| s.strip_prefix("let ")) {
            // 捕获 `export const foo = (...) =>` 或 `const foo = async (` 函数式定义
            if let Some(name) = take_ident(r) {
                let after = &r[name.len()..];
                if after.contains("=>")
                    || after.contains("= function")
                    || after.contains("= async function")
                {
                    Some(("fn", name))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some((kind, name)) = found {
            out.push(RawSymbol {
                name: name.to_string(),
                kind,
                line: idx + 1,
                signature: trim_sig(raw),
            });
        }
    }
    out
}

fn extract_python_symbols(text: &str) -> Vec<RawSymbol> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let found: Option<(&'static str, &str)> = if let Some(r) = trimmed.strip_prefix("def ") {
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = trimmed.strip_prefix("async def ") {
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = trimmed.strip_prefix("class ") {
            take_ident(r).map(|n| ("class", n))
        } else {
            None
        };
        if let Some((kind, name)) = found {
            out.push(RawSymbol {
                name: name.to_string(),
                kind,
                line: idx + 1,
                signature: trim_sig(raw),
            });
        }
    }
    out
}

fn extract_go_symbols(text: &str) -> Vec<RawSymbol> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let found: Option<(&'static str, &str)> = if let Some(r) = trimmed.strip_prefix("func ") {
            let r = r.trim_start();
            if r.starts_with('(') {
                r.find(')')
                    .and_then(|close| take_ident(&r[close + 1..]))
                    .map(|n| ("method", n))
            } else {
                take_ident(r).map(|n| ("fn", n))
            }
        } else if let Some(r) = trimmed.strip_prefix("type ") {
            take_ident(r).map(|n| {
                let kind = if r.contains(" interface") {
                    "interface"
                } else if r.contains(" struct") {
                    "struct"
                } else {
                    "type"
                };
                (kind, n)
            })
        } else {
            None
        };
        if let Some((kind, name)) = found {
            out.push(RawSymbol {
                name: name.to_string(),
                kind,
                line: idx + 1,
                signature: trim_sig(raw),
            });
        }
    }
    out
}

fn extract_c_family_symbols(text: &str) -> Vec<RawSymbol> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('*')
            || trimmed.starts_with('#')
        {
            continue;
        }
        let mut s = trimmed;
        for kw in [
            "public ",
            "private ",
            "protected ",
            "internal ",
            "static ",
            "final ",
            "abstract ",
            "sealed ",
            "open ",
            "override ",
            "virtual ",
            "async ",
            "data ",
        ] {
            while let Some(rest) = s.strip_prefix(kw) {
                s = rest.trim_start();
            }
        }
        let found: Option<(&'static str, &str)> = if let Some(r) = s.strip_prefix("class ") {
            take_ident(r).map(|n| ("class", n))
        } else if let Some(r) = s.strip_prefix("struct ") {
            take_ident(r).map(|n| ("struct", n))
        } else if let Some(r) = s.strip_prefix("interface ") {
            take_ident(r).map(|n| ("interface", n))
        } else if let Some(r) = s.strip_prefix("enum ") {
            let r = r.trim_start().strip_prefix("class ").unwrap_or(r);
            take_ident(r).map(|n| ("enum", n))
        } else if let Some(r) = s.strip_prefix("record ") {
            take_ident(r).map(|n| ("struct", n))
        } else if let Some(r) = s.strip_prefix("fun ") {
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = s.strip_prefix("func ") {
            take_ident(r).map(|n| ("fn", n))
        } else if let Some(r) = s.strip_prefix("namespace ") {
            take_ident(r).map(|n| ("mod", n))
        } else {
            None
        };
        if let Some((kind, name)) = found {
            out.push(RawSymbol {
                name: name.to_string(),
                kind,
                line: idx + 1,
                signature: trim_sig(raw),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_and_query_files_symbols_and_fts5() {
        let dir = std::env::temp_dir().join(format!("pawch-code-idx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        std::fs::write(
            dir.join("src/engine.rs"),
            "pub struct WarpCore { pub power: u32 }\n\npub async fn ignite_warp_drive(level: u32) -> bool {\n    level > 0\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/ui.ts"),
            "export interface PanelState { open: boolean }\nexport const renderPanel = (s: PanelState) => s.open;\n",
        )
        .unwrap();
        // node_modules 应被跳过
        std::fs::write(
            dir.join("node_modules/pkg/index.js"),
            "export function ignored() {}\n",
        )
        .unwrap();

        let s1 = sync_workspace(&dir, false).unwrap();
        assert_eq!(s1.total_files, 2);
        assert_eq!(s1.indexed_files, 2);
        assert_eq!(s1.added_or_updated, 2);
        assert!(
            s1.symbols_count >= 4,
            "expected >= 4 symbols, got {}",
            s1.symbols_count
        );
        assert!(index_db_path(&dir).is_file());

        // 增量二次同步：无变更应全部命中 unchanged
        let s2 = sync_workspace(&dir, false).unwrap();
        assert_eq!(s2.added_or_updated, 0);
        assert_eq!(s2.unchanged, 2);

        // 文件搜索
        let fh = search_files(&dir, "engine", Some("rs"), None, 10).unwrap();
        assert_eq!(fh.len(), 1);
        assert_eq!(fh[0].rel_path, "src/engine.rs");

        // 符号搜索
        let sh = search_symbols(&dir, "ignite_warp", Some("fn"), None, 10).unwrap();
        assert_eq!(sh.len(), 1);
        assert_eq!(sh[0].name, "ignite_warp_drive");
        assert_eq!(sh[0].line, 3);

        // FTS5 全文检索（含精确行号与磁盘片段）
        let th = search_text(&dir, "WarpCore ignite_warp_drive", None, 10).unwrap();
        assert_eq!(th.len(), 1);
        assert_eq!(th[0].rel_path, "src/engine.rs");
        assert!(
            th[0].line == 1 || th[0].line == 3,
            "unexpected hit line: {}",
            th[0].line
        );
        assert!(!th[0].snippet.is_empty());

        // 删除文件后增量同步应自动清理
        std::fs::remove_file(dir.join("src/ui.ts")).unwrap();
        let s3 = sync_workspace(&dir, false).unwrap();
        assert_eq!(s3.removed, 1);
        assert_eq!(s3.total_files, 1);
        assert!(
            search_symbols(&dir, "renderPanel", None, None, 10)
                .unwrap()
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_first_queries_never_hit_database_locked() {
        let dir =
            std::env::temp_dir().join(format!("pawch-code-idx-conc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/a.rs"),
            "pub fn alpha_fn() {}\nconst TOKEN: usize = 64;\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/b.rs"), "pub fn beta_fn() { let _ = 64; }\n").unwrap();

        let handles: Vec<_> = (0..4)
            .map(|i| {
                let d = dir.clone();
                std::thread::spawn(move || match i {
                    0 => overview(&d, false).map(|_| ()),
                    1 => search_files(&d, "a.rs", None, None, 10).map(|_| ()),
                    2 => search_symbols(&d, "alpha_fn", None, None, 10).map(|_| ()),
                    _ => search_text(&d, "TOKEN", None, 10).map(|_| ()),
                })
            })
            .collect();
        for h in handles {
            h.join()
                .unwrap()
                .expect("并发首次查询不得触发 database is locked");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fts_query_sanitizes_punctuation() {
        assert_eq!(
            build_fts_query("foo::bar(baz) - \"test\""),
            "\"foo\" \"bar\" \"baz\" \"test\""
        );
        assert_eq!(
            build_fts_query("权限校验 open_log_db"),
            "\"权 限 校 验\" \"open_log_db\""
        );
    }

    #[test]
    fn search_text_matches_chinese_substrings_and_comments() {
        let dir = std::env::temp_dir().join(format!("pawch-code-idx-cjk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/auth.rs"),
            "// 负责用户权限校验与令牌续期\npub fn check_auth() {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/other.rs"),
            "// 这里有权，后面还有别的限和校和验\n",
        )
        .unwrap();

        let hits = search_text(&dir, "权限校验", None, 10).unwrap();
        assert_eq!(
            hits.len(),
            1,
            "连续中文短语应精确命中 auth.rs 而非散落字: {hits:?}"
        );
        assert_eq!(hits[0].rel_path, "src/auth.rs");
        assert_eq!(hits[0].line, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_index_db_auto_recovers() {
        let dir =
            std::env::temp_dir().join(format!("pawch-code-idx-corrupt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".agent")).unwrap();
        std::fs::write(dir.join("hello.rs"), "pub fn recover_me() {}\n").unwrap();
        std::fs::write(index_db_path(&dir), b"corrupt garbage bytes not sqlite").unwrap();

        let syms = search_symbols(&dir, "recover_me", None, None, 10).unwrap();
        assert_eq!(syms.len(), 1);
        assert_eq!(syms[0].name, "recover_me");
        let has_backup = std::fs::read_dir(dir.join(".agent"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains(".corrupt-"));
        assert!(has_backup, "损坏的 index.db 应自动备份重建");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "真实大仓库压测：设置 PAWCH_BENCH_REPO=<路径> 后用 --release -- --ignored --nocapture 运行"]
    fn bench_external_repo() {
        let Ok(repo) = std::env::var("PAWCH_BENCH_REPO") else {
            panic!("请先设置环境变量 PAWCH_BENCH_REPO");
        };
        let ws = PathBuf::from(&repo);
        assert!(ws.is_dir(), "仓库目录不存在: {repo}");

        let ov = overview(&ws, true).unwrap();
        println!(
            "[bench] COLD BUILD: total={} indexed={} symbols={} db={:.2} MB used_git={} elapsed={} ms",
            ov.total_files,
            ov.indexed_files,
            ov.symbols_count,
            ov.db_bytes as f64 / (1024.0 * 1024.0),
            ov.sync.used_git,
            ov.sync.elapsed_ms
        );
        println!("[bench] TOP LANGS: {:?}", ov.languages);

        let s_warm = sync_workspace(&ws, false).unwrap();
        println!(
            "[bench] WARM SYNC (0 changes): unchanged={} updated={} removed={} elapsed={} ms",
            s_warm.unchanged, s_warm.added_or_updated, s_warm.removed, s_warm.elapsed_ms
        );

        let t1 = Instant::now();
        let fh = search_files(&ws, "editor", Some("ts"), None, 20).unwrap();
        println!(
            "[bench] search_files('editor', ts): {} hits in {} ms",
            fh.len(),
            t1.elapsed().as_millis()
        );

        let t2 = Instant::now();
        let sh = search_symbols(&ws, "CodeEditor", None, None, 20).unwrap();
        println!(
            "[bench] search_symbols('CodeEditor'): {} hits in {} ms",
            sh.len(),
            t2.elapsed().as_millis()
        );

        let t3 = Instant::now();
        let th = search_text(&ws, "workbench layout editor", None, 20).unwrap();
        println!(
            "[bench] search_text('workbench layout editor'): {} hits in {} ms",
            th.len(),
            t3.elapsed().as_millis()
        );
    }
}
