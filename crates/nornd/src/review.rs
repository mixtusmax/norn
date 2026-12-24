//! Git operations, review notes, sending feedback to agents, commit/PR drafts
//! and PR creation (M3). See `docs/modules/review.md`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use norn_core::{git, git_review, review};
use norn_protocol::RpcError;
use norn_protocol::model::{SessionStatus, Workspace};
use norn_protocol::providers::{AuthStyle, Provider};
use norn_protocol::review::{
    CommitDraftResult, DiffScope, GitCommitInfo, GitCommitParams, GitCommitResult, GitDiffParams, GitDiffResult,
    GitLogParams, GitPrCreateParams, GitPrDraftParams, GitPushParams, GitPushResult, GitStageParams, GitStatus,
    PrCreateResult, PrDraftResult, ReviewAddParams, ReviewListParams, ReviewNote, ReviewNoteState, ReviewSendParams,
    ReviewSendResult, ReviewUpdateParams, topics,
};
use serde_json::json;

use crate::handlers::{db_error, to_value};
use crate::server::Daemon;

impl Daemon {
    fn workspace_dir(&self, workspace_id: &str) -> Result<(Workspace, PathBuf), RpcError> {
        let ws = self
            .db
            .workspace(workspace_id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such workspace"))?;
        let dir = PathBuf::from(&ws.path);
        if !dir.is_dir() {
            return Err(RpcError::failed(format!("workspace directory {} is missing", ws.path)));
        }
        Ok((ws, dir))
    }

    /// Serializes git write operations per repository root (design 8.2).
    fn repo_lock(&self, dir: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let key = git::toplevel(dir).unwrap_or_else(|| dir.to_owned());
        let mut map = self.git_locks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn sync_watchers(&self) {
        if let Ok(wss) = self.db.workspaces(None, false) {
            let pairs: Vec<(String, PathBuf)> = wss.into_iter().map(|w| (w.id, PathBuf::from(w.path))).collect();
            self.watcher.sync(&pairs);
        }
    }

    // --------------------------------------------------------------- git

    pub async fn git_status(&self, workspace_id: &str) -> Result<GitStatus, RpcError> {
        let (ws, dir) = self.workspace_dir(workspace_id)?;
        let ws_id = ws.id;
        tokio::task::spawn_blocking(move || git_review::status(&ws_id, &dir))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)
    }

    pub async fn git_diff(&self, p: GitDiffParams) -> Result<GitDiffResult, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let project = self.db.project(&ws.project_id).map_err(db_error)?;
        let base_ref = p
            .base_ref
            .or(ws.base_ref)
            .or_else(|| project.and_then(|pr| pr.default_branch));
        let ws_id = ws.id;
        let scope = p.scope;
        let commit = p.commit;
        let path = p.path;
        tokio::task::spawn_blocking(move || {
            git_review::diff(
                &ws_id,
                &dir,
                scope,
                base_ref.as_deref(),
                commit.as_deref(),
                path.as_deref(),
            )
        })
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?
        .map_err(git_err)
    }

    pub async fn git_log(&self, p: GitLogParams) -> Result<Vec<GitCommitInfo>, RpcError> {
        let (_, dir) = self.workspace_dir(&p.workspace_id)?;
        let limit = p.limit.unwrap_or(20);
        tokio::task::spawn_blocking(move || git_review::log(&dir, limit))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)
    }

    pub async fn git_stage(&self, p: GitStageParams) -> Result<GitStatus, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let lock = self.repo_lock(&dir);
        let _guard = lock.lock().await;
        let dir2 = dir.clone();
        let paths = p.paths;
        tokio::task::spawn_blocking(move || git_review::stage(&dir2, &paths))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)?;
        self.bus.publish(topics::GIT_STATUS, json!({ "workspaceId": ws.id }));
        self.git_status(&ws.id).await
    }

    pub async fn git_unstage(&self, p: GitStageParams) -> Result<GitStatus, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let lock = self.repo_lock(&dir);
        let _guard = lock.lock().await;
        let dir2 = dir.clone();
        let paths = p.paths;
        tokio::task::spawn_blocking(move || git_review::unstage(&dir2, &paths))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)?;
        self.bus.publish(topics::GIT_STATUS, json!({ "workspaceId": ws.id }));
        self.git_status(&ws.id).await
    }

    pub async fn git_commit_draft(
        &self,
        workspace_id: &str,
        include_unstaged: bool,
    ) -> Result<CommitDraftResult, RpcError> {
        let staged = self
            .git_diff(GitDiffParams {
                workspace_id: workspace_id.to_owned(),
                scope: DiffScope::Staged,
                base_ref: None,
                commit: None,
                path: None,
            })
            .await?;
        let files = if !staged.files.is_empty() || !include_unstaged {
            staged.files
        } else {
            self.git_diff(GitDiffParams {
                workspace_id: workspace_id.to_owned(),
                scope: DiffScope::Unstaged,
                base_ref: None,
                commit: None,
                path: None,
            })
            .await?
            .files
        };
        let prov = self.pick_draft_provider();
        let prov_ref = prov.as_ref().map(|(p, key, model)| (p, key.as_str(), model.as_deref()));
        Ok(review::generate_commit_draft(&files, prov_ref).await)
    }

    pub async fn git_commit(&self, p: GitCommitParams) -> Result<GitCommitResult, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let lock = self.repo_lock(&dir);
        let _guard = lock.lock().await;
        let msg = p.message;
        let stage_all = p.stage_all;
        let res = tokio::task::spawn_blocking(move || git_review::commit(&dir, &msg, stage_all))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)?;
        self.bus.publish(topics::GIT_STATUS, json!({ "workspaceId": ws.id }));
        Ok(res)
    }

    pub async fn git_push(&self, p: GitPushParams) -> Result<GitPushResult, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let lock = self.repo_lock(&dir);
        let _guard = lock.lock().await;
        let remote = p.remote;
        let set_upstream = p.set_upstream;
        let res = tokio::task::spawn_blocking(move || git_review::push(&dir, remote.as_deref(), set_upstream))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(git_err)?;
        self.bus.publish(topics::GIT_STATUS, json!({ "workspaceId": ws.id }));
        Ok(res)
    }

    pub async fn git_pr_draft(&self, p: GitPrDraftParams) -> Result<PrDraftResult, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let project = self.db.project(&ws.project_id).map_err(db_error)?;
        let base_branch = p
            .base_branch
            .or(ws.base_ref)
            .or_else(|| project.and_then(|pr| pr.default_branch))
            .unwrap_or_else(|| "main".to_owned());
        let env_vars = self.base_env().await.vars.clone();
        let gh_override = self
            .db
            .setting("git.gh.path")
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_owned));
        let gh_installed = git_review::gh_binary(&env_vars, gh_override.as_deref()).is_some();

        let dir_c = dir.clone();
        let base_c = base_branch.clone();
        let (head_branch, commits) = tokio::task::spawn_blocking(move || {
            let head = git::current_branch(&dir_c).unwrap_or_else(|| "HEAD".into());
            let commits = git_review::commits_since(&dir_c, &base_c).unwrap_or_default();
            (head, commits)
        })
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?;

        let diff = self
            .git_diff(GitDiffParams {
                workspace_id: ws.id,
                scope: DiffScope::Base,
                base_ref: Some(base_branch.clone()),
                commit: None,
                path: None,
            })
            .await?;
        let prov = self.pick_draft_provider();
        let prov_ref = prov.as_ref().map(|(p, key, model)| (p, key.as_str(), model.as_deref()));

        Ok(review::generate_pr_draft(
            &base_branch,
            &head_branch,
            &commits,
            &diff.files,
            gh_installed,
            prov_ref,
        )
        .await)
    }

    pub async fn git_pr_create(&self, p: GitPrCreateParams) -> Result<PrCreateResult, RpcError> {
        let (ws, dir) = self.workspace_dir(&p.workspace_id)?;
        let lock = self.repo_lock(&dir);
        let _guard = lock.lock().await;
        let project = self.db.project(&ws.project_id).map_err(db_error)?;
        let base_branch = p
            .base_branch
            .or(ws.base_ref)
            .or_else(|| project.and_then(|pr| pr.default_branch));
        let env_vars = self.base_env().await.vars.clone();
        let gh_override = self
            .db
            .setting("git.gh.path")
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_owned));
        let title = p.title;
        let body = p.body;
        let draft = p.draft;
        tokio::task::spawn_blocking(move || {
            git_review::gh_create_pr(
                &dir,
                &env_vars,
                gh_override.as_deref(),
                &title,
                &body,
                base_branch.as_deref(),
                draft,
            )
        })
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?
        .map_err(git_err)
    }

    /// Picks the best available API-key provider for commit/PR draft generation
    /// (prefers the active profile's mapped providers).
    fn pick_draft_provider(&self) -> Option<(Provider, String, Option<String>)> {
        if let Ok(profiles) = self.db.profiles()
            && let Some(active) = profiles.into_iter().find(|p| p.is_active)
        {
            for entry in active.mapping.values() {
                if let Ok(Some(rec)) = self.db.provider(&entry.provider_id)
                    && rec.provider.auth_style != AuthStyle::OfficialOauth
                    && let Some(ref sref) = rec.secret_ref
                    && let Ok(Some(key)) = self.secrets.get(sref)
                {
                    return Some((rec.provider, key, entry.model.clone()));
                }
            }
        }
        if let Ok(providers) = self.db.providers() {
            for rec in providers {
                if rec.provider.auth_style != AuthStyle::OfficialOauth
                    && let Some(ref sref) = rec.secret_ref
                    && let Ok(Some(key)) = self.secrets.get(sref)
                {
                    return Some((rec.provider, key, None));
                }
            }
        }
        None
    }

    // ------------------------------------------------------------ review

    pub fn review_list(&self, p: ReviewListParams) -> Result<Vec<ReviewNote>, RpcError> {
        let (_, dir) = self.workspace_dir(&p.workspace_id)?;
        let mut notes = self
            .db
            .review_notes(&p.workspace_id, p.include_resolved)
            .map_err(db_error)?;
        review::relocate_notes(&self.db, &dir, &mut notes);
        Ok(notes)
    }

    pub fn review_add(&self, p: ReviewAddParams) -> Result<ReviewNote, RpcError> {
        let (_, dir) = self.workspace_dir(&p.workspace_id)?;
        let body = p.body.trim();
        if body.is_empty() {
            return Err(RpcError::invalid_params("review note body cannot be empty"));
        }
        let rel_path = p.path.trim().trim_start_matches("./");
        if rel_path.is_empty() || rel_path.contains("..") {
            return Err(RpcError::invalid_params("invalid file path"));
        }
        let line_start = p.line_start.max(1);
        let line_end = p.line_end.max(line_start);
        let (anchor_hash, anchor_text) = review::read_anchor(&dir, rel_path, line_start, line_end);
        let now = norn_core::now_ms();
        let note = ReviewNote {
            id: norn_core::store::new_id(),
            workspace_id: p.workspace_id,
            path: rel_path.to_owned(),
            line_start,
            line_end,
            anchor_hash,
            anchor_text,
            body: body.to_owned(),
            state: ReviewNoteState::Open,
            created_at_ms: now,
            updated_at_ms: now,
        };
        self.db.insert_review_note(&note).map_err(db_error)?;
        if let Ok(v) = to_value(&note) {
            self.bus.publish(topics::REVIEW_CHANGED, v);
        }
        Ok(note)
    }

    pub fn review_update(&self, p: ReviewUpdateParams) -> Result<ReviewNote, RpcError> {
        let mut note = self
            .db
            .review_note(&p.id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such review note"))?;
        if let Some(body) = p.body {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                return Err(RpcError::invalid_params("review note body cannot be empty"));
            }
            note.body = trimmed.to_owned();
        }
        if let Some(state) = p.state {
            note.state = state;
        }
        note.updated_at_ms = norn_core::now_ms();
        self.db.update_review_note(&note).map_err(db_error)?;
        if let Ok(v) = to_value(&note) {
            self.bus.publish(topics::REVIEW_CHANGED, v);
        }
        Ok(note)
    }

    pub fn review_delete(&self, id: &str) -> Result<(), RpcError> {
        let note = self
            .db
            .review_note(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such review note"))?;
        self.db.delete_review_note(id).map_err(db_error)?;
        self.bus.publish(
            topics::REVIEW_REMOVED,
            json!({ "id": id, "workspaceId": note.workspace_id }),
        );
        Ok(())
    }

    pub async fn review_send_to_agent(&self, p: ReviewSendParams) -> Result<ReviewSendResult, RpcError> {
        let (_, dir) = self.workspace_dir(&p.workspace_id)?;
        let session = self
            .db
            .session(&p.session_id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such session"))?;
        if session.workspace_id != p.workspace_id {
            return Err(RpcError::invalid_params("session belongs to a different workspace"));
        }
        if session.status == SessionStatus::Exited {
            return Err(RpcError::failed("target session has already exited"));
        }
        let terminal_id = self
            .live
            .terminal_of(&session.id)
            .ok_or_else(|| RpcError::failed("target session has no running terminal"))?;
        let terminal = self
            .terminals
            .get(terminal_id)
            .ok_or_else(|| RpcError::failed("target terminal is no longer active"))?;

        let mut all = self.db.review_notes(&p.workspace_id, true).map_err(db_error)?;
        review::relocate_notes(&self.db, &dir, &mut all);
        let mut selected: Vec<ReviewNote> = if p.note_ids.is_empty() {
            all.into_iter().filter(|n| n.state == ReviewNoteState::Open).collect()
        } else {
            all.into_iter().filter(|n| p.note_ids.contains(&n.id)).collect()
        };
        if selected.is_empty() {
            return Err(RpcError::failed("no review notes selected to send"));
        }

        let prompt = review::format_review_prompt(&dir, &selected, p.extra_prompt.as_deref());
        if terminal.bracketed_paste() {
            let mut framed = Vec::with_capacity(prompt.len() + 16);
            framed.extend_from_slice(b"\x1b[200~");
            framed.extend_from_slice(prompt.as_bytes());
            framed.extend_from_slice(b"\x1b[201~");
            terminal
                .write(&framed)
                .map_err(|e| RpcError::failed(format!("could not write to terminal: {e}")))?;
            tokio::time::sleep(Duration::from_millis(60)).await;
            terminal
                .write(b"\r")
                .map_err(|e| RpcError::failed(format!("could not submit to terminal: {e}")))?;
        } else {
            let mut raw = prompt.as_bytes().to_vec();
            raw.push(b'\r');
            terminal
                .write(&raw)
                .map_err(|e| RpcError::failed(format!("could not write to terminal: {e}")))?;
        }
        self.on_terminal_input(terminal_id, b"\r");

        let now = norn_core::now_ms();
        let mut sent_ids = Vec::with_capacity(selected.len());
        for note in &mut selected {
            note.state = ReviewNoteState::Sent;
            note.updated_at_ms = now;
            self.db.update_review_note(note).map_err(db_error)?;
            if let Ok(v) = to_value(&*note) {
                self.bus.publish(topics::REVIEW_CHANGED, v);
            }
            sent_ids.push(note.id.clone());
        }

        tracing::info!(
            session = %session.id,
            workspace = %p.workspace_id,
            notes = sent_ids.len(),
            "sent review notes to agent"
        );
        Ok(ReviewSendResult {
            session_id: session.id,
            sent_note_ids: sent_ids,
            prompt_preview: prompt,
        })
    }
}

fn git_err(e: git::GitError) -> RpcError {
    RpcError::failed(e.to_string())
}
