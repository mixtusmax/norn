//! Domain entities and the parameters of the M1 methods (projects,
//! workspaces, sessions, terminals). See `docs/design.md` sections 3, 6-8.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// Method names added in M1.
pub mod methods {
    pub const AGENT_LIST: &str = "agent.list";

    pub const PROJECT_LIST: &str = "project.list";
    pub const PROJECT_ADD: &str = "project.add";
    pub const PROJECT_REMOVE: &str = "project.remove";

    pub const WORKSPACE_LIST: &str = "workspace.list";
    pub const WORKSPACE_CREATE: &str = "workspace.create";
    pub const WORKSPACE_ARCHIVE: &str = "workspace.archive";
    pub const WORKSPACE_DELETE: &str = "workspace.delete";

    pub const SESSION_LIST: &str = "session.list";
    pub const SESSION_START: &str = "session.start";
    pub const SESSION_STOP: &str = "session.stop";
    pub const SESSION_RENAME: &str = "session.rename";
    pub const SESSION_REMOVE: &str = "session.remove";
    /// Called by `norn hook` from inside an agent process.
    pub const SESSION_HOOK: &str = "session.hook";

    pub const TERMINAL_ATTACH: &str = "terminal.attach";
    pub const TERMINAL_DETACH: &str = "terminal.detach";
    pub const TERMINAL_RESIZE: &str = "terminal.resize";
}

/// Event topics added in M1. Payloads: the full entity for `*.changed`,
/// `{ "id": ... }` for `*.removed`, [`Notice`] for `notify`.
pub mod topics {
    pub const PROJECT_CHANGED: &str = "project.changed";
    pub const PROJECT_REMOVED: &str = "project.removed";
    pub const WORKSPACE_CHANGED: &str = "workspace.changed";
    pub const WORKSPACE_REMOVED: &str = "workspace.removed";
    pub const SESSION_CHANGED: &str = "session.changed";
    pub const SESSION_REMOVED: &str = "session.removed";
    pub const NOTIFY: &str = "notify";
}

/// Environment variables Norn sets in every process it starts in a terminal.
pub mod env {
    pub const SESSION_ID: &str = "NORN_SESSION_ID";
    pub const WORKSPACE_ID: &str = "NORN_WORKSPACE_ID";
    /// Socket of the daemon that owns the session.
    pub const SOCKET: &str = "NORN_SOCKET";
    /// Token file for that socket.
    pub const TOKEN_FILE: &str = "NORN_TOKEN_FILE";
}

// ---------------------------------------------------------------- entities

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub is_git: bool,
    /// Branch new worktrees start from by default.
    pub default_branch: Option<String>,
    #[ts(type = "number")]
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum WorkspaceKind {
    /// The project directory itself.
    Main,
    /// A git worktree Norn created.
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum WorkspaceState {
    Active,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Workspace {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub path: String,
    pub kind: WorkspaceKind,
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub state: WorkspaceState,
    #[ts(type = "number")]
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "protocol/")]
pub enum AgentKind {
    Shell,
    ClaudeCode,
    Codex,
}

impl AgentKind {
    pub const ALL: [AgentKind; 3] = [AgentKind::Shell, AgentKind::ClaudeCode, AgentKind::Codex];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum SessionStatus {
    /// Process started, agent not ready yet.
    Starting,
    /// The agent is doing something.
    Working,
    /// The agent needs the user: a permission prompt or a question.
    WaitingInput,
    /// The agent finished its turn, or the shell is at a prompt.
    Idle,
    /// The process is gone.
    Exited,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Working => "working",
            Self::WaitingInput => "waiting_input",
            Self::Idle => "idle",
            Self::Exited => "exited",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Starting,
            Self::Working,
            Self::WaitingInput,
            Self::Idle,
            Self::Exited,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

/// How a status was learned. `Heuristic` statuses are guesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum StatusSource {
    Hook,
    Process,
    Heuristic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Session {
    pub id: String,
    pub workspace_id: String,
    pub agent: AgentKind,
    pub title: String,
    pub status: SessionStatus,
    pub status_source: StatusSource,
    /// Extra text for the status, e.g. what a permission prompt asks.
    pub status_detail: Option<String>,
    /// Terminal showing this session; `None` once the daemon restarted.
    #[ts(type = "number | null")]
    pub terminal_id: Option<u64>,
    /// The agent CLI's own session id, used to resume it.
    pub agent_session_ref: Option<String>,
    /// Optional per-session profile override (does not alter global CLI configs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_id: Option<String>,
    pub exit_code: Option<i32>,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    #[ts(type = "number | null")]
    pub ended_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct AgentInfo {
    pub kind: AgentKind,
    pub display_name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    /// Whether Norn learns this agent's status from hooks (vs. guessing).
    pub status_hooks: bool,
}

/// A desktop notification request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Notice {
    pub session_id: String,
    pub workspace_id: String,
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum NoticeKind {
    /// The agent is blocked on the user.
    NeedsInput,
    /// The agent finished a turn.
    Finished,
    /// The process exited.
    Exited,
}

// ---------------------------------------------------------------- params

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct IdParams {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProjectAddParams {
    /// Any directory; inside a git repository, the repository root is used.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct WorkspaceListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct WorkspaceCreateParams {
    pub project_id: String,
    pub name: String,
    /// Create a git worktree (default). False works directly in the project
    /// directory, which only makes sense for non-git projects.
    #[serde(default = "default_true")]
    pub worktree: bool,
    /// Branch or commit to start from; the project's default branch if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_ref: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct WorkspaceDeleteParams {
    pub id: String,
    /// Remove the worktree even if it has uncommitted changes.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SessionListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SessionStartParams {
    pub workspace_id: String,
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    /// Shell only: run this command line instead of an interactive shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub command: Option<String>,
    /// Resume the agent conversation of this earlier (ended) Norn session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resume_session_id: Option<String>,
    /// Optional per-session profile override (env/CLI args only; global files stay untouched).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_id: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SessionRenameParams {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SessionHookParams {
    pub session_id: String,
    /// `claude-code` (hook JSON from stdin) or `codex` (notify JSON argument).
    pub agent: AgentKind,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct TerminalAttachParams {
    #[ts(type = "number")]
    pub terminal_id: u64,
    /// The client's size; the terminal is resized to it before the snapshot.
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct TerminalAttachResult {
    #[ts(type = "number")]
    pub terminal_id: u64,
    pub cols: u16,
    pub rows: u16,
    /// The process exited; the screen is final.
    pub exited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct TerminalIdParams {
    #[ts(type = "number")]
    pub terminal_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct TerminalResizeParams {
    #[ts(type = "number")]
    pub terminal_id: u64,
    pub cols: u16,
    pub rows: u16,
}
