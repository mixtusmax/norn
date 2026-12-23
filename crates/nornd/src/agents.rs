//! Agent adapters (design 7): how to launch each CLI, and how to turn what it
//! reports through hooks into a session status.
//!
//! Status reporting, per agent:
//! - Claude Code: hooks passed with `--settings <json>` on its command line,
//!   so they apply only to sessions Norn starts and no user file changes.
//! - Codex: its `notify` program, passed with `-c notify=[...]`. If the user
//!   already has a notify program, `norn hook` runs it afterwards.
//!
//! Each hook runs `norn hook <agent>`, which forwards to `session.hook`.

use std::path::{Path, PathBuf};

use norn_protocol::model::{AgentKind, NoticeKind, SessionStatus};
use serde_json::{Value, json};

use crate::env::BaseEnv;

/// Claude Code hook events Norn listens to.
const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Notification",
    "Stop",
];

/// Env var through which `norn hook codex` learns the user's own notify
/// program (a JSON array of argv), to run it after reporting to Norn.
pub const CODEX_NOTIFY_CHAIN_ENV: &str = "NORN_CODEX_NOTIFY_CHAIN";

pub struct LaunchInput<'a> {
    pub kind: AgentKind,
    pub env: &'a BaseEnv,
    /// Explicit binary from settings (`agents.<kind>.path`), if any.
    pub binary_override: Option<&'a str>,
    /// Shell only: command line to run instead of an interactive shell.
    pub command: Option<&'a str>,
    /// The agent's own session id to resume.
    pub resume_ref: Option<&'a str>,
    /// Absolute path of the `norn` binary, for hooks. `None` disables hooks.
    pub norn_bin: Option<&'a Path>,
}

#[derive(Debug, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Extra environment for this agent only.
    pub env: Vec<(String, String)>,
    /// Whether hooks will report status.
    pub hooks: bool,
}

pub fn binary_name(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Shell => "sh",
        AgentKind::ClaudeCode => "claude",
        AgentKind::Codex => "codex",
    }
}

pub fn locate(kind: AgentKind, env: &BaseEnv, binary_override: Option<&str>) -> Option<PathBuf> {
    match (kind, binary_override) {
        (_, Some(path)) => env.which(path),
        (AgentKind::Shell, None) => Some(env.shell.clone()),
        (k, None) => env.which(binary_name(k)),
    }
}

pub fn launch(input: &LaunchInput<'_>) -> Result<Launch, String> {
    let program = locate(input.kind, input.env, input.binary_override).ok_or_else(|| {
        format!(
            "{} is not installed (could not find `{}` on your PATH)",
            input.kind.display_name(),
            input.binary_override.unwrap_or(binary_name(input.kind))
        )
    })?;
    let mut args = Vec::new();
    let mut env = Vec::new();
    let mut hooks = false;
    match input.kind {
        AgentKind::Shell => {
            args.push("-l".to_owned());
            if let Some(cmd) = input.command {
                args.push("-c".to_owned());
                args.push(cmd.to_owned());
            }
        }
        AgentKind::ClaudeCode => {
            if let Some(norn) = input.norn_bin {
                args.push("--settings".to_owned());
                args.push(claude_hook_settings(norn).to_string());
                hooks = true;
            }
            if let Some(r) = input.resume_ref {
                args.push("--resume".to_owned());
                args.push(r.to_owned());
            }
        }
        AgentKind::Codex => {
            if let Some(norn) = input.norn_bin {
                let notify = [norn.to_string_lossy().into_owned(), "hook".into(), "codex".into()];
                args.push("-c".to_owned());
                args.push(format!("notify={}", toml_string_array(&notify)));
                if let Some(chain) = user_codex_notify(input.env) {
                    env.push((CODEX_NOTIFY_CHAIN_ENV.to_owned(), Value::from(chain).to_string()));
                }
                hooks = true;
            }
            if let Some(r) = input.resume_ref {
                args.push("resume".to_owned());
                args.push(r.to_owned());
            }
        }
    }
    Ok(Launch {
        program,
        args,
        env,
        hooks,
    })
}

/// `--settings` JSON registering `norn hook claude-code` for each event.
fn claude_hook_settings(norn: &Path) -> Value {
    let command = format!("{} hook claude-code", shell_quote(&norn.to_string_lossy()));
    let entry = json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }]);
    let hooks: serde_json::Map<_, _> = CLAUDE_EVENTS.iter().map(|e| ((*e).to_owned(), entry.clone())).collect();
    json!({ "hooks": hooks })
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn toml_string_array(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// The `notify` program from the user's Codex config, if any.
fn user_codex_notify(env: &BaseEnv) -> Option<Vec<Value>> {
    let home = env
        .vars
        .get("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| env.vars.get("HOME").map(|h| Path::new(h).join(".codex")))?;
    let text = std::fs::read_to_string(home.join("config.toml")).ok()?;
    let config: toml::Table = toml::from_str(&text).ok()?;
    let notify = config.get("notify")?.as_array()?;
    let argv: Vec<Value> = notify.iter().filter_map(|v| v.as_str().map(Value::from)).collect();
    (!argv.is_empty()).then_some(argv)
}

/// What a hook event means for the session.
#[derive(Debug, Clone, PartialEq)]
pub struct HookUpdate {
    pub status: SessionStatus,
    pub detail: Option<String>,
    /// The agent's own session id, when the event carries one.
    pub agent_ref: Option<String>,
    pub notice: Option<NoticeKind>,
}

pub fn interpret_hook(kind: AgentKind, payload: &Value) -> Option<HookUpdate> {
    let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_owned);
    let update = |status, detail, notice| HookUpdate {
        status,
        detail,
        agent_ref: None,
        notice,
    };
    match kind {
        AgentKind::ClaudeCode => {
            let event = text("hook_event_name")?;
            let mut u = match event.as_str() {
                "SessionStart" => update(SessionStatus::Idle, None, None),
                "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => update(SessionStatus::Working, None, None),
                "Notification" => {
                    let message = text("message").unwrap_or_default();
                    // The reminder after a minute of silence is not a request.
                    if message.to_lowercase().contains("waiting for your input") {
                        update(SessionStatus::Idle, None, None)
                    } else {
                        let detail = (!message.is_empty()).then_some(message);
                        update(SessionStatus::WaitingInput, detail, Some(NoticeKind::NeedsInput))
                    }
                }
                "Stop" => update(SessionStatus::Idle, None, Some(NoticeKind::Finished)),
                _ => return None,
            };
            u.agent_ref = text("session_id");
            Some(u)
        }
        AgentKind::Codex => {
            let kind = text("type")?;
            let mut u = match kind.as_str() {
                "agent-turn-complete" => update(SessionStatus::Idle, None, Some(NoticeKind::Finished)),
                "approval-requested" => update(
                    SessionStatus::WaitingInput,
                    Some("Codex asks for approval".into()),
                    Some(NoticeKind::NeedsInput),
                ),
                // Other requests for the user (questions, input).
                k if k.contains("question") || k.contains("input") || k.contains("request") => {
                    update(SessionStatus::WaitingInput, None, Some(NoticeKind::NeedsInput))
                }
                _ => return None,
            };
            u.agent_ref = text("thread-id").or_else(|| text("thread_id"));
            Some(u)
        }
        AgentKind::Shell => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env_with(path: &Path, home: &Path) -> BaseEnv {
        let mut vars = BTreeMap::new();
        vars.insert("PATH".into(), path.display().to_string());
        vars.insert("HOME".into(), home.display().to_string());
        BaseEnv {
            vars,
            shell: "/bin/bash".into(),
        }
    }

    fn fake_bin(dir: &Path, name: &str) {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn claude_launch_has_hooks_and_resume() {
        let tmp = tempfile::tempdir().unwrap();
        fake_bin(tmp.path(), "claude");
        let env = env_with(tmp.path(), tmp.path());
        let l = launch(&LaunchInput {
            kind: AgentKind::ClaudeCode,
            env: &env,
            binary_override: None,
            command: None,
            resume_ref: Some("abc-123"),
            norn_bin: Some(Path::new("/opt/it's/norn")),
        })
        .unwrap();
        assert_eq!(l.program, tmp.path().join("claude"));
        assert_eq!(l.args[0], "--settings");
        let settings: Value = serde_json::from_str(&l.args[1]).unwrap();
        let cmd = settings["hooks"]["Notification"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(cmd, r"'/opt/it'\''s/norn' hook claude-code");
        assert_eq!(&l.args[2..], ["--resume", "abc-123"]);
        assert!(l.hooks);
    }

    #[test]
    fn codex_launch_chains_user_notify() {
        let tmp = tempfile::tempdir().unwrap();
        fake_bin(tmp.path(), "codex");
        std::fs::create_dir(tmp.path().join(".codex")).unwrap();
        std::fs::write(
            tmp.path().join(".codex/config.toml"),
            "notify = [\"notify-send\", \"Codex\"]\n",
        )
        .unwrap();
        let env = env_with(tmp.path(), tmp.path());
        let l = launch(&LaunchInput {
            kind: AgentKind::Codex,
            env: &env,
            binary_override: None,
            command: None,
            resume_ref: Some("t-1"),
            norn_bin: Some(Path::new("/usr/bin/norn")),
        })
        .unwrap();
        assert_eq!(
            l.args,
            ["-c", r#"notify=["/usr/bin/norn", "hook", "codex"]"#, "resume", "t-1"]
        );
        assert_eq!(
            l.env,
            [(
                CODEX_NOTIFY_CHAIN_ENV.to_owned(),
                r#"["notify-send","Codex"]"#.to_owned()
            )]
        );
    }

    #[test]
    fn missing_agent_is_a_clear_error() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with(tmp.path(), tmp.path());
        let err = launch(&LaunchInput {
            kind: AgentKind::Codex,
            env: &env,
            binary_override: None,
            command: None,
            resume_ref: None,
            norn_bin: None,
        })
        .unwrap_err();
        assert!(err.contains("Codex is not installed"), "{err}");
    }

    #[test]
    fn shell_runs_command() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with(tmp.path(), tmp.path());
        let l = launch(&LaunchInput {
            kind: AgentKind::Shell,
            env: &env,
            binary_override: None,
            command: Some("sh .norn/setup.sh"),
            resume_ref: None,
            norn_bin: None,
        })
        .unwrap();
        assert_eq!(l.program, PathBuf::from("/bin/bash"));
        assert_eq!(l.args, ["-l", "-c", "sh .norn/setup.sh"]);
    }

    #[test]
    fn claude_hook_mapping() {
        let h = |v: Value| interpret_hook(AgentKind::ClaudeCode, &v).unwrap();
        let start = h(json!({"hook_event_name": "SessionStart", "session_id": "s1"}));
        assert_eq!(
            (start.status, start.agent_ref.as_deref()),
            (SessionStatus::Idle, Some("s1"))
        );
        assert_eq!(
            h(json!({"hook_event_name": "PreToolUse"})).status,
            SessionStatus::Working
        );
        let ask = h(json!({"hook_event_name": "Notification", "message": "Claude needs your permission to use Bash"}));
        assert_eq!(ask.status, SessionStatus::WaitingInput);
        assert_eq!(ask.notice, Some(NoticeKind::NeedsInput));
        assert_eq!(ask.detail.as_deref(), Some("Claude needs your permission to use Bash"));
        let idle = h(json!({"hook_event_name": "Notification", "message": "Claude is waiting for your input"}));
        assert_eq!((idle.status, idle.notice), (SessionStatus::Idle, None));
        assert_eq!(h(json!({"hook_event_name": "Stop"})).notice, Some(NoticeKind::Finished));
        assert!(interpret_hook(AgentKind::ClaudeCode, &json!({"hook_event_name": "PreCompact"})).is_none());
    }

    #[test]
    fn codex_notify_mapping() {
        let done = interpret_hook(
            AgentKind::Codex,
            &json!({"type": "agent-turn-complete", "thread-id": "t9"}),
        )
        .unwrap();
        assert_eq!(
            (done.status, done.agent_ref.as_deref()),
            (SessionStatus::Idle, Some("t9"))
        );
        let ask = interpret_hook(AgentKind::Codex, &json!({"type": "approval-requested"})).unwrap();
        assert_eq!(ask.status, SessionStatus::WaitingInput);
        assert!(interpret_hook(AgentKind::Codex, &json!({"type": "something-else"})).is_none());
    }
}
