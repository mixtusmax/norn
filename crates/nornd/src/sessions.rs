//! Sessions: an agent (or shell) running in a terminal inside a workspace.
//!
//! Status sources, most trusted first (design 7.2): hooks, process exit,
//! heuristics (Enter pressed -> working; quiet for a while -> idle).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use norn_protocol::RpcError;
use norn_protocol::model::{
    self, AgentKind, Notice, NoticeKind, Session, SessionHookParams, SessionStartParams, SessionStatus, StatusSource,
    WorkspaceState, topics,
};
use serde_json::json;

use crate::agents::{self, LaunchInput};
use crate::handlers::{db_error, to_value};
use crate::server::Daemon;
use crate::terminal::SpawnSpec;

/// A heuristic "working" turns back to idle after this much silence.
const HEURISTIC_IDLE_AFTER: Duration = Duration::from_secs(15);
/// An agent still "starting" and silent this long is showing a prompt the
/// user must answer first (folder trust, login, ...); hooks only start after.
const STARTUP_PROMPT_AFTER: Duration = Duration::from_secs(4);

/// Runtime state of sessions whose process this daemon started.
#[derive(Default)]
pub struct LiveSessions {
    map: Mutex<HashMap<String, Live>>,
}

#[derive(Clone, Copy)]
struct Live {
    terminal_id: u64,
    /// The user asked to stop it: do not report the exit as a surprise.
    stopping: bool,
}

impl LiveSessions {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Live>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn terminal_of(&self, session_id: &str) -> Option<u64> {
        self.lock().get(session_id).map(|l| l.terminal_id)
    }

    fn session_of(&self, terminal_id: u64) -> Option<(String, Live)> {
        self.lock()
            .iter()
            .find(|(_, l)| l.terminal_id == terminal_id)
            .map(|(k, l)| (k.clone(), *l))
    }
}

impl Daemon {
    /// Fills in runtime-only fields.
    pub fn view(&self, mut s: Session) -> Session {
        s.terminal_id = self.live.terminal_of(&s.id);
        s
    }

    pub fn publish_session(&self, s: &Session) {
        if let Ok(v) = to_value(self.view(s.clone())) {
            self.bus.publish(topics::SESSION_CHANGED, v);
        }
    }

    fn session_or_err(&self, id: &str) -> Result<Session, RpcError> {
        self.db
            .session(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed(format!("no session {id}")))
    }

    /// True if any session of the workspace still has a running process.
    pub fn workspace_busy(&self, workspace_id: &str) -> Result<bool, RpcError> {
        let sessions = self.db.sessions(Some(workspace_id)).map_err(db_error)?;
        Ok(sessions.iter().any(|s| {
            self.live
                .terminal_of(&s.id)
                .and_then(|t| self.terminals.get(t))
                .is_some_and(|t| !t.exited())
        }))
    }

    pub async fn start_session(&self, p: SessionStartParams) -> Result<Session, RpcError> {
        let ws = self
            .db
            .workspace(&p.workspace_id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such workspace"))?;
        if ws.state != WorkspaceState::Active {
            return Err(RpcError::failed("the workspace is archived"));
        }
        if !Path::new(&ws.path).is_dir() {
            return Err(RpcError::failed(format!("workspace directory {} is missing", ws.path)));
        }
        if p.command.is_some() && p.agent != AgentKind::Shell {
            return Err(RpcError::invalid_params("command is only supported for shell sessions"));
        }
        let resume_ref = match &p.resume_session_id {
            None => None,
            Some(id) => {
                let old = self.session_or_err(id)?;
                if old.agent != p.agent {
                    return Err(RpcError::invalid_params(
                        "resume_session_id belongs to a different agent",
                    ));
                }
                Some(old.agent_session_ref.ok_or_else(|| {
                    RpcError::failed("that session has nothing to resume (the agent never reported its id)")
                })?)
            }
        };

        let base_env = self.base_env().await;
        let override_key = format!("agents.{}.path", p.agent.as_str());
        let binary_override = self.db.setting(&override_key).ok().flatten();
        let mut launch = agents::launch(&LaunchInput {
            kind: p.agent,
            env: base_env,
            binary_override: binary_override.as_ref().and_then(|v| v.as_str()),
            command: p.command.as_deref(),
            resume_ref: resume_ref.as_deref(),
            norn_bin: self.norn_bin.as_deref(),
        })
        .map_err(RpcError::failed)?;

        let session_ov = self.resolve_session_override(p.profile_id.as_deref(), p.agent).await?;
        if let Some(ref ov) = session_ov {
            if p.agent == AgentKind::Codex {
                // Codex `-c` overrides must appear before `resume <id>`.
                let mut combined = ov.extra_args.clone();
                combined.extend(launch.args);
                launch.args = combined;
            } else {
                launch.args.extend(ov.extra_args.clone());
            }
        }

        let existing = self.db.sessions(Some(&ws.id)).map_err(db_error)?;
        let title = p.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| {
            let base = p.agent.display_name();
            let same = existing.iter().filter(|s| s.agent == p.agent).count();
            if same == 0 {
                base.to_owned()
            } else {
                format!("{base} {}", same + 1)
            }
        });
        let mut session = Session {
            id: norn_core::store::new_id(),
            workspace_id: ws.id.clone(),
            agent: p.agent,
            title,
            // Only Claude Code reports when it is ready (SessionStart hook);
            // Codex's notify starts with the first finished turn.
            status: if launch.hooks && p.agent == AgentKind::ClaudeCode {
                SessionStatus::Starting
            } else {
                SessionStatus::Idle
            },
            status_source: StatusSource::Process,
            status_detail: None,
            terminal_id: None,
            agent_session_ref: resume_ref.clone(),
            profile_id: p.profile_id.clone(),
            exit_code: None,
            created_at_ms: norn_core::now_ms(),
            ended_at_ms: None,
        };

        let mut env: Vec<(String, String)> = base_env.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        env.extend([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "norn".to_owned()),
            (model::env::SESSION_ID.to_owned(), session.id.clone()),
            (model::env::WORKSPACE_ID.to_owned(), ws.id.clone()),
            (model::env::SOCKET.to_owned(), self.paths.socket().display().to_string()),
            (
                model::env::TOKEN_FILE.to_owned(),
                self.paths.token_file().display().to_string(),
            ),
        ]);
        env.extend(launch.env);
        if let Some(ov) = session_ov {
            env.retain(|(k, _)| !ov.remove_env.contains(k));
            let extra_keys: Vec<String> = ov.extra_env.iter().map(|(k, _)| k.clone()).collect();
            env.retain(|(k, _)| !extra_keys.contains(k));
            env.extend(ov.extra_env);
        }
        env.retain(|(k, _)| k != "TERM_PROGRAM_VERSION");

        self.db.insert_session(&session).map_err(db_error)?;
        let spawned = self.terminals.spawn(SpawnSpec {
            program: launch.program,
            args: launch.args,
            cwd: ws.path.clone().into(),
            env,
            cols: p.cols,
            rows: p.rows,
        });
        let terminal = match spawned {
            Ok(t) => t,
            Err(e) => {
                let _ = self.db.delete_session(&session.id);
                return Err(RpcError::failed(format!(
                    "could not start {}: {e}",
                    p.agent.display_name()
                )));
            }
        };
        self.live.lock().insert(
            session.id.clone(),
            Live {
                terminal_id: terminal.id,
                stopping: false,
            },
        );
        session.terminal_id = Some(terminal.id);
        tracing::info!(session = %session.id, agent = p.agent.as_str(), workspace = %ws.id, "session started");
        self.publish_session(&session);
        Ok(self.view(session))
    }

    pub fn stop_session(&self, id: &str) -> Result<(), RpcError> {
        let terminal_id = {
            let mut live = self.live.lock();
            let entry = live
                .get_mut(id)
                .ok_or_else(|| RpcError::failed("session is not running"))?;
            entry.stopping = true;
            entry.terminal_id
        };
        if let Some(t) = self.terminals.get(terminal_id) {
            t.kill();
        }
        Ok(())
    }

    pub fn remove_session(&self, id: &str) -> Result<(), RpcError> {
        if let Some(t) = self.live.terminal_of(id).and_then(|t| self.terminals.get(t))
            && !t.exited()
        {
            return Err(RpcError::failed("stop the session before removing it"));
        }
        self.forget_session(id);
        self.db.delete_session(id).map_err(db_error)?;
        self.bus.publish(topics::SESSION_REMOVED, json!({ "id": id }));
        Ok(())
    }

    /// Drops the terminal and runtime state of a session (killing it if needed).
    pub fn forget_session(&self, id: &str) {
        if let Some(live) = self.live.lock().remove(id) {
            self.terminals.remove(live.terminal_id);
        }
    }

    pub fn on_terminal_exit(&self, terminal_id: u64, code: Option<i32>) {
        if self.on_login_terminal_exit(terminal_id) {
            return;
        }
        let Some((id, live)) = self.live.session_of(terminal_id) else {
            return;
        };
        let Ok(Some(mut s)) = self.db.session(&id) else { return };
        s.status = SessionStatus::Exited;
        s.status_source = StatusSource::Process;
        s.status_detail = None;
        s.exit_code = code;
        s.ended_at_ms = Some(norn_core::now_ms());
        if let Err(e) = self.db.update_session(&s) {
            tracing::error!(error = %e, "saving exited session");
        }
        tracing::info!(session = %id, ?code, "session exited");
        self.publish_session(&s);
        if !live.stopping && s.agent != AgentKind::Shell {
            let body = match code {
                Some(0) | None => "Exited".to_owned(),
                Some(c) => format!("Exited with code {c}"),
            };
            self.notify(&s, NoticeKind::Exited, body);
        }
    }

    pub fn apply_hook(&self, p: SessionHookParams) -> Result<(), RpcError> {
        let mut s = self.session_or_err(&p.session_id)?;
        if s.status == SessionStatus::Exited {
            return Ok(());
        }
        let Some(update) = agents::interpret_hook(p.agent, &p.payload) else {
            return Ok(());
        };
        let changed = s.status != update.status || s.status_detail != update.detail;
        if let Some(r) = update.agent_ref {
            s.agent_session_ref = Some(r);
        }
        s.status = update.status;
        s.status_source = StatusSource::Hook;
        s.status_detail = update.detail.clone();
        self.db.update_session(&s).map_err(db_error)?;
        if changed {
            self.publish_session(&s);
            if let Some(kind) = update.notice {
                let body = update.detail.unwrap_or_else(|| match kind {
                    NoticeKind::NeedsInput => "Needs your input".to_owned(),
                    NoticeKind::Finished => "Finished".to_owned(),
                    NoticeKind::Exited => "Exited".to_owned(),
                });
                self.notify(&s, kind, body);
            }
        }
        Ok(())
    }

    /// User typed into a session's terminal. Enter on an idle or waiting
    /// agent means it is about to work; hooks correct this if wrong.
    pub fn on_terminal_input(&self, terminal_id: u64, data: &[u8]) {
        if !data.contains(&b'\r') {
            return;
        }
        let Some((id, _)) = self.live.session_of(terminal_id) else {
            return;
        };
        let Ok(Some(mut s)) = self.db.session(&id) else { return };
        if s.agent == AgentKind::Shell
            || !matches!(
                s.status,
                SessionStatus::Idle | SessionStatus::WaitingInput | SessionStatus::Starting
            )
        {
            return;
        }
        s.status = SessionStatus::Working;
        s.status_source = StatusSource::Heuristic;
        s.status_detail = None;
        if self.db.update_session(&s).is_ok() {
            self.publish_session(&s);
        }
    }

    /// Periodic: heuristic "working" sessions that went quiet are idle, and
    /// agents silent during startup wait for the user.
    pub fn decay_heuristics(&self) {
        let ids: Vec<(String, u64)> = self
            .live
            .lock()
            .iter()
            .map(|(k, l)| (k.clone(), l.terminal_id))
            .collect();
        for (id, terminal_id) in ids {
            let Some(t) = self.terminals.get(terminal_id) else {
                continue;
            };
            let quiet = t.idle_for();
            if quiet < STARTUP_PROMPT_AFTER || t.exited() {
                continue;
            }
            let Ok(Some(mut s)) = self.db.session(&id) else {
                continue;
            };
            if s.status == SessionStatus::Starting {
                s.status = SessionStatus::WaitingInput;
                s.status_source = StatusSource::Heuristic;
                s.status_detail = Some("Waiting for you in the terminal".to_owned());
                if self.db.update_session(&s).is_ok() {
                    self.publish_session(&s);
                    self.notify(&s, NoticeKind::NeedsInput, "Waiting for you in the terminal".to_owned());
                }
            } else if quiet >= HEURISTIC_IDLE_AFTER
                && s.status == SessionStatus::Working
                && s.status_source == StatusSource::Heuristic
            {
                s.status = SessionStatus::Idle;
                if self.db.update_session(&s).is_ok() {
                    self.publish_session(&s);
                }
            }
        }
    }

    fn notify(&self, s: &Session, kind: NoticeKind, body: String) {
        let ws_name = self
            .db
            .workspace(&s.workspace_id)
            .ok()
            .flatten()
            .map(|w| w.name)
            .unwrap_or_default();
        let notice = Notice {
            session_id: s.id.clone(),
            workspace_id: s.workspace_id.clone(),
            kind,
            title: if ws_name.is_empty() {
                s.title.clone()
            } else {
                format!("{} · {}", s.title, ws_name)
            },
            body,
        };
        if let Ok(v) = to_value(notice) {
            self.bus.publish(topics::NOTIFY, v);
        }
    }
}
