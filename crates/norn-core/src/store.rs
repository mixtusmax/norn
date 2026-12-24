//! Rows for projects, workspaces and sessions.
//!
//! Terminal ids are not stored: terminals live only as long as the daemon,
//! so `Session::terminal_id` is filled in by the daemon at read time.

use norn_protocol::model::{
    AgentKind, Project, Session, SessionStatus, StatusSource, Workspace, WorkspaceKind, WorkspaceState,
};
use rusqlite::{OptionalExtension, Row, params};

use crate::{Db, DbError};

pub fn new_id() -> String {
    ulid::Ulid::generate().to_string()
}

/// A short, path- and branch-safe name: lowercase ASCII letters, digits, '-'.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn project_row(r: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        name: r.get(1)?,
        root_path: r.get(2)?,
        is_git: r.get(3)?,
        default_branch: r.get(4)?,
        created_at_ms: r.get(5)?,
    })
}

const PROJECT_COLS: &str = "id, name, root_path, is_git, default_branch, created_at";

fn workspace_row(r: &Row<'_>) -> rusqlite::Result<Workspace> {
    let kind: String = r.get(4)?;
    let state: String = r.get(7)?;
    Ok(Workspace {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        path: r.get(3)?,
        kind: if kind == "main" {
            WorkspaceKind::Main
        } else {
            WorkspaceKind::Worktree
        },
        branch: r.get(5)?,
        base_ref: r.get(6)?,
        state: if state == "archived" {
            WorkspaceState::Archived
        } else {
            WorkspaceState::Active
        },
        created_at_ms: r.get(8)?,
    })
}

const WORKSPACE_COLS: &str = "id, project_id, name, path, kind, branch, base_ref, state, created_at";

fn session_row(r: &Row<'_>) -> rusqlite::Result<Session> {
    let agent: String = r.get(2)?;
    let status: String = r.get(4)?;
    let source: String = r.get(5)?;
    Ok(Session {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        agent: AgentKind::parse(&agent).unwrap_or(AgentKind::Shell),
        title: r.get(3)?,
        status: SessionStatus::parse(&status).unwrap_or(SessionStatus::Exited),
        status_source: match source.as_str() {
            "hook" => StatusSource::Hook,
            "heuristic" => StatusSource::Heuristic,
            _ => StatusSource::Process,
        },
        status_detail: r.get(6)?,
        terminal_id: None,
        agent_session_ref: r.get(7)?,
        profile_id: r.get(8)?,
        exit_code: r.get(9)?,
        created_at_ms: r.get(10)?,
        ended_at_ms: r.get(11)?,
    })
}

const SESSION_COLS: &str = "id, workspace_id, agent, title, status, status_source, status_detail, \
                            agent_session_ref, profile_id, exit_code, created_at, ended_at";

fn source_str(s: StatusSource) -> &'static str {
    match s {
        StatusSource::Hook => "hook",
        StatusSource::Process => "process",
        StatusSource::Heuristic => "heuristic",
    }
}

fn kind_str(k: WorkspaceKind) -> &'static str {
    match k {
        WorkspaceKind::Main => "main",
        WorkspaceKind::Worktree => "worktree",
    }
}

fn state_str(s: WorkspaceState) -> &'static str {
    match s {
        WorkspaceState::Active => "active",
        WorkspaceState::Archived => "archived",
    }
}

impl Db {
    // ---------------------------------------------------------- projects

    pub fn insert_project(&self, p: &Project) -> Result<(), DbError> {
        self.conn().execute(
            &format!("INSERT INTO project ({PROJECT_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
            params![p.id, p.name, p.root_path, p.is_git, p.default_branch, p.created_at_ms],
        )?;
        Ok(())
    }

    pub fn projects(&self) -> Result<Vec<Project>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROJECT_COLS} FROM project ORDER BY name COLLATE NOCASE"
        ))?;
        Ok(stmt.query_map([], project_row)?.collect::<Result<_, _>>()?)
    }

    pub fn project(&self, id: &str) -> Result<Option<Project>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PROJECT_COLS} FROM project WHERE id = ?1"),
                [id],
                project_row,
            )
            .optional()?)
    }

    pub fn project_by_path(&self, root: &str) -> Result<Option<Project>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PROJECT_COLS} FROM project WHERE root_path = ?1"),
                [root],
                project_row,
            )
            .optional()?)
    }

    /// Deletes the project and, by cascade, its workspaces and sessions.
    pub fn delete_project(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM project WHERE id = ?1", [id])? > 0)
    }

    // -------------------------------------------------------- workspaces

    pub fn insert_workspace(&self, w: &Workspace) -> Result<(), DbError> {
        self.conn().execute(
            &format!("INSERT INTO workspace ({WORKSPACE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
            params![
                w.id,
                w.project_id,
                w.name,
                w.path,
                kind_str(w.kind),
                w.branch,
                w.base_ref,
                state_str(w.state),
                w.created_at_ms
            ],
        )?;
        Ok(())
    }

    pub fn workspaces(&self, project_id: Option<&str>, include_archived: bool) -> Result<Vec<Workspace>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKSPACE_COLS} FROM workspace
             WHERE (?1 IS NULL OR project_id = ?1) AND (?2 OR state = 'active')
             ORDER BY kind = 'worktree', created_at"
        ))?;
        Ok(stmt
            .query_map(params![project_id, include_archived], workspace_row)?
            .collect::<Result<_, _>>()?)
    }

    pub fn workspace(&self, id: &str) -> Result<Option<Workspace>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WORKSPACE_COLS} FROM workspace WHERE id = ?1"),
                [id],
                workspace_row,
            )
            .optional()?)
    }

    pub fn workspace_path_taken(&self, path: &str) -> Result<bool, DbError> {
        Ok(self
            .conn()
            .query_row("SELECT EXISTS (SELECT 1 FROM workspace WHERE path = ?1)", [path], |r| {
                r.get(0)
            })?)
    }

    pub fn set_workspace_state(&self, id: &str, state: WorkspaceState) -> Result<bool, DbError> {
        Ok(self.conn().execute(
            "UPDATE workspace SET state = ?2 WHERE id = ?1",
            params![id, state_str(state)],
        )? > 0)
    }

    pub fn delete_workspace(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM workspace WHERE id = ?1", [id])? > 0)
    }

    // ---------------------------------------------------------- sessions

    pub fn insert_session(&self, s: &Session) -> Result<(), DbError> {
        self.conn().execute(
            &format!("INSERT INTO session ({SESSION_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"),
            params![
                s.id,
                s.workspace_id,
                s.agent.as_str(),
                s.title,
                s.status.as_str(),
                source_str(s.status_source),
                s.status_detail,
                s.agent_session_ref,
                s.profile_id,
                s.exit_code,
                s.created_at_ms,
                s.ended_at_ms
            ],
        )?;
        Ok(())
    }

    /// Writes every mutable column of a session.
    pub fn update_session(&self, s: &Session) -> Result<(), DbError> {
        self.conn().execute(
            "UPDATE session SET title = ?2, status = ?3, status_source = ?4, status_detail = ?5,
                    agent_session_ref = ?6, exit_code = ?7, ended_at = ?8
             WHERE id = ?1",
            params![
                s.id,
                s.title,
                s.status.as_str(),
                source_str(s.status_source),
                s.status_detail,
                s.agent_session_ref,
                s.exit_code,
                s.ended_at_ms
            ],
        )?;
        Ok(())
    }

    pub fn sessions(&self, workspace_id: Option<&str>) -> Result<Vec<Session>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SESSION_COLS} FROM session WHERE (?1 IS NULL OR workspace_id = ?1) ORDER BY created_at"
        ))?;
        Ok(stmt
            .query_map(params![workspace_id], session_row)?
            .collect::<Result<_, _>>()?)
    }

    pub fn session(&self, id: &str) -> Result<Option<Session>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {SESSION_COLS} FROM session WHERE id = ?1"),
                [id],
                session_row,
            )
            .optional()?)
    }

    pub fn delete_session(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM session WHERE id = ?1", [id])? > 0)
    }

    /// Sessions left running by a previous daemon run lost their process.
    /// Marks them exited and returns how many there were.
    pub fn end_orphaned_sessions(&self, now_ms: i64) -> Result<usize, DbError> {
        Ok(self.conn().execute(
            "UPDATE session SET status = 'exited', status_source = 'process',
                    status_detail = 'The daemon restarted while this session was running.',
                    ended_at = ?1
             WHERE status != 'exited'",
            [now_ms],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, path: &str) -> Project {
        Project {
            id: id.into(),
            name: "demo".into(),
            root_path: path.into(),
            is_git: true,
            default_branch: Some("main".into()),
            created_at_ms: 1,
        }
    }

    fn workspace(id: &str, project_id: &str, path: &str, kind: WorkspaceKind) -> Workspace {
        Workspace {
            id: id.into(),
            project_id: project_id.into(),
            name: id.into(),
            path: path.into(),
            kind,
            branch: None,
            base_ref: None,
            state: WorkspaceState::Active,
            created_at_ms: 1,
        }
    }

    fn session(id: &str, ws: &str) -> Session {
        Session {
            id: id.into(),
            workspace_id: ws.into(),
            agent: AgentKind::ClaudeCode,
            title: "Claude Code".into(),
            status: SessionStatus::Working,
            status_source: StatusSource::Hook,
            status_detail: None,
            terminal_id: None,
            agent_session_ref: None,
            profile_id: None,
            exit_code: None,
            created_at_ms: 1,
            ended_at_ms: None,
        }
    }

    #[test]
    fn crud_and_cascade() {
        let db = Db::open_in_memory().unwrap();
        db.insert_project(&project("p1", "/r")).unwrap();
        assert!(db.insert_project(&project("p2", "/r")).is_err(), "root path is unique");
        db.insert_workspace(&workspace("w1", "p1", "/r", WorkspaceKind::Main))
            .unwrap();
        db.insert_workspace(&workspace("w2", "p1", "/r-wt", WorkspaceKind::Worktree))
            .unwrap();
        assert!(db.workspace_path_taken("/r-wt").unwrap());

        let mut s = session("s1", "w2");
        db.insert_session(&s).unwrap();
        s.status = SessionStatus::WaitingInput;
        s.status_detail = Some("Allow Bash?".into());
        s.agent_session_ref = Some("abc".into());
        db.update_session(&s).unwrap();
        assert_eq!(db.session("s1").unwrap().unwrap(), s);

        db.set_workspace_state("w2", WorkspaceState::Archived).unwrap();
        assert_eq!(db.workspaces(Some("p1"), false).unwrap().len(), 1);
        let all = db.workspaces(Some("p1"), true).unwrap();
        assert_eq!(
            all.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            ["w1", "w2"],
            "main first"
        );

        assert_eq!(db.end_orphaned_sessions(5).unwrap(), 1);
        let s = db.session("s1").unwrap().unwrap();
        assert_eq!((s.status, s.ended_at_ms), (SessionStatus::Exited, Some(5)));

        db.delete_project("p1").unwrap();
        assert!(db.workspaces(None, true).unwrap().is_empty());
        assert!(db.sessions(None).unwrap().is_empty());
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("  Fix Login Bug! "), "fix-login-bug");
        assert_eq!(slugify("修复登录"), "");
        assert_eq!(slugify("a__b--c"), "a-b-c");
        assert_eq!(slugify(&"x".repeat(80)).len(), 40);
    }
}
