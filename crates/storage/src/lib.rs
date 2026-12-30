//! State & Config — SQLite session persistence & TOML config loader.

use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::Path;

/// Session ID, ticket ID, worktree path, agent name, and last recorded state.
pub type StoredSession = (String, String, String, String, String);

/// Persistent session store for crash recovery.
pub struct SessionStore {
    conn: Connection,
}

impl SessionStore {
    /// Open (or create) the SQLite database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path_ref = path.as_ref();
        let conn = Connection::open(&path)
            .with_context(|| format!("failed to open sqlite db at {}", path_ref.display()))?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                 session_id TEXT PRIMARY KEY,
                 ticket_id  TEXT NOT NULL,
                 worktree_path TEXT NOT NULL,
                 agent      TEXT NOT NULL,
                 state      TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );",
        )?;
        Ok(())
    }

    /// Persist a session snapshot.
    pub fn save_session(
        &self,
        session_id: &str,
        ticket_id: &str,
        worktree_path: &str,
        agent: &str,
        state: &str,
    ) -> Result<()> {
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute(
            "DELETE FROM sessions WHERE ticket_id = ?1 AND session_id <> ?2",
            rusqlite::params![ticket_id, session_id],
        )?;
        transaction.execute(
            "INSERT INTO sessions (session_id, ticket_id, worktree_path, agent, state, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, datetime('now'))
             ON CONFLICT(session_id) DO UPDATE SET
                 ticket_id = excluded.ticket_id,
                 worktree_path = excluded.worktree_path,
                 agent = excluded.agent,
                 state = excluded.state,
                 updated_at = excluded.updated_at",
            rusqlite::params![session_id, ticket_id, worktree_path, agent, state],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// List all persisted sessions (for crash-recovery restore).
    pub fn list_sessions(&self) -> Result<Vec<StoredSession>> {
        let mut stmt = self
            .conn
            .prepare("SELECT session_id, ticket_id, worktree_path, agent, state FROM sessions")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

/// TOML configuration loader for `.holdpoint.toml`.
pub mod config {
    use anyhow::{Context, Result};
    use serde::Deserialize;
    use std::path::Path;

    #[derive(Debug, Deserialize, Default)]
    pub struct HoldpointToml {
        pub workspace: Workspace,
        pub bootstrap: Bootstrap,
        pub agents: Agents,
    }

    #[derive(Debug, Deserialize, Default)]
    pub struct Workspace {
        pub base_branch: Option<String>,
        pub worktree_dir: Option<String>,
        pub branch_template: Option<String>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub struct Bootstrap {
        #[serde(default)]
        pub copy_files: Vec<String>,
        #[serde(default)]
        pub symlink_dirs: Vec<String>,
        #[serde(default)]
        pub post_create_commands: Vec<String>,
        #[serde(default)]
        pub pre_remove_commands: Vec<String>,
    }

    #[derive(Debug, Deserialize, Default)]
    pub struct Agents {
        pub default: Option<String>,
    }

    /// Load `.holdpoint.toml` from a repository root.
    pub fn load(repo_root: &Path) -> Result<HoldpointToml> {
        let path = repo_root.join(".holdpoint.toml");
        if !path.exists() {
            return Ok(HoldpointToml::default());
        }
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("failed reading {}", path.display()))?;
        let cfg: HoldpointToml =
            toml::from_str(&raw).with_context(|| format!("failed parsing {}", path.display()))?;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_replaces_previous_session_metadata_for_only_its_task() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.db");
        {
            let store = SessionStore::open(&path).unwrap();
            store
                .save_session("old", "A", "/tmp/a", "claude", "running")
                .unwrap();
            store
                .save_session("b", "B", "/tmp/b", "claude", "running")
                .unwrap();
            store
                .save_session("new", "A", "/tmp/a", "codex", "running")
                .unwrap();
        }
        let store = SessionStore::open(path).unwrap();
        let sessions = store.list_sessions().unwrap();
        assert_eq!(sessions.len(), 2);
        assert!(!sessions.iter().any(|s| s.0 == "old"));
        assert!(sessions.iter().any(|s| s.0 == "new" && s.3 == "codex"));
        assert!(sessions.iter().any(|s| s.0 == "b"));
    }

    #[test]
    fn saves_and_lists_sessions() {
        let db = tempfile::tempdir().unwrap();
        let store = SessionStore::open(db.path().join("test.db")).unwrap();
        store
            .save_session("s1", "ENG-1", "/tmp/wt", "claude", "running")
            .unwrap();
        store
            .save_session("s1", "ENG-1", "/tmp/wt", "claude", "idle")
            .unwrap();
        let sessions = store.list_sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].4, "idle");
    }
}
