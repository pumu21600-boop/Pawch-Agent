//! SQLite 本地索引底座（`<log_dir>/pawch.db` + `<workspace>/.agent/index.db`）。
//!
//! - 使用 `rusqlite` `bundled` 内嵌编译，目标机器无需 C 编译器或系统 sqlite3。
//! - 统一开启 `WAL` + `NORMAL` + `busy_timeout = 5000`，兼顾并发读与断电安全。
//! - 现阶段承接：
//!   1. `sessions_meta`：会话元数据索引（替代 `SessionManager::list()` 全盘遍历解析 JSON）。
//!   2. `memory_lib_meta` / `memory_entries`：记忆库摘要与向量 BLOB 索引（替代整份 `library.json` 读写）。
//!   3. `code_index`：工作区代码索引（`<workspace>/.agent/index.db`，含 `files` + FTS5 + `symbols`）。
//!   4. `tasks` / `task_events`：统一任务账本与生命周期事件（主对话、子代理、定时任务）。

pub mod code_index;
pub mod tasks;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rusqlite::{Connection, OptionalExtension, params};

/// `<log_dir>/pawch.db` 路径。
pub fn db_path(log_dir: &Path) -> PathBuf {
    log_dir.join("pawch.db")
}

/// 打开并初始化 SQLite 库：若遇到损坏/非数据库文件（`SQLITE_CORRUPT` / `SQLITE_NOTADB`），
/// 自动将坏文件及伴生 `-wal`/`-shm` 改名备份为 `*.corrupt-<ts>` 并在原地重建干净库（自愈）。
pub fn open_or_recover_sqlite<F>(db_file: &Path, init: F) -> anyhow::Result<Connection>
where
    F: Fn(&Connection) -> rusqlite::Result<()>,
{
    if let Some(parent) = db_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match try_open_sqlite(db_file, &init) {
        Ok(conn) => Ok(conn),
        Err(e) if is_corrupt_sqlite_err(&e) => {
            quarantine_corrupt_db(db_file);
            Ok(try_open_sqlite(db_file, &init)?)
        }
        Err(e) => Err(e.into()),
    }
}

fn try_open_sqlite<F>(db_file: &Path, init: &F) -> rusqlite::Result<Connection>
where
    F: Fn(&Connection) -> rusqlite::Result<()>,
{
    let conn = Connection::open(db_file)?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // 每个库路径在当前进程首次打开时跑一次 PRAGMA quick_check(1)，提前捕获深层页损坏
    let key = db_file.to_string_lossy().to_lowercase();
    let checked = CHECKED_DBS.get_or_init(|| Mutex::new(HashSet::new()));
    let need_check = {
        let g = checked.lock().unwrap_or_else(|e| e.into_inner());
        !g.contains(&key)
    };
    if need_check {
        let res: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if res.trim().to_lowercase() != "ok" {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some(format!("quick_check failed: {res}")),
            ));
        }
        let mut g = checked.lock().unwrap_or_else(|e| e.into_inner());
        g.insert(key);
    }
    init(&conn)?;
    Ok(conn)
}

static CHECKED_DBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn is_corrupt_sqlite_err(err: &rusqlite::Error) -> bool {
    if let rusqlite::Error::SqliteFailure(f, _) = err
        && matches!(
            f.code,
            rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
        )
    {
        return true;
    }
    let msg = err.to_string().to_lowercase();
    msg.contains("malformed")
        || msg.contains("not a database")
        || msg.contains("quick_check failed")
}

fn quarantine_corrupt_db(db_file: &Path) {
    // 清理同目录下的旧 .corrupt-* 备份，只保留本次最新一份，避免反复损坏堆满磁盘
    if let (Some(parent), Some(fname)) = (
        db_file.parent(),
        db_file.file_name().and_then(|s| s.to_str()),
    ) {
        let prefix = format!("{fname}.corrupt-");
        if let Ok(rd) = std::fs::read_dir(parent) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    // 清除首次校验缓存，确保重建后的库重新走校验
    if let Some(checked) = CHECKED_DBS.get() {
        let key = db_file.to_string_lossy().to_lowercase();
        let mut g = checked.lock().unwrap_or_else(|e| e.into_inner());
        g.remove(&key);
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let base = db_file.to_string_lossy();
    for suffix in ["", "-wal", "-shm"] {
        let src = PathBuf::from(format!("{base}{suffix}"));
        if src.exists() {
            let dst = PathBuf::from(format!("{base}.corrupt-{ts}{suffix}"));
            let _ = std::fs::rename(&src, &dst).or_else(|_| std::fs::remove_file(&src));
        }
    }
    crate::observability::debug(&format!(
        "[db] 检测到 SQLite 文件损坏，已备份为 *.corrupt-{ts}（仅留最新一份）并自动重建: {}",
        db_file.display()
    ));
}

/// 打开并初始化 `<log_dir>/pawch.db`（自动建目录、建表，损坏时自动备份并重建）。
pub fn open_log_db(log_dir: &Path) -> anyhow::Result<Connection> {
    open_or_recover_sqlite(&db_path(log_dir), ensure_schema)
}

fn ensure_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions_meta (
            id            TEXT PRIMARY KEY,
            title         TEXT NOT NULL,
            created_at    TEXT NOT NULL,
            updated_at    TEXT NOT NULL,
            count         INTEGER NOT NULL,
            workspace     TEXT NOT NULL DEFAULT '',
            pinned        INTEGER NOT NULL DEFAULT 0,
            worktree_json TEXT NULL,
            is_subagent   INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_meta_sort
            ON sessions_meta(is_subagent, pinned DESC, updated_at DESC);

        CREATE TABLE IF NOT EXISTS memory_lib_meta (
            id      INTEGER PRIMARY KEY CHECK (id = 1),
            version INTEGER NOT NULL,
            model   TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS memory_entries (
            id         TEXT PRIMARY KEY,
            title      TEXT NOT NULL,
            workspace  TEXT NOT NULL DEFAULT '',
            project    TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL,
            count      INTEGER NOT NULL DEFAULT 0,
            chars      INTEGER NOT NULL DEFAULT 0,
            pinned     INTEGER NOT NULL DEFAULT 0,
            archived   INTEGER NOT NULL DEFAULT 0,
            digest     TEXT NOT NULL,
            snippet    TEXT NOT NULL,
            fp         TEXT NOT NULL DEFAULT '',
            vec_blob   BLOB NOT NULL
        );

        CREATE TABLE IF NOT EXISTS tasks (
            id               TEXT PRIMARY KEY,
            parent_id        TEXT NULL,
            session_id       TEXT NOT NULL,
            child_session_id TEXT NOT NULL DEFAULT '',
            kind             TEXT NOT NULL,
            label            TEXT NOT NULL DEFAULT '',
            model            TEXT NOT NULL DEFAULT '',
            task_chars       INTEGER NOT NULL DEFAULT 0,
            status           TEXT NOT NULL,
            attempt          INTEGER NOT NULL DEFAULT 1,
            tokens           INTEGER NOT NULL DEFAULT 0,
            duration_ms      INTEGER NOT NULL DEFAULT 0,
            started_at       INTEGER NOT NULL,
            updated_at       INTEGER NOT NULL,
            finished_at      INTEGER NULL,
            error            TEXT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tasks_session
            ON tasks(session_id, started_at DESC);
        CREATE INDEX IF NOT EXISTS idx_tasks_kind_started
            ON tasks(kind, started_at DESC);
        CREATE INDEX IF NOT EXISTS idx_tasks_status
            ON tasks(status);

        CREATE TABLE IF NOT EXISTS task_events (
            seq          INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id      TEXT NOT NULL,
            event_type   TEXT NOT NULL,
            operation_id TEXT NULL,
            payload      TEXT NOT NULL DEFAULT '{}',
            created_at   INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_task_events_task_seq
            ON task_events(task_id, seq);
        ",
    )
}

pub fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
        r.get(0)
    })
    .optional()
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// 将 `Vec<f32>` 打包为小端字节数组存入 SQLite BLOB。
pub fn pack_f32_le(v: &[f32]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(v.len() * 4);
    for &x in v {
        buf.extend_from_slice(&x.to_le_bytes());
    }
    buf
}

/// 从 SQLite BLOB 解包为 `Vec<f32>`。
pub fn unpack_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_f32_roundtrip() {
        let v = vec![0.0_f32, -1.25, 3.5, 42.0];
        let packed = pack_f32_le(&v);
        assert_eq!(packed.len(), v.len() * 4);
        assert_eq!(unpack_f32_le(&packed), v);
    }

    #[test]
    fn open_log_db_creates_wal_and_tables() {
        let dir = std::env::temp_dir().join(format!("pawch-db-init-{}", uuid::Uuid::new_v4()));
        let conn = open_log_db(&dir).unwrap();
        set_meta(&conn, "k", "v").unwrap();
        assert_eq!(get_meta(&conn, "k").unwrap().as_deref(), Some("v"));
        assert!(db_path(&dir).is_file());
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_log_db_auto_recovers_and_backs_up() {
        let dir = std::env::temp_dir().join(format!("pawch-db-corrupt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // 预先放一个旧的 .corrupt-* 备份，验证自愈时只留最新一份
        std::fs::write(dir.join("pawch.db.corrupt-1000"), b"old corrupt backup").unwrap();
        std::fs::write(
            db_path(&dir),
            b"this is definitely not a valid sqlite database",
        )
        .unwrap();

        let conn = open_log_db(&dir).unwrap();
        set_meta(&conn, "recovered", "yes").unwrap();
        assert_eq!(
            get_meta(&conn, "recovered").unwrap().as_deref(),
            Some("yes")
        );
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("pawch.db.corrupt-")
            })
            .collect();
        assert_eq!(
            backups.len(),
            1,
            "只应保留最新一份 .corrupt-* 备份: {backups:?}"
        );
        assert_ne!(
            backups[0].file_name().to_string_lossy(),
            "pawch.db.corrupt-1000"
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
