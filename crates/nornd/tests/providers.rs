//! M2 end-to-end acceptance test: presets, providers, keyring/secret isolation,
//! connection testing, balance query, switching between two relays for Claude
//! Code & Codex while preserving comments & unrelated fields, per-session
//! override, backup & restore, transcript usage tracking and repricing.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use norn_client::{Client, TerminalStream};
use norn_protocol::api::{SettingsSetParams, methods as base};
use norn_protocol::model::{
    AgentKind, IdParams, Project, ProjectAddParams, Session, SessionStartParams, Workspace, WorkspaceListParams,
    methods as m1,
};
use norn_protocol::paths::NornPaths;
use norn_protocol::providers::{
    ApiStyle, AuthStyle, BackupListParams, BackupRestoreResult, BalanceQuery, ConfigBackup, ModelPrice,
    PricingSaveParams, Profile, ProfileApplyResult, ProfileEntry, ProfileSaveParams, Provider, ProviderBalanceResult,
    ProviderLoginParams, ProviderLoginResult, ProviderPreset, ProviderSaveParams, ProviderTestParams,
    ProviderTestResult, UsageSummary, UsageSummaryParams, methods,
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

/// Spawns nornd with explicit CLAUDE_CONFIG_DIR, CODEX_HOME, and NORN_HOME so
/// tests never touch the developer's real config files or OS keyring.
async fn start_isolated(paths: &NornPaths, claude_dir: &Path, codex_dir: &Path) -> (Client, KillOnDrop) {
    let child = Command::new(BIN)
        .arg("--data-dir")
        .arg(&paths.data_dir)
        .arg("--runtime-dir")
        .arg(&paths.runtime_dir)
        .arg("--log-dir")
        .arg(&paths.log_dir)
        .env("NORN_HOME", &paths.data_dir)
        .env("CLAUDE_CONFIG_DIR", claude_dir)
        .env("CODEX_HOME", codex_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nornd");
    let guard = KillOnDrop(child);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok((client, _events)) = Client::connect(paths, "test", "0").await {
            return (client, guard);
        }
        assert!(tokio::time::Instant::now() < deadline, "nornd did not come up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn mock_relay_server(expected_token: &str, balance_usd: f64) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let expected = expected_token.to_owned();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let expected = expected.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let authed = req.contains(&expected);
                let (status, body) = if !authed {
                    ("401 Unauthorized", r#"{"error":{"message":"bad token"}}"#.to_owned())
                } else if first_line.contains("/balance") {
                    ("200 OK", format!(r#"{{"data":{{"available":{balance_usd}}}}}"#))
                } else {
                    ("200 OK", r#"{"id":"ok","content":[]}"#.to_owned())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

async fn read_until(stream: &mut TerminalStream, needle: &str) -> String {
    let mut text = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if text.contains(needle) {
            return text;
        }
        match tokio::time::timeout(Duration::from_millis(200), stream.recv()).await {
            Ok(Some(bytes)) => text.push_str(&String::from_utf8_lossy(&bytes)),
            Ok(None) => break,
            Err(_) => {}
        }
    }
    panic!("did not see {needle:?} in terminal output:\n{text}");
}

#[tokio::test]
async fn m2_providers_profiles_backups_and_usage_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = NornPaths {
        data_dir: tmp.path().join("data"),
        runtime_dir: tmp.path().join("run"),
        log_dir: tmp.path().join("logs"),
    };
    let claude_dir = tmp.path().join("claude-cfg");
    let codex_dir = tmp.path().join("codex-cfg");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::create_dir_all(&codex_dir).unwrap();

    // Seed realistic user config files with comments and unrelated settings.
    let orig_claude = r#"{
  // User comment that must never be lost
  "permissions": {
    "allow": ["Bash(cargo test*)"]
  },
  /* Custom hook */
  "hooks": {
    "Stop": []
  },
  "env": {
    "DISABLE_AUTOUPDATER": "1"
  }
}
"#;
    let orig_codex = r#"# User Codex settings
sandbox_mode = "workspace-write"
notify = ["echo", "done"]

# Keep MCP servers
[mcp_servers.demo]
command = "demo-mcp"

[projects."/tmp/demo"]
trust_level = "trusted"
"#;
    let claude_settings_path = claude_dir.join("settings.json");
    let codex_config_path = codex_dir.join("config.toml");
    std::fs::write(&claude_settings_path, orig_claude).unwrap();
    std::fs::write(&codex_config_path, orig_codex).unwrap();

    let (client, _guard) = start_isolated(&paths, &claude_dir, &codex_dir).await;

    // 1. Presets are bundled and served.
    let presets: Vec<ProviderPreset> = client.call(methods::PROVIDER_PRESETS, json!({})).await.unwrap();
    assert!(presets.iter().any(|p| p.id == "anthropic-official"));
    assert!(presets.iter().any(|p| p.id == "anthropic-relay"));

    // 2. Start two mock relays and register four providers (two for Claude, two for Codex).
    let relay_a_url = mock_relay_server("tok-alpha-secret-1111", 42.5).await;
    let relay_b_url = mock_relay_server("tok-beta-secret-2222", 18.0).await;

    let claude_a: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Relay A (Claude)".into(),
                preset_id: Some("anthropic-relay".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::AnthropicAuthToken,
                base_url: relay_a_url.clone(),
                api_key: Some("tok-alpha-secret-1111".into()),
                clear_key: false,
                models: vec!["claude-sonnet-4-5".into()],
                default_model: Some("claude-sonnet-4-5".into()),
                balance_query: Some(BalanceQuery {
                    url: format!("{relay_a_url}/balance"),
                    method: Some("GET".into()),
                    json_path: "data.available".into(),
                    unit: Some("USD".into()),
                    divisor: None,
                    auth_header: None,
                }),
            },
        )
        .await
        .unwrap();
    assert!(claude_a.has_key);
    assert_eq!(claude_a.key_hint.as_deref(), Some("tok-al...1111"));

    let claude_b: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Relay B (Claude)".into(),
                preset_id: Some("anthropic-relay".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::AnthropicAuthToken,
                base_url: relay_b_url.clone(),
                api_key: Some("tok-beta-secret-2222".into()),
                clear_key: false,
                models: vec!["claude-opus-4-6".into()],
                default_model: Some("claude-opus-4-6".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();

    let codex_a: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Relay A (Codex)".into(),
                preset_id: Some("openai-responses-relay".into()),
                api_style: ApiStyle::OpenaiResponses,
                auth_style: AuthStyle::Bearer,
                base_url: format!("{relay_a_url}/v1"),
                api_key: Some("tok-alpha-secret-1111".into()),
                clear_key: false,
                models: vec!["gpt-5.3-codex".into()],
                default_model: Some("gpt-5.3-codex".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();

    let codex_b: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Relay B (Codex)".into(),
                preset_id: Some("openai-chat-relay".into()),
                api_style: ApiStyle::OpenaiChat,
                auth_style: AuthStyle::Bearer,
                base_url: format!("{relay_b_url}/v1"),
                api_key: Some("tok-beta-secret-2222".into()),
                clear_key: false,
                models: vec!["gpt-4.1".into()],
                default_model: Some("gpt-4.1".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();

    // Verify raw keys are NEVER written to SQLite norn.db.
    let db_bytes = std::fs::read(paths.database()).unwrap();
    let db_lossy = String::from_utf8_lossy(&db_bytes);
    assert!(
        !db_lossy.contains("tok-alpha-secret-1111"),
        "raw key leaked into norn.db!"
    );
    assert!(
        !db_lossy.contains("tok-beta-secret-2222"),
        "raw key leaked into norn.db!"
    );

    // 3. Test connectivity and balance against both mock relays.
    let test_a: ProviderTestResult = client
        .call(
            methods::PROVIDER_TEST,
            ProviderTestParams {
                id: Some(claude_a.id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(test_a.ok, "test A failed: {test_a:?}");

    let test_b: ProviderTestResult = client
        .call(
            methods::PROVIDER_TEST,
            ProviderTestParams {
                id: Some(codex_b.id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(test_b.ok, "test B failed: {test_b:?}");

    let bal_a: ProviderBalanceResult = client
        .call(
            methods::PROVIDER_BALANCE,
            IdParams {
                id: claude_a.id.clone(),
            },
        )
        .await
        .unwrap();
    assert!(bal_a.ok, "{bal_a:?}");
    assert_eq!(bal_a.formatted.as_deref(), Some("$42.50"));

    // 4. Create Profile A and Profile B.
    let profile_a: Profile = client
        .call(
            methods::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Relay A".into(),
                mapping: BTreeMap::from([
                    (
                        "claude-code".into(),
                        ProfileEntry {
                            provider_id: claude_a.id.clone(),
                            model: Some("claude-sonnet-4-5".into()),
                        },
                    ),
                    (
                        "codex".into(),
                        ProfileEntry {
                            provider_id: codex_a.id.clone(),
                            model: Some("gpt-5.3-codex".into()),
                        },
                    ),
                ]),
            },
        )
        .await
        .unwrap();

    let profile_b: Profile = client
        .call(
            methods::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Relay B".into(),
                mapping: BTreeMap::from([
                    (
                        "claude-code".into(),
                        ProfileEntry {
                            provider_id: claude_b.id.clone(),
                            model: Some("claude-opus-4-6".into()),
                        },
                    ),
                    (
                        "codex".into(),
                        ProfileEntry {
                            provider_id: codex_b.id.clone(),
                            model: Some("gpt-4.1".into()),
                        },
                    ),
                ]),
            },
        )
        .await
        .unwrap();

    // 5. Apply Profile A -> verify both CLI files updated & comments/other fields intact.
    let apply_a: ProfileApplyResult = client
        .call(
            methods::PROFILE_APPLY,
            IdParams {
                id: profile_a.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(apply_a.written_files.len(), 2);
    let claude_orig_backup = apply_a
        .written_files
        .iter()
        .find(|f| f.agent == AgentKind::ClaudeCode)
        .unwrap()
        .backup_id
        .clone()
        .unwrap();
    let codex_orig_backup = apply_a
        .written_files
        .iter()
        .find(|f| f.agent == AgentKind::Codex)
        .unwrap()
        .backup_id
        .clone()
        .unwrap();

    let c_after_a = std::fs::read_to_string(&claude_settings_path).unwrap();
    assert!(c_after_a.contains("// User comment that must never be lost"));
    assert!(c_after_a.contains("/* Custom hook */"));
    assert!(c_after_a.contains(r#""DISABLE_AUTOUPDATER": "1""#));
    assert!(c_after_a.contains(&relay_a_url));
    assert!(c_after_a.contains("tok-alpha-secret-1111"));
    assert!(c_after_a.contains("claude-sonnet-4-5"));

    let x_after_a = std::fs::read_to_string(&codex_config_path).unwrap();
    assert!(x_after_a.contains("# User Codex settings"));
    assert!(x_after_a.contains("# Keep MCP servers"));
    assert!(x_after_a.contains("[mcp_servers.demo]"));
    assert!(x_after_a.contains("[projects.\"/tmp/demo\"]"));
    assert!(x_after_a.contains("model = \"gpt-5.3-codex\""));
    assert!(x_after_a.contains("wire_api = \"responses\""));
    assert!(x_after_a.contains(&relay_a_url));

    // 6. Switch to Profile B -> verify both CLI files switch cleanly.
    let _apply_b: ProfileApplyResult = client
        .call(
            methods::PROFILE_APPLY,
            IdParams {
                id: profile_b.id.clone(),
            },
        )
        .await
        .unwrap();
    let c_after_b = std::fs::read_to_string(&claude_settings_path).unwrap();
    assert!(c_after_b.contains(&relay_b_url));
    assert!(c_after_b.contains("tok-beta-secret-2222"));
    assert!(c_after_b.contains("claude-opus-4-6"));
    assert!(c_after_b.contains("// User comment that must never be lost"));

    let x_after_b = std::fs::read_to_string(&codex_config_path).unwrap();
    assert!(x_after_b.contains(&relay_b_url));
    assert!(x_after_b.contains("wire_api = \"chat\""));
    assert!(x_after_b.contains("model = \"gpt-4.1\""));
    assert!(x_after_b.contains("# Keep MCP servers"));

    // 7. Per-session override: launch fake Claude with Profile A while Profile B stays active on disk.
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let proj: Project = client
        .call(
            m1::PROJECT_ADD,
            ProjectAddParams {
                path: proj_dir.display().to_string(),
            },
        )
        .await
        .unwrap();
    let wss: Vec<Workspace> = client
        .call(
            m1::WORKSPACE_LIST,
            WorkspaceListParams {
                project_id: Some(proj.id.clone()),
                include_archived: false,
            },
        )
        .await
        .unwrap();
    let fake_claude = tmp.path().join("fake-claude");
    std::fs::write(
        &fake_claude,
        "#!/bin/sh\necho \"URL=$ANTHROPIC_BASE_URL TOK=$ANTHROPIC_AUTH_TOKEN ARGS=$*\"\nsleep 1\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _: Value = client
        .call(
            base::SETTINGS_SET,
            SettingsSetParams {
                key: "agents.claude-code.path".into(),
                value: json!(fake_claude.display().to_string()),
            },
        )
        .await
        .unwrap();
    let sess: Session = client
        .call(
            m1::SESSION_START,
            SessionStartParams {
                workspace_id: wss[0].id.clone(),
                agent: AgentKind::ClaudeCode,
                title: None,
                command: None,
                resume_session_id: None,
                profile_id: Some(profile_a.id.clone()),
                cols: 120,
                rows: 30,
            },
        )
        .await
        .unwrap();
    assert_eq!(sess.profile_id.as_deref(), Some(profile_a.id.as_str()));
    let (_, mut stream) = client
        .attach_terminal(sess.terminal_id.unwrap(), 120, 30)
        .await
        .unwrap();
    let output = read_until(&mut stream, "tok-alpha-secret-1111").await;
    assert!(output.contains(&format!("URL={relay_a_url}")), "{output}");
    assert!(output.contains("--model claude-sonnet-4-5"), "{output}");
    // Global settings.json must STILL point to Profile B!
    assert!(
        std::fs::read_to_string(&claude_settings_path)
            .unwrap()
            .contains(&relay_b_url)
    );

    // 8. Backups & restore -> restores original files byte-for-byte!
    let backups: Vec<ConfigBackup> = client
        .call(
            methods::BACKUP_LIST,
            BackupListParams {
                include_content: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(backups.len() >= 4);
    assert!(backups.iter().all(|b| b.content.is_some()));

    let _: BackupRestoreResult = client
        .call(methods::BACKUP_RESTORE, IdParams { id: claude_orig_backup })
        .await
        .unwrap();
    let _: BackupRestoreResult = client
        .call(methods::BACKUP_RESTORE, IdParams { id: codex_orig_backup })
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&claude_settings_path).unwrap(), orig_claude);
    assert_eq!(std::fs::read_to_string(&codex_config_path).unwrap(), orig_codex);

    // 9. Transcript usage scanning & pricing recalculation.
    let claude_proj = claude_dir.join("projects/demo");
    std::fs::create_dir_all(&claude_proj).unwrap();
    let now_iso = chrono::Utc::now().to_rfc3339();
    std::fs::write(
        claude_proj.join("s1.jsonl"),
        format!(
            r#"{{"type":"assistant","timestamp":"{now_iso}","sessionId":"s1","requestId":"req1","message":{{"id":"m1","model":"claude-sonnet-4-5","usage":{{"input_tokens":100000,"output_tokens":10000,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#
        ),
    )
    .unwrap();
    let refreshed: UsageSummary = client.call(methods::USAGE_REFRESH, json!({})).await.unwrap();
    // 100k * $3/1M + 10k * $15/1M = $0.30 + $0.15 = $0.45 = 450_000 micros.
    assert_eq!(refreshed.today_cost_micros, 450_000);
    assert_eq!(refreshed.today_tokens, 110_000);

    // Custom pricing update immediately reprices stored usage.
    let _: Vec<ModelPrice> = client
        .call(
            methods::PRICING_SAVE,
            PricingSaveParams {
                prices: vec![ModelPrice {
                    model: "claude-sonnet-4".into(),
                    input_per_million: 6.0,
                    output_per_million: 30.0,
                    cache_read_per_million: 0.6,
                    cache_write_per_million: 7.5,
                }],
            },
        )
        .await
        .unwrap();
    let updated: UsageSummary = client
        .call(methods::USAGE_SUMMARY, UsageSummaryParams { days: Some(7) })
        .await
        .unwrap();
    assert_eq!(updated.today_cost_micros, 900_000);

    let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}

#[tokio::test]
async fn m2_multi_official_accounts_and_relay_seamless_switching() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = NornPaths {
        data_dir: tmp.path().join("data"),
        runtime_dir: tmp.path().join("run"),
        log_dir: tmp.path().join("logs"),
    };
    let claude_dir = tmp.path().join("claude-primary");
    let codex_dir = tmp.path().join("codex-primary");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::create_dir_all(&codex_dir).unwrap();

    // Seed primary Claude dir with an existing OAuth login for Account 1 + a relay setting.
    std::fs::write(
        claude_dir.join("settings.json"),
        "{\n  // Keep my comment\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://old-relay.test\",\n    \"ANTHROPIC_AUTH_TOKEN\": \"tok-old\"\n  }\n}\n",
    )
    .unwrap();
    std::fs::write(
        claude_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"acc1-token-v1","refreshToken":"acc1-ref-v1"}}"#,
    )
    .unwrap();
    std::fs::write(
        claude_dir.join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"alice@example.com"}}"#,
    )
    .unwrap();

    let (client, _guard) = start_isolated(&paths, &claude_dir, &codex_dir).await;

    // 1. Create two Official Claude Accounts + one Relay.
    let oa1: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Claude Official 1".into(),
                preset_id: Some("claude-official-account".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::OfficialOauth,
                base_url: "https://api.anthropic.com".into(),
                api_key: None,
                clear_key: false,
                models: vec!["claude-opus-4-6".into()],
                default_model: Some("claude-opus-4-6".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();
    assert!(!oa1.account_logged_in);
    assert!(oa1.account_dir.is_some());

    // Import primary CLI login into Account 1.
    let oa1_imported: Provider = client
        .call(methods::PROVIDER_IMPORT_ACCOUNT, IdParams { id: oa1.id.clone() })
        .await
        .unwrap();
    assert!(oa1_imported.account_logged_in);
    assert_eq!(oa1_imported.account_label.as_deref(), Some("alice@example.com"));

    // Create Account 2 and sign it in via `provider.login` using a fake claude CLI.
    let oa2: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Claude Official 2".into(),
                preset_id: Some("claude-official-account".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::OfficialOauth,
                base_url: "https://api.anthropic.com".into(),
                api_key: None,
                clear_key: false,
                models: vec!["claude-sonnet-4-5".into()],
                default_model: Some("claude-sonnet-4-5".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();

    let fake_claude = tmp.path().join("fake-claude-oauth");
    std::fs::write(
        &fake_claude,
        concat!(
            "#!/bin/sh\n",
            "if [ \"$1\" = \"auth\" ] && [ \"$2\" = \"login\" ]; then\n",
            "  printf '{\"claudeAiOauth\":{\"accessToken\":\"acc2-token-v1\"}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n",
            "  printf '{\"oauthAccount\":{\"emailAddress\":\"bob@company.example\"}}' > \"$CLAUDE_CONFIG_DIR/.claude.json\"\n",
            "  echo \"LOGIN_OK $CLAUDE_CONFIG_DIR\"\n",
            "  exit 0\n",
            "fi\n",
            "if [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n",
            "  echo \"Logged in as bob@company.example\"\n",
            "  exit 0\n",
            "fi\n",
            "echo \"RUN_DIR=$CLAUDE_CONFIG_DIR URL=$ANTHROPIC_BASE_URL TOK=$ANTHROPIC_AUTH_TOKEN\"\n",
            "sleep 1\n"
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _: Value = client
        .call(
            base::SETTINGS_SET,
            SettingsSetParams {
                key: "agents.claude-code.path".into(),
                value: json!(fake_claude.display().to_string()),
            },
        )
        .await
        .unwrap();

    let login_res: ProviderLoginResult = client
        .call(
            methods::PROVIDER_LOGIN,
            ProviderLoginParams {
                id: oa2.id.clone(),
                cols: 80,
                rows: 24,
            },
        )
        .await
        .unwrap();
    let (_, mut login_stream) = client.attach_terminal(login_res.terminal_id, 80, 24).await.unwrap();
    read_until(&mut login_stream, "LOGIN_OK").await;

    // Test OAuth status via `provider.test`.
    let test_oa2: ProviderTestResult = client
        .call(
            methods::PROVIDER_TEST,
            ProviderTestParams {
                id: Some(oa2.id.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(test_oa2.ok, "{test_oa2:?}");
    assert!(test_oa2.message.contains("bob@company.example"));

    let relay: Provider = client
        .call(
            methods::PROVIDER_SAVE,
            ProviderSaveParams {
                id: None,
                name: "Relay C".into(),
                preset_id: Some("anthropic-relay".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::AnthropicAuthToken,
                base_url: "https://relay-c.example".into(),
                api_key: Some("tok-relay-c".into()),
                clear_key: false,
                models: vec!["claude-sonnet-4-5".into()],
                default_model: Some("claude-sonnet-4-5".into()),
                balance_query: None,
            },
        )
        .await
        .unwrap();

    // 2. Create three profiles: Official 1, Official 2, Relay C.
    let prof_1: Profile = client
        .call(
            methods::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Official 1".into(),
                mapping: BTreeMap::from([(
                    "claude-code".into(),
                    ProfileEntry {
                        provider_id: oa1.id.clone(),
                        model: Some("claude-opus-4-6".into()),
                    },
                )]),
            },
        )
        .await
        .unwrap();
    let prof_2: Profile = client
        .call(
            methods::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Official 2".into(),
                mapping: BTreeMap::from([(
                    "claude-code".into(),
                    ProfileEntry {
                        provider_id: oa2.id.clone(),
                        model: Some("claude-sonnet-4-5".into()),
                    },
                )]),
            },
        )
        .await
        .unwrap();
    let prof_relay: Profile = client
        .call(
            methods::PROFILE_SAVE,
            ProfileSaveParams {
                id: None,
                name: "Relay C".into(),
                mapping: BTreeMap::from([(
                    "claude-code".into(),
                    ProfileEntry {
                        provider_id: relay.id.clone(),
                        model: Some("claude-sonnet-4-5".into()),
                    },
                )]),
            },
        )
        .await
        .unwrap();

    // 3. Apply Official 1 globally -> clears relay env vars, keeps comment, syncs Account 1 creds.
    let _: ProfileApplyResult = client
        .call(methods::PROFILE_APPLY, IdParams { id: prof_1.id.clone() })
        .await
        .unwrap();
    let cfg = std::fs::read_to_string(claude_dir.join("settings.json")).unwrap();
    assert!(cfg.contains("// Keep my comment"));
    assert!(!cfg.contains("ANTHROPIC_BASE_URL"));
    assert!(!cfg.contains("ANTHROPIC_AUTH_TOKEN"));
    assert!(
        std::fs::read_to_string(claude_dir.join(".credentials.json"))
            .unwrap()
            .contains("acc1-token-v1")
    );

    // Simulate Claude refreshing Account 1's token on disk before switching to Official 2!
    std::fs::write(
        claude_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"acc1-token-v2-refreshed","refreshToken":"acc1-ref-v2"}}"#,
    )
    .unwrap();

    // 4. Switch globally to Official 2 -> global creds become Account 2, Account 1's refreshed token saved back!
    let _: ProfileApplyResult = client
        .call(methods::PROFILE_APPLY, IdParams { id: prof_2.id.clone() })
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(claude_dir.join(".credentials.json"))
            .unwrap()
            .contains("acc2-token-v1")
    );

    // Switch to Relay C -> global settings get relay URL & token.
    let _: ProfileApplyResult = client
        .call(
            methods::PROFILE_APPLY,
            IdParams {
                id: prof_relay.id.clone(),
            },
        )
        .await
        .unwrap();
    let cfg_relay = std::fs::read_to_string(claude_dir.join("settings.json")).unwrap();
    assert!(cfg_relay.contains("https://relay-c.example"));
    assert!(cfg_relay.contains("tok-relay-c"));

    // Switch back to Official 1 -> gets Account 1's REFRESHED v2 token & strips relay URL!
    let _: ProfileApplyResult = client
        .call(methods::PROFILE_APPLY, IdParams { id: prof_1.id.clone() })
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(claude_dir.join(".credentials.json"))
            .unwrap()
            .contains("acc1-token-v2-refreshed")
    );
    assert!(
        !std::fs::read_to_string(claude_dir.join("settings.json"))
            .unwrap()
            .contains("ANTHROPIC_BASE_URL")
    );

    // 5. Parallel sessions: launch Session 1 on active Official 1 and Session 2 on Official 2 simultaneously!
    let proj_dir = tmp.path().join("proj-multi");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let proj: Project = client
        .call(
            m1::PROJECT_ADD,
            ProjectAddParams {
                path: proj_dir.display().to_string(),
            },
        )
        .await
        .unwrap();
    let wss: Vec<Workspace> = client
        .call(
            m1::WORKSPACE_LIST,
            WorkspaceListParams {
                project_id: Some(proj.id.clone()),
                include_archived: false,
            },
        )
        .await
        .unwrap();

    // Active profile (Official 1) automatically isolates CLAUDE_CONFIG_DIR to oa1's dir!
    let s1: Session = client
        .call(
            m1::SESSION_START,
            SessionStartParams {
                workspace_id: wss[0].id.clone(),
                agent: AgentKind::ClaudeCode,
                title: None,
                command: None,
                resume_session_id: None,
                profile_id: None,
                cols: 120,
                rows: 30,
            },
        )
        .await
        .unwrap();
    let (_, mut st1) = client.attach_terminal(s1.terminal_id.unwrap(), 120, 30).await.unwrap();
    let out1 = read_until(&mut st1, &oa1.id).await;
    assert!(out1.contains("URL= TOK="), "must not leak relay env: {out1}");

    // Explicit per-session override runs Official 2 in parallel in its own isolated dir!
    let s2: Session = client
        .call(
            m1::SESSION_START,
            SessionStartParams {
                workspace_id: wss[0].id.clone(),
                agent: AgentKind::ClaudeCode,
                title: None,
                command: None,
                resume_session_id: None,
                profile_id: Some(prof_2.id.clone()),
                cols: 120,
                rows: 30,
            },
        )
        .await
        .unwrap();
    let (_, mut st2) = client.attach_terminal(s2.terminal_id.unwrap(), 120, 30).await.unwrap();
    let out2 = read_until(&mut st2, &oa2.id).await;
    assert!(out2.contains("URL= TOK="), "{out2}");

    // Logout clears credentials cleanly.
    let oa2_out: Provider = client
        .call(methods::PROVIDER_LOGOUT, IdParams { id: oa2.id.clone() })
        .await
        .unwrap();
    assert!(!oa2_out.account_logged_in);

    let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}
