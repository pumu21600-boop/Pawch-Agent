//! SQLite 本地索引底座（`<log_dir>/pawch.db` + `<workspace>/.agent/index.db`）。
//!
//! - 使用 `rusqlite` `bundled` 内嵌编译，目标机器无需 C 编译器或系统 sqlite3。
//! - 统一开启 `WAL` + `NORMAL` + `busy_timeout = 5000`，兼顾并发读与断电安全。
//! - 现阶段承接：
//!   1. `sessions_meta`：会话元数据索引（替代 `SessionManager::list()` 全盘遍历解析 JSON）。
//!   2. `memory_lib_meta` / `memory_entries`：记忆库摘要与向量 BLOB 索引（替代整份 `library.json` 读写）。
//!   3. `code_index`：工作区代码索引（`<workspace>/.agent/index.db`，含 `files` + FTS5 + `symbols`）。

pub mod code_index;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

/// `<log_dir>/pawch.db` 路径。
pub fn db_path(log_dir: &Path) -> PathBuf {
    log_dir.join("pawch.db")
}

/// 打开并初始化 `<log_dir>/pawch.db`（自动建目录与表结构）。
pub fn open_log_db(log_dir: &Path) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(log_dir)?;
    let conn = Connection::open(db_path(log_dir))?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    ensure_schema(&conn)?;
    Ok(conn)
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
        ",
    )
}

pub fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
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
}
