//! Projects and workspaces (design 8.1). Git calls block, so they run on the
//! blocking pool.

use std::path::{Path, PathBuf};

use norn_core::{git, store};
use norn_protocol::RpcError;
use norn_protocol::model::{
    AgentKind, Project, SessionStartParams, Workspace, WorkspaceCreateParams, WorkspaceKind, WorkspaceState, topics,
};
use serde_json::json;

use crate::handlers::{db_error, to_value};
use crate::server::Daemon;

/// Run in a new worktree when present (design 8.1).
const SETUP_SCRIPT: &str = ".norn/setup.sh";
const WORKTREES_DIR: &str = ".norn-worktrees";

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RpcError::internal(e.to_string()))
}

impl Daemon {
    fn publish_project(&self, p: &Project) {
        if let Ok(v) = to_value(p) {
            self.bus.publish(topics::PROJECT_CHANGED, v);
        }
    }

    fn publish_workspace(&self, w: &Workspace) {
        if let Ok(v) = to_value(w) {
            self.bus.publish(topics::WORKSPACE_CHANGED, v);
        }
    }

    /// Adds a project (idempotent) together with its main workspace.
    pub async fn add_project(&self, path: &str) -> Result<Project, RpcError> {
        let path = expand_home(path);
        let (root, is_git, default_branch, current) = blocking(move || {
            let dir = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
            if !dir.is_dir() {
                return Err(format!("{} is not a directory", dir.display()));
            }
            Ok(match git::toplevel(&dir) {
                Some(top) => {
                    let top = top.canonicalize().unwrap_or(top);
                    let default_branch = git::default_branch(&top);
                    let current = git::current_branch(&top);
                    (top, true, default_branch, current)
                }
                None => (dir, false, None, None),
            })
        })
        .await?
        .map_err(RpcError::failed)?;

        let root_str = root.display().to_string();
        if let Some(existing) = self.db.project_by_path(&root_str).map_err(db_error)? {
            return Ok(existing);
        }
        let now = norn_core::now_ms();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_str.clone());
        let project = Project {
            id: store::new_id(),
            name: name.clone(),
            root_path: root_str.clone(),
            is_git,
            default_branch,
            created_at_ms: now,
        };
        let main = Workspace {
            id: store::new_id(),
            project_id: project.id.clone(),
            name,
            path: root_str,
            kind: WorkspaceKind::Main,
            branch: current,
            base_ref: None,
            state: WorkspaceState::Active,
            created_at_ms: now,
        };
        self.db.insert_project(&project).map_err(db_error)?;
        self.db.insert_workspace(&main).map_err(db_error)?;
        tracing::info!(project = %project.id, root = %project.root_path, "project added");
        self.publish_project(&project);
        self.publish_workspace(&main);
        self.sync_watchers();
        Ok(project)
    }

    /// Forgets a project. Files and worktrees on disk are left alone.
    pub fn remove_project(&self, id: &str) -> Result<(), RpcError> {
        let workspaces = self.db.workspaces(Some(id), true).map_err(db_error)?;
        for w in &workspaces {
            if self.workspace_busy(&w.id)? {
                return Err(RpcError::failed(format!(
                    "stop the running sessions in {} first",
                    w.name
                )));
            }
        }
        for w in &workspaces {
            self.drop_workspace_sessions(&w.id)?;
        }
        if !self.db.delete_project(id).map_err(db_error)? {
            return Err(RpcError::failed("no such project"));
        }
        for w in &workspaces {
            self.bus.publish(topics::WORKSPACE_REMOVED, json!({ "id": w.id }));
        }
        self.bus.publish(topics::PROJECT_REMOVED, json!({ "id": id }));
        self.sync_watchers();
        Ok(())
    }

    fn drop_workspace_sessions(&self, workspace_id: &str) -> Result<(), RpcError> {
        for s in self.db.sessions(Some(workspace_id)).map_err(db_error)? {
            self.forget_session(&s.id);
            self.bus.publish(topics::SESSION_REMOVED, json!({ "id": s.id }));
        }
        Ok(())
    }

    pub async fn create_workspace(&self, p: WorkspaceCreateParams) -> Result<Workspace, RpcError> {
        let project = self
            .db
            .project(&p.project_id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such project"))?;
        let name = p.name.trim().to_owned();
        if name.is_empty() {
            return Err(RpcError::invalid_params("name is empty"));
        }
        if !p.worktree {
            return Err(RpcError::invalid_params(
                "only worktree workspaces can be created; the main workspace already exists",
            ));
        }
        if !project.is_git {
            return Err(RpcError::failed("worktrees need a git repository"));
        }

        let root = PathBuf::from(&project.root_path);
        let slug = match store::slugify(&name) {
            s if s.is_empty() => format!("task-{}", &store::new_id()[20..]).to_lowercase(),
            s => s,
        };
        let parent = root.parent().unwrap_or(&root).join(WORKTREES_DIR).join(&project.name);
        let base = p
            .base_ref
            .clone()
            .filter(|b| !b.trim().is_empty())
            .or_else(|| project.default_branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned());

        // Pick a free directory and branch name: slug, slug-2, slug-3, ...
        let db_paths: Vec<String> = self
            .db
            .workspaces(None, true)
            .map_err(db_error)?
            .into_iter()
            .map(|w| w.path)
            .collect();
        let (path, branch) = blocking({
            let root = root.clone();
            let base = base.clone();
            move || -> Result<(PathBuf, String), String> {
                if !git::rev_exists(&root, &base) {
                    return Err(format!("{base} is not a branch or commit in this repository"));
                }
                for n in 1..100 {
                    let suffix = if n == 1 { String::new() } else { format!("-{n}") };
                    let path = parent.join(format!("{slug}{suffix}"));
                    let branch = format!("norn/{slug}{suffix}");
                    if path.exists()
                        || db_paths.contains(&path.display().to_string())
                        || git::branch_exists(&root, &branch)
                    {
                        continue;
                    }
                    std::fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                    git::worktree_add(&root, &path, &branch, &base).map_err(|e| e.to_string())?;
                    return Ok((path, branch));
                }
                Err("could not find a free name for the worktree".to_owned())
            }
        })
        .await?
        .map_err(RpcError::failed)?;

        let ws = Workspace {
            id: store::new_id(),
            project_id: project.id.clone(),
            name,
            path: path.display().to_string(),
            kind: WorkspaceKind::Worktree,
            branch: Some(branch),
            base_ref: Some(base),
            state: WorkspaceState::Active,
            created_at_ms: norn_core::now_ms(),
        };
        self.db.insert_workspace(&ws).map_err(db_error)?;
        tracing::info!(workspace = %ws.id, path = %ws.path, "worktree created");
        self.publish_workspace(&ws);
        self.sync_watchers();

        if path.join(SETUP_SCRIPT).is_file() {
            let started = self
                .start_session(SessionStartParams {
                    workspace_id: ws.id.clone(),
                    agent: AgentKind::Shell,
                    title: Some("Setup".to_owned()),
                    command: Some(format!("sh {SETUP_SCRIPT}")),
                    resume_session_id: None,
                    profile_id: None,
                    cols: 120,
                    rows: 30,
                })
                .await;
            if let Err(e) = started {
                tracing::warn!(error = %e, "could not run setup script");
            }
        }
        Ok(ws)
    }

    pub fn archive_workspace(&self, id: &str) -> Result<Workspace, RpcError> {
        let ws = self.workspace_or_err(id)?;
        if ws.kind == WorkspaceKind::Main {
            return Err(RpcError::failed("the main workspace cannot be archived"));
        }
        if self.workspace_busy(id)? {
            return Err(RpcError::failed("stop the running sessions first"));
        }
        self.db
            .set_workspace_state(id, WorkspaceState::Archived)
            .map_err(db_error)?;
        let ws = self.workspace_or_err(id)?;
        self.publish_workspace(&ws);
        self.sync_watchers();
        Ok(ws)
    }

    /// Deletes a worktree workspace: removes the worktree directory (the
    /// branch is kept) and the workspace's sessions.
    pub async fn delete_workspace(&self, id: &str, force: bool) -> Result<(), RpcError> {
        let ws = self.workspace_or_err(id)?;
        if ws.kind == WorkspaceKind::Main {
            return Err(RpcError::failed(
                "the main workspace cannot be deleted; remove the project instead",
            ));
        }
        if self.workspace_busy(id)? {
            return Err(RpcError::failed("stop the running sessions first"));
        }
        let project = self.db.project(&ws.project_id).map_err(db_error)?;
        let path = PathBuf::from(&ws.path);
        if let Some(project) = project
            && path.exists()
        {
            let root = PathBuf::from(&project.root_path);
            blocking(move || -> Result<(), RpcError> {
                if !force && git::is_dirty(&path).unwrap_or(false) {
                    let mut e = RpcError::failed("the worktree has uncommitted changes");
                    e.data = Some(json!({ "dirty": true }));
                    return Err(e);
                }
                git::worktree_remove(&root, &path, force).map_err(|e| RpcError::failed(e.to_string()))
            })
            .await??;
        }
        self.drop_workspace_sessions(id)?;
        self.db.delete_workspace(id).map_err(db_error)?;
        self.bus.publish(topics::WORKSPACE_REMOVED, json!({ "id": id }));
        self.sync_watchers();
        Ok(())
    }

    fn workspace_or_err(&self, id: &str) -> Result<Workspace, RpcError> {
        self.db
            .workspace(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such workspace"))
    }
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| Path::new(&h).join(rest))
            .unwrap_or_else(|| path.into()),
        None => PathBuf::from(path),
    }
}
