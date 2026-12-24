//! Domain entities and RPC parameter/result types for M3: Git status/diff,
//! line-level review notes, sending feedback to agents, commit drafts, push
//! and PR creation. See `docs/modules/review.md`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Method names added in M3.
pub mod methods {
    pub const GIT_STATUS: &str = "git.status";
    pub const GIT_DIFF: &str = "git.diff";
    pub const GIT_LOG: &str = "git.log";
    pub const GIT_STAGE: &str = "git.stage";
    pub const GIT_UNSTAGE: &str = "git.unstage";
    pub const GIT_COMMIT_DRAFT: &str = "git.commitDraft";
    pub const GIT_COMMIT: &str = "git.commit";
    pub const GIT_PUSH: &str = "git.push";
    pub const GIT_PR_DRAFT: &str = "git.prDraft";
    pub const GIT_PR_CREATE: &str = "git.prCreate";

    pub const REVIEW_LIST: &str = "review.list";
    pub const REVIEW_ADD: &str = "review.add";
    pub const REVIEW_UPDATE: &str = "review.update";
    pub const REVIEW_DELETE: &str = "review.delete";
    pub const REVIEW_SEND_TO_AGENT: &str = "review.sendToAgent";
}

/// Event topics added in M3.
pub mod topics {
    /// Payload: `{ "workspaceId": "..." }`.
    pub const GIT_STATUS: &str = "git.status";
    /// Payload: full [`ReviewNote`].
    pub const REVIEW_CHANGED: &str = "review.changed";
    /// Payload: `{ "id": "...", "workspaceId": "..." }`.
    pub const REVIEW_REMOVED: &str = "review.removed";
}

// ------------------------------------------------------------------ enums

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum DiffScope {
    /// Working tree vs merge-base with the workspace's base branch (default).
    #[default]
    Base,
    /// Unstaged working tree changes vs index (includes untracked files).
    Unstaged,
    /// Staged index changes vs HEAD.
    Staged,
    /// Diff of a single commit (`commit` parameter required).
    Commit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum FileChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum DiffLineKind {
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum ReviewNoteState {
    Open,
    Sent,
    Resolved,
    /// The anchored code lines were deleted or heavily rewritten and could not
    /// be relocated automatically.
    Stale,
}

impl ReviewNoteState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Sent => "sent",
            Self::Resolved => "resolved",
            Self::Stale => "stale",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "sent" => Some(Self::Sent),
            "resolved" => Some(Self::Resolved),
            "stale" => Some(Self::Stale),
            _ => None,
        }
    }
}

// --------------------------------------------------------------- entities

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitFileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: FileChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitStatus {
    pub workspace_id: String,
    pub is_git: bool,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<GitFileChange>,
    pub unstaged: Vec<GitFileChange>,
    pub untracked: Vec<GitFileChange>,
    pub conflicted: Vec<GitFileChange>,
    pub dirty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileChangeKind,
    pub binary: bool,
    pub additions: u32,
    pub deletions: u32,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitDiffResult {
    pub workspace_id: String,
    pub scope: DiffScope,
    pub base_ref: Option<String>,
    pub commit: Option<String>,
    pub files: Vec<DiffFile>,
    pub total_additions: u32,
    pub total_deletions: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitCommitInfo {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
    pub author: String,
    #[ts(type = "number")]
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct CommitDraftResult {
    pub message: String,
    /// `"model"` when generated by a configured provider, else `"heuristic"`.
    pub generated_by: String,
    pub provider_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitCommitResult {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitPushResult {
    pub remote: String,
    pub branch: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct PrDraftResult {
    pub title: String,
    pub body: String,
    pub base_branch: String,
    pub head_branch: String,
    pub gh_installed: bool,
    pub generated_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct PrCreateResult {
    pub url: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewNote {
    pub id: String,
    pub workspace_id: String,
    pub path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub anchor_hash: String,
    pub anchor_text: String,
    pub body: String,
    pub state: ReviewNoteState,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    #[ts(type = "number")]
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewSendResult {
    pub session_id: String,
    pub sent_note_ids: Vec<String>,
    pub prompt_preview: String,
}

// ----------------------------------------------------------------- params

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct WorkspaceIdParams {
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitDiffParams {
    pub workspace_id: String,
    #[serde(default)]
    pub scope: DiffScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitLogParams {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitStageParams {
    pub workspace_id: String,
    /// Specific relative paths; empty means stage/unstage all changes.
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitCommitDraftParams {
    pub workspace_id: String,
    /// When true, include unstaged/untracked changes if nothing is staged.
    #[serde(default = "default_true")]
    pub include_unstaged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitCommitParams {
    pub workspace_id: String,
    pub message: String,
    #[serde(default)]
    pub stage_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitPushParams {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remote: Option<String>,
    #[serde(default = "default_true")]
    pub set_upstream: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitPrDraftParams {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct GitPrCreateParams {
    pub workspace_id: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewListParams {
    pub workspace_id: String,
    #[serde(default)]
    pub include_resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewAddParams {
    pub workspace_id: String,
    pub path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewUpdateParams {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub state: Option<ReviewNoteState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ReviewSendParams {
    pub workspace_id: String,
    pub session_id: String,
    /// Selected note IDs. Empty sends all currently `open` notes in the workspace.
    #[serde(default)]
    pub note_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub extra_prompt: Option<String>,
}

fn default_true() -> bool {
    true
}
