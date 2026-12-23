//! `norn hook <agent>`: called by an agent CLI from inside a Norn session to
//! report what it is doing. Must be fast, silent and never fail: anything on
//! stdout could be fed back to the agent, and a failing hook could block it.

use std::io::Read;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use norn_client::Client;
use norn_protocol::model::{AgentKind, SessionHookParams, env, methods};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_STDIN: u64 = 1024 * 1024;
/// Must match `nornd::agents::CODEX_NOTIFY_CHAIN_ENV`.
const CODEX_NOTIFY_CHAIN_ENV: &str = "NORN_CODEX_NOTIFY_CHAIN";

pub async fn run(agent: &str, arg: Option<String>) -> ExitCode {
    let Some(kind) = AgentKind::parse(agent) else {
        return ExitCode::SUCCESS;
    };
    let payload = match kind {
        // Claude Code passes the event as JSON on stdin.
        AgentKind::ClaudeCode => {
            let mut input = String::new();
            let _ = std::io::stdin().take(MAX_STDIN).read_to_string(&mut input);
            serde_json::from_str::<Value>(&input).ok()
        }
        // Codex passes it as the last argument.
        AgentKind::Codex => arg.as_deref().and_then(|a| serde_json::from_str(a).ok()),
        AgentKind::Shell => None,
    };

    if kind == AgentKind::Codex {
        chain_user_notify(arg.as_deref());
    }
    if let (Some(payload), Some(session_id)) = (payload, std::env::var(env::SESSION_ID).ok()) {
        let _ = tokio::time::timeout(TIMEOUT, report(kind, session_id, payload)).await;
    }
    ExitCode::SUCCESS
}

async fn report(agent: AgentKind, session_id: String, payload: Value) {
    let (Some(socket), Some(token)) = (std::env::var_os(env::SOCKET), std::env::var_os(env::TOKEN_FILE)) else {
        return;
    };
    let Ok((client, _)) = Client::connect_to(
        &PathBuf::from(socket),
        &PathBuf::from(token),
        "hook",
        env!("CARGO_PKG_VERSION"),
    )
    .await
    else {
        return;
    };
    let _ = client
        .call::<Value>(
            methods::SESSION_HOOK,
            SessionHookParams {
                session_id,
                agent,
                payload,
            },
        )
        .await;
}

/// Runs the user's own Codex notify program, which Norn's replaced.
fn chain_user_notify(arg: Option<&str>) {
    let Ok(chain) = std::env::var(CODEX_NOTIFY_CHAIN_ENV) else {
        return;
    };
    let Ok(argv) = serde_json::from_str::<Vec<String>>(&chain) else {
        return;
    };
    let Some((program, rest)) = argv.split_first() else {
        return;
    };
    let mut cmd = std::process::Command::new(program);
    cmd.args(rest);
    if let Some(a) = arg {
        cmd.arg(a);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
