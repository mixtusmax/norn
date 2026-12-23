//! SQLite storage with numbered, forward-only migrations.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension};

/// Ordered migrations. Never edit an applied entry; append a new one.
const MIGRATIONS: &[(u32, &str)] = &[
    (
        1,
        "CREATE TABLE setting (
            key        TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );",
    ),
    (
        2,
        "CREATE TABLE project (
            id             TEXT PRIMARY KEY,
            name           TEXT NOT NULL,
            root_path      TEXT NOT NULL UNIQUE,
            is_git         INTEGER NOT NULL,
            default_branch TEXT,
            created_at     INTEGER NOT NULL
        );
        CREATE TABLE workspace (
            id         TEXT PRIMARY KEY,
            project_id TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            name       TEXT NOT NULL,
            path       TEXT NOT NULL UNIQUE,
            kind       TEXT NOT NULL CHECK (kind IN ('main', 'worktree')),
            branch     TEXT,
            base_ref   TEXT,
            state      TEXT NOT NULL CHECK (state IN ('active', 'archived')),
            created_at INTEGER NOT NULL
        );
        CREATE INDEX workspace_project ON workspace(project_id);
        CREATE TABLE session (
            id                TEXT PRIMARY KEY,
            workspace_id      TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
            agent             TEXT NOT NULL,
            title             TEXT NOT NULL,
            status            TEXT NOT NULL,
            status_source     TEXT NOT NULL,
            status_detail     TEXT,
            agent_session_ref TEXT,
            exit_code         INTEGER,
            created_at        INTEGER NOT NULL,
            ended_at          INTEGER
        );
        CREATE INDEX session_workspace ON session(workspace_id);",
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    TooNew { found: u32, supported: u32 },
    #[error("{0}")]
    Invalid(String),
}

pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Db {
    /// Opens (creating if needed) the database and applies pending migrations.
    /// An existing database is backed up before it is migrated.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&conn, path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: path.to_owned(),
        })
    }

    /// In-memory database for tests.
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        migrate(&conn, Path::new(":memory:"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: PathBuf::from(":memory:"),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> Result<u32, DbError> {
        current_version(&self.conn())
    }

    /// Locks the connection. Keep the guard short-lived.
    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |(v, _)| *v)
}

fn current_version(conn: &Connection) -> Result<u32, DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )?;
    let v: Option<u32> = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r.get(0))
        .optional()?
        .flatten();
    Ok(v.unwrap_or(0))
}

fn migrate(conn: &Connection, path: &Path) -> Result<(), DbError> {
    let current = current_version(conn)?;
    let latest = latest_version();
    if current > latest {
        return Err(DbError::TooNew {
            found: current,
            supported: latest,
        });
    }
    if current == latest {
        return Ok(());
    }
    if current > 0 && path != Path::new(":memory:") {
        let backup = path.with_extension(format!("db.bak-v{current}"));
        if !backup.exists() {
            let target = backup
                .to_str()
                .ok_or_else(|| DbError::Invalid("database path is not UTF-8".into()))?;
            conn.execute("VACUUM INTO ?1", [target])?;
            tracing::info!(backup = %backup.display(), "backed up database before migration");
        }
    }
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            (version, crate::now_ms()),
        )?;
        tx.commit()?;
        tracing::info!(version, "applied database migration");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_fresh_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("norn.db");
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), latest_version());
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), latest_version());
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("norn.db");
        let db = Db::open(&path).unwrap();
        db.conn()
            .execute("INSERT INTO schema_migrations VALUES (9999, 0)", [])
            .unwrap();
        drop(db);
        assert!(matches!(Db::open(&path), Err(DbError::TooNew { found: 9999, .. })));
    }
}
