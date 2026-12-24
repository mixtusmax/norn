//! M1 end-to-end: projects, worktrees, sessions, terminals and hooks against
//! the real nornd binary.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use norn_client::{Client, EventStream, TerminalStream, ensure_daemon};
use norn_protocol::api::{Event, SettingsSetParams, SubscribeParams, SubscribeResult, methods as base};
use norn_protocol::model::{
    AgentKind, IdParams, Notice, NoticeKind, Project, ProjectAddParams, Session, SessionHookParams, SessionListParams,
    SessionStartParams, SessionStatus, StatusSource, Workspace, WorkspaceCreateParams, WorkspaceDeleteParams,
    WorkspaceKind, WorkspaceListParams, methods,
};
use norn_protocol::paths::NornPaths;
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_nornd");

struct KillOnDrop(u32);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.0.to_string()).status();
    }
}

async fn start(paths: &NornPaths) -> (Client, EventStream, KillOnDrop) {
    ensure_daemon(paths, Some(Path::new(BIN))).await.expect("daemon starts");
    let (client, mut events) = Client::connect(paths, "test", "0").await.expect("connects");
    let _: SubscribeResult = client
        .call(
            base::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec!["*".into()],
                since_seq: None,
            },
        )
        .await
        .unwrap();
    // Drop anything already queued.
    while events.try_recv().is_ok() {}
    let pid = client.hello().pid;
    (client, events, KillOnDrop(pid))
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repo with one commit, including a setup script.
fn make_repo(root: &Path) -> PathBuf {
    let repo = root.join("demo");
    std::fs::create_dir_all(repo.join(".norn")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@example.invalid"]);
    git(&repo, &["config", "user.name", "T"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "demo\n").unwrap();
    std::fs::write(repo.join(".norn/setup.sh"), "echo setup-ran-in-$(basename \"$PWD\")\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

/// Waits for an event matching `pred`, failing after 10 seconds.
async fn wait_event(events: &mut EventStream, what: &str, pred: impl Fn(&Event) -> bool) -> Event {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(e)) if pred(&e) => return e,
            Ok(Some(_)) => {}
            Ok(None) => panic!("event stream closed waiting for {what}"),
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

fn session_of(e: &Event) -> Option<Session> {
    (e.topic == "session.changed").then(|| serde_json::from_value(e.data.clone()).unwrap())
}

/// Reads terminal output until it contains `needle`; returns all of it.
async fn read_until(stream: &mut TerminalStream, needle: &str) -> String {
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::time::timeout_at(deadline, stream.recv()).await {
            Ok(Some(data)) => {
                seen.extend_from_slice(&data);
                if String::from_utf8_lossy(&seen).contains(needle) {
                    return String::from_utf8_lossy(&seen).into_owned();
                }
            }
            Ok(None) => panic!("terminal stream ended before {needle:?}"),
            Err(_) => panic!(
                "timed out waiting for {needle:?}; got {:?}",
                String::from_utf8_lossy(&seen)
            ),
        }
    }
}

#[tokio::test]
async fn projects_worktrees_sessions_and_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = make_repo(tmp.path());
    let paths = NornPaths::under(&tmp.path().join("norn"));
    let (client, mut events, _guard) = start(&paths).await;

    // A project from a subdirectory resolves to the repository root.
    let project: Project = client
        .call(
            methods::PROJECT_ADD,
            ProjectAddParams {
                path: repo.join(".norn").display().to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(Path::new(&project.root_path), repo.canonicalize().unwrap());
    assert!(project.is_git);
    assert_eq!(project.default_branch.as_deref(), Some("main"));
    let again: Project = client
        .call(
            methods::PROJECT_ADD,
            ProjectAddParams {
                path: repo.display().to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(again.id, project.id, "adding twice is idempotent");

    let workspaces: Vec<Workspace> = client
        .call(
            methods::WORKSPACE_LIST,
            WorkspaceListParams {
                project_id: Some(project.id.clone()),
                include_archived: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(workspaces.len(), 1);
    assert_eq!(workspaces[0].kind, WorkspaceKind::Main);

    // A worktree, which runs the setup script in a "Setup" session.
    let ws: Workspace = client
        .call(
            methods::WORKSPACE_CREATE,
            WorkspaceCreateParams {
                project_id: project.id.clone(),
                name: "Fix Login".into(),
                worktree: true,
                base_ref: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(ws.branch.as_deref(), Some("norn/fix-login"));
    assert!(Path::new(&ws.path).join("README.md").exists());
    let setup = wait_event(&mut events, "setup session exits", |e| {
        session_of(e).is_some_and(|s| s.title == "Setup" && s.status == SessionStatus::Exited)
    })
    .await;
    let setup = session_of(&setup).unwrap();
    assert_eq!(setup.exit_code, Some(0));
    let (_, mut out) = client
        .attach_terminal(setup.terminal_id.unwrap(), 100, 30)
        .await
        .unwrap();
    read_until(&mut out, "setup-ran-in-fix-login").await;

    // A second workspace with the same name gets a free name.
    let ws2: Workspace = client
        .call(
            methods::WORKSPACE_CREATE,
            WorkspaceCreateParams {
                project_id: project.id.clone(),
                name: "Fix Login".into(),
                worktree: true,
                base_ref: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(ws2.branch.as_deref(), Some("norn/fix-login-2"));

    // A shell: type into it, detach, and get the screen back on re-attach.
    let shell: Session = client
        .call(
            methods::SESSION_START,
            SessionStartParams {
                workspace_id: ws.id.clone(),
                agent: AgentKind::Shell,
                title: None,
                command: None,
                resume_session_id: None,
                profile_id: None,
                cols: 80,
                rows: 24,
            },
        )
        .await
        .unwrap();
    let tid = shell.terminal_id.unwrap();
    let (info, mut out) = client.attach_terminal(tid, 100, 30).await.unwrap();
    assert_eq!((info.cols, info.rows, info.exited), (100, 30, false));
    client
        .write_terminal(tid, &b"echo norn-$((6*7)) $NORN_SESSION_ID\r"[..])
        .await
        .unwrap();
    read_until(&mut out, &format!("norn-42 {}", shell.id)).await;
    client.detach_terminal(tid).await.unwrap();
    let (_, mut out) = client.attach_terminal(tid, 100, 30).await.unwrap();
    let snapshot = read_until(&mut out, "norn-42").await;
    assert!(snapshot.starts_with("\x1bc"), "re-attach starts with a full snapshot");

    // A fake Claude Code that just waits; status comes from hook calls.
    let fake = tmp.path().join("fake-claude");
    std::fs::write(&fake, "#!/bin/sh\nexec sleep 60\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _: Value = client
        .call(
            base::SETTINGS_SET,
            SettingsSetParams {
                key: "agents.claude-code.path".into(),
                value: json!(fake.display().to_string()),
            },
        )
        .await
        .unwrap();
    let claude: Session = client
        .call(
            methods::SESSION_START,
            SessionStartParams {
                workspace_id: ws.id.clone(),
                agent: AgentKind::ClaudeCode,
                title: None,
                command: None,
                resume_session_id: None,
                profile_id: None,
                cols: 80,
                rows: 24,
            },
        )
        .await
        .unwrap();
    assert_eq!(claude.title, "Claude Code");
    let hook = |payload: Value| SessionHookParams {
        session_id: claude.id.clone(),
        agent: AgentKind::ClaudeCode,
        payload,
    };
    let _: Value = client
        .call(
            methods::SESSION_HOOK,
            hook(json!({"hook_event_name": "SessionStart", "session_id": "cc-1"})),
        )
        .await
        .unwrap();
    let _: Value = client
        .call(
            methods::SESSION_HOOK,
            hook(json!({"hook_event_name": "Notification", "message": "Claude needs your permission to use Bash"})),
        )
        .await
        .unwrap();
    let waiting = wait_event(&mut events, "waiting_input", |e| {
        session_of(e).is_some_and(|s| s.id == claude.id && s.status == SessionStatus::WaitingInput)
    })
    .await;
    let waiting = session_of(&waiting).unwrap();
    assert_eq!(waiting.status_source, StatusSource::Hook);
    assert_eq!(waiting.agent_session_ref.as_deref(), Some("cc-1"));
    let notice = wait_event(&mut events, "notify", |e| e.topic == "notify").await;
    let notice: Notice = serde_json::from_value(notice.data).unwrap();
    assert_eq!(notice.kind, NoticeKind::NeedsInput);
    assert_eq!(notice.body, "Claude needs your permission to use Bash");
    assert_eq!(notice.title, "Claude Code · Fix Login");

    // Workspaces with running sessions cannot be deleted.
    let err = client
        .call::<Value>(
            methods::WORKSPACE_DELETE,
            WorkspaceDeleteParams {
                id: ws.id.clone(),
                force: true,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("stop the running sessions"), "{err}");

    for s in [&shell, &claude] {
        let _: Value = client
            .call(methods::SESSION_STOP, IdParams { id: s.id.clone() })
            .await
            .unwrap();
        wait_event(&mut events, "session exits", |e| {
            session_of(e).is_some_and(|x| x.id == s.id && x.status == SessionStatus::Exited)
        })
        .await;
    }

    // Uncommitted changes need force.
    std::fs::write(Path::new(&ws.path).join("wip.txt"), "x").unwrap();
    let err = client
        .call::<Value>(
            methods::WORKSPACE_DELETE,
            WorkspaceDeleteParams {
                id: ws.id.clone(),
                force: false,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("uncommitted"), "{err}");
    let _: Value = client
        .call(
            methods::WORKSPACE_DELETE,
            WorkspaceDeleteParams {
                id: ws.id.clone(),
                force: true,
            },
        )
        .await
        .unwrap();
    assert!(!Path::new(&ws.path).exists());
    let left: Vec<Session> = client
        .call(
            methods::SESSION_LIST,
            SessionListParams {
                workspace_id: Some(ws.id.clone()),
            },
        )
        .await
        .unwrap();
    assert!(left.is_empty());

    // Sessions running when the daemon stops are history after a restart.
    let survivor: Session = client
        .call(
            methods::SESSION_START,
            SessionStartParams {
                workspace_id: ws2.id.clone(),
                agent: AgentKind::Shell,
                title: Some("long".into()),
                command: Some("sleep 60".into()),
                resume_session_id: None,
                profile_id: None,
                cols: 80,
                rows: 24,
            },
        )
        .await
        .unwrap();
    let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), client.closed())
        .await
        .unwrap();
    let (client, _events, _guard2) = start(&paths).await;
    let all: Vec<Session> = client
        .call(methods::SESSION_LIST, SessionListParams::default())
        .await
        .unwrap();
    let s = all.iter().find(|s| s.id == survivor.id).unwrap();
    assert_eq!(s.status, SessionStatus::Exited);
    assert_eq!(s.terminal_id, None);
    let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}
