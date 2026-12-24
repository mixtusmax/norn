//! M3 end-to-end acceptance test:
//! Agent edits code -> git status & diff -> line-level review note & anchor
//! relocation -> send note to running agent session -> agent modifies code ->
//! model-assisted commit draft -> commit -> push -> PR draft & `gh pr create`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use norn_client::Client;
use norn_protocol::api::{SubscribeParams, SubscribeResult, methods as base};
use norn_protocol::model::{
    AgentKind, IdParams, Project, ProjectAddParams, Session, SessionStartParams, Workspace, WorkspaceCreateParams,
    methods as m1,
};
use norn_protocol::paths::NornPaths;
use norn_protocol::providers::{
    ApiStyle, AuthStyle, Profile, ProfileApplyResult, ProfileEntry, ProfileSaveParams, Provider, ProviderSaveParams,
    methods as m2,
};
use norn_protocol::review::{
    CommitDraftResult, DiffScope, GitCommitDraftParams, GitCommitParams, GitCommitResult, GitDiffParams, GitDiffResult,
    GitPrCreateParams, GitPrDraftParams, GitPushParams, GitPushResult, GitStatus, PrCreateResult, PrDraftResult,
    ReviewAddParams, ReviewListParams, ReviewNote, ReviewNoteState, ReviewSendParams, ReviewSendResult,
    ReviewUpdateParams, WorkspaceIdParams, methods,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const BIN: &str = env!("CARGO_BIN_EXE_nornd");

struct KillOnDrop(std::process::Child);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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

async fn mock_anthropic_server(reply_text: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let reply = reply_text.to_owned();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 16384];
                let _ = sock.read(&mut buf).await;
                let body = json!({
                    "id": "msg_1",
                    "content": [{ "type": "text", "text": reply }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn m3_full_review_commit_push_and_pr_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = NornPaths {
        data_dir: tmp.path().join("data"),
        runtime_dir: tmp.path().join("run"),
        log_dir: tmp.path().join("logs"),
    };
    let claude_dir = tmp.path().join("claude-cfg");
    let codex_dir = tmp.path().join("codex-cfg");
    let fake_bin = tmp.path().join("bin");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&fake_bin).unwrap();

    // Fake `gh` CLI that verifies arguments and prints a PR URL.
    let gh_log = tmp.path().join("gh-args.log");
    let fake_gh = fake_bin.join("gh");
    std::fs::write(
        &fake_gh,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\necho 'https://github.com/demo/norn-test/pull/7'\n",
            gh_log.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    // Create bare remote + local repo with initial commit.
    let remote = tmp.path().join("remote.git");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--bare", "-q"]);

    let repo = tmp.path().join("demo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@example.invalid"]);
    git(&repo, &["config", "user.name", "T"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("auth.rs"), "pub fn check(tok: &str) -> bool {\n    true\n}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(&repo, &["remote", "add", "origin", &remote.display().to_string()]);
    git(&repo, &["push", "-q", "-u", "origin", "main"]);

    let child = Command::new(BIN)
        .arg("--data-dir")
        .arg(&paths.data_dir)
        .arg("--runtime-dir")
        .arg(&paths.runtime_dir)
        .arg("--log-dir")
        .arg(&paths.log_dir)
        .env("NORN_HOME", &paths.data_dir)
        .env("CLAUDE_CONFIG_DIR", &claude_dir)
        .env("CODEX_HOME", &codex_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nornd");
    let _guard = KillOnDrop(child);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let (client, mut events) = loop {
        if let Ok(pair) = Client::connect(&paths, "test", "0").await {
            break pair;
        }
        assert!(tokio::time::Instant::now() < deadline, "nornd did not come up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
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

    // 1. Add project and create a worktree workspace.
    let proj: Project = client
        .call(
            m1::PROJECT_ADD,
            ProjectAddParams {
                path: repo.display().to_string(),
            },
        )
        .await
        .unwrap();
    let ws: Workspace = client
        .call(
            m1::WORKSPACE_CREATE,
            WorkspaceCreateParams {
                project_id: proj.id.clone(),
                name: "fix-auth".into(),
                worktree: true,
                base_ref: Some("main".into()),
            },
        )
        .await
        .unwrap();
    let ws_path = Path::new(&ws.path);

    // 2. Simulate an Agent modifying `auth.rs` and creating a new file `notes.txt`.
    std::fs::write(
        ws_path.join("auth.rs"),
        "pub fn check(tok: &str) -> bool {\n    tok.len() > 0\n}\n",
    )
    .unwrap();
    std::fs::write(ws_path.join("notes.txt"), "todo\n").unwrap();

    // Verify watcher emits debounced `git.status` event.
    let mut saw_git_event = false;
    let watch_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < watch_deadline {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await
            && ev.topic == "git.status"
            && ev.data["workspaceId"] == ws.id
        {
            saw_git_event = true;
            break;
        }
    }
    assert!(saw_git_event, "expected debounced git.status event from notify watcher");

    let st: GitStatus = client
        .call(
            methods::GIT_STATUS,
            WorkspaceIdParams {
                workspace_id: ws.id.clone(),
            },
        )
        .await
        .unwrap();
    assert!(st.dirty);
    assert_eq!(st.unstaged.len(), 1);
    assert_eq!(st.untracked.len(), 1);

    let diff: GitDiffResult = client
        .call(
            methods::GIT_DIFF,
            GitDiffParams {
                workspace_id: ws.id.clone(),
                scope: DiffScope::Base,
                base_ref: None,
                commit: None,
                path: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(diff.files.len(), 2);

    // 3. Add a line-level review note on `auth.rs` line 2.
    let note: ReviewNote = client
        .call(
            methods::REVIEW_ADD,
            ReviewAddParams {
                workspace_id: ws.id.clone(),
                path: "auth.rs".into(),
                line_start: 2,
                line_end: 2,
                body: "Reject whitespace-only tokens using !tok.trim().is_empty()".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(note.state, ReviewNoteState::Open);

    // 4. Start a mock Agent shell session that reads the review prompt and applies the fix!
    let inbox = tmp.path().join("agent-received.txt");
    let agent_cmd = format!(
        "while IFS= read -r line; do echo \"$line\" >> '{}'; case \"$line\" in *'whitespace-only'*) printf 'pub fn check(tok: &str) -> bool {{\\n    !tok.trim().is_empty()\\n}}\\n' > auth.rs; break;; esac; done; sleep 1",
        inbox.display()
    );
    let sess: Session = client
        .call(
            m1::SESSION_START,
            SessionStartParams {
                workspace_id: ws.id.clone(),
                agent: AgentKind::Shell,
                title: Some("Mock Agent".into()),
                command: Some(agent_cmd),
                resume_session_id: None,
                profile_id: None,
                cols: 120,
                rows: 30,
            },
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 5. Send the review note to the running session!
    let sent: ReviewSendResult = client
        .call(
            methods::REVIEW_SEND_TO_AGENT,
            ReviewSendParams {
                workspace_id: ws.id.clone(),
                session_id: sess.id.clone(),
                note_ids: vec![note.id.clone()],
                extra_prompt: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(sent.sent_note_ids, vec![note.id.clone()]);
    assert!(sent.prompt_preview.contains("auth.rs"));

    // Wait for mock Agent to apply the edit to `auth.rs`.
    let fix_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let content = std::fs::read_to_string(ws_path.join("auth.rs")).unwrap();
        if content.contains("!tok.trim().is_empty()") {
            break;
        }
        assert!(tokio::time::Instant::now() < fix_deadline, "agent did not apply fix");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Mark note resolved after verifying the fix.
    let resolved: ReviewNote = client
        .call(
            methods::REVIEW_UPDATE,
            ReviewUpdateParams {
                id: note.id.clone(),
                body: None,
                state: Some(ReviewNoteState::Resolved),
            },
        )
        .await
        .unwrap();
    assert_eq!(resolved.state, ReviewNoteState::Resolved);
    let open_left: Vec<ReviewNote> = client
        .call(
            methods::REVIEW_LIST,
            ReviewListParams {
                workspace_id: ws.id.clone(),
                include_resolved: false,
            },
        )
        .await
        .unwrap();
    assert!(open_left.is_empty());

    // 6. Configure a mock API provider in the active profile so `git.commitDraft` uses the model!
    let mock_url = mock_anthropic_server("fix(auth): reject whitespace-only tokens").await;
    let prov: Provider = client
        .call(
            m2::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Mock Draft Model".into(),
                preset_id: None,
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::AnthropicAuthToken,
                base_url: mock_url,
                api_key: Some("tok-draft-12345".into()),
                clear_key: false,
                models: vec!["claude-sonnet-4-5".into()],
                default_model: Some("claude-sonnet-4-5".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();
    let prof: Profile = client
        .call(
            m2::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Draft Profile".into(),
                mapping: BTreeMap::from([(
                    "claude-code".into(),
                    ProfileEntry {
                        provider_id: prov.id.clone(),
                        model: Some("claude-sonnet-4-5".into()),
                    },
                )]),
            },
        )
        .await
        .unwrap();
    let _: ProfileApplyResult = client.call(m2::PROFILE_APPLY, IdParams { id: prof.id }).await.unwrap();

    let draft: CommitDraftResult = client
        .call(
            methods::GIT_COMMIT_DRAFT,
            GitCommitDraftParams {
                workspace_id: ws.id.clone(),
                include_unstaged: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(draft.generated_by, "model");
    assert_eq!(draft.message, "fix(auth): reject whitespace-only tokens");

    // 7. Commit and Push!
    let committed: GitCommitResult = client
        .call(
            methods::GIT_COMMIT,
            GitCommitParams {
                workspace_id: ws.id.clone(),
                message: draft.message,
                stage_all: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(committed.subject, "fix(auth): reject whitespace-only tokens");

    let pushed: GitPushResult = client
        .call(
            methods::GIT_PUSH,
            GitPushParams {
                workspace_id: ws.id.clone(),
                remote: None,
                set_upstream: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(pushed.branch, "norn/fix-auth");

    // 8. Draft and create PR via `gh pr create` (pointing `git.gh.path` at fake `gh`).
    let _: Value = client
        .call(
            base::SETTINGS_SET,
            norn_protocol::api::SettingsSetParams {
                key: "git.gh.path".into(),
                value: json!(fake_gh.display().to_string()),
            },
        )
        .await
        .unwrap();
    let pr_draft: PrDraftResult = client
        .call(
            methods::GIT_PR_DRAFT,
            GitPrDraftParams {
                workspace_id: ws.id.clone(),
                base_branch: Some("main".into()),
            },
        )
        .await
        .unwrap();
    assert!(pr_draft.gh_installed, "fake gh should be detected on PATH");
    assert_eq!(pr_draft.base_branch, "main");
    assert_eq!(pr_draft.head_branch, "norn/fix-auth");

    let created: PrCreateResult = client
        .call(
            methods::GIT_PR_CREATE,
            GitPrCreateParams {
                workspace_id: ws.id.clone(),
                title: pr_draft.title,
                body: pr_draft.body,
                base_branch: Some("main".into()),
                draft: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(created.url, "https://github.com/demo/norn-test/pull/7");
    let gh_args = std::fs::read_to_string(&gh_log).unwrap();
    assert!(gh_args.contains("pr\ncreate\n"));
    assert!(gh_args.contains("--base\nmain\n"));

    let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}
