//! End-to-end tests against the real `nornd` binary, each in its own temp dir.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use norn_client::{Client, DaemonStart, EventStream, ensure_daemon};
use norn_protocol::api::{DaemonInfo, SettingsSetParams, SubscribeParams, SubscribeResult, methods};
use norn_protocol::message::codes;
use norn_protocol::paths::NornPaths;
use norn_protocol::{Frame, Message, read_frame, write_frame};
use serde_json::{Value, json};
use tokio::net::UnixStream;

const BIN: &str = env!("CARGO_BIN_EXE_nornd");

/// Kills the daemon if a test fails before shutting it down.
struct KillOnDrop(u32);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.0.to_string()).status();
    }
}

async fn start(paths: &NornPaths) -> (Client, EventStream, KillOnDrop) {
    if let Err(e) = ensure_daemon(paths, Some(Path::new(BIN))).await {
        panic!("daemon did not start: {e}\n--- nornd log ---\n{}", daemon_log(paths));
    }
    let (client, events) = Client::connect(paths, "test", "0").await.expect("connects");
    let pid = client.hello().pid;
    (client, events, KillOnDrop(pid))
}

/// Everything nornd logged under `paths`, for failure messages.
fn daemon_log(paths: &NornPaths) -> String {
    let mut out = String::new();
    if let Ok(entries) = std::fs::read_dir(&paths.log_dir) {
        for e in entries.flatten() {
            out.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
        }
    }
    out
}

async fn next_event(events: &mut EventStream) -> norn_protocol::api::Event {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("event within 5s")
        .expect("stream open")
}

#[tokio::test]
async fn lifecycle_settings_events_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = NornPaths::under(dir.path());

    assert_eq!(
        ensure_daemon(&paths, Some(Path::new(BIN))).await.unwrap(),
        DaemonStart::Started
    );
    assert_eq!(
        ensure_daemon(&paths, Some(Path::new(BIN))).await.unwrap(),
        DaemonStart::AlreadyRunning
    );
    let (client, mut events, _guard) = start(&paths).await;

    // Socket and token are private to the user.
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&paths.socket()), 0o600);
    assert_eq!(mode(&paths.token_file()), 0o600);
    assert_eq!(mode(&paths.runtime_dir), 0o700);

    let pong: String = client.call(methods::PING, json!({})).await.unwrap();
    assert_eq!(pong, "pong");
    let info: DaemonInfo = client.call(methods::DAEMON_INFO, json!({})).await.unwrap();
    assert_eq!(info.pid, client.hello().pid);
    assert_eq!(info.clients, 1);

    // A second daemon refuses to start while the first holds the lock.
    let status = Command::new(BIN)
        .args(["--data-dir"])
        .arg(&paths.data_dir)
        .arg("--runtime-dir")
        .arg(&paths.runtime_dir)
        .arg("--log-dir")
        .arg(&paths.log_dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(3));

    // Settings round trip, with a change event.
    let sub: SubscribeResult = client
        .call(
            methods::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec!["settings.*".into()],
                since_seq: None,
            },
        )
        .await
        .unwrap();
    let set = SettingsSetParams {
        key: "ui.theme".into(),
        value: json!("dark"),
    };
    let _: Value = client.call(methods::SETTINGS_SET, &set).await.unwrap();
    let event = next_event(&mut events).await;
    assert_eq!(event.topic, "settings.changed");
    assert_eq!(event.seq, sub.last_seq + 1);
    assert_eq!(event.data, json!({"key": "ui.theme", "value": "dark"}));
    let theme: Value = client
        .call(methods::SETTINGS_GET, json!({"key": "ui.theme"}))
        .await
        .unwrap();
    assert_eq!(theme, json!("dark"));

    // Bad input is reported, not fatal.
    let err = client
        .call::<Value>(methods::SETTINGS_SET, json!({"key": "bad key", "value": 1}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("invalid setting key"), "{err}");
    let err = client.call::<Value>("no.such.method", json!({})).await.unwrap_err();
    assert!(matches!(err, norn_client::ClientError::Rpc(ref e) if e.code == codes::METHOD_NOT_FOUND));

    // Shutdown closes the connection and removes the socket.
    let _: Value = client.call(methods::DAEMON_SHUTDOWN, json!({})).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), client.closed())
        .await
        .expect("connection closes");
    for _ in 0..100 {
        if !paths.socket().exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!paths.socket().exists(), "socket removed on shutdown");

    // A new daemon sees the persisted setting.
    let (client, _events, _guard2) = start(&paths).await;
    let theme: Value = client
        .call(methods::SETTINGS_GET, json!({"key": "ui.theme"}))
        .await
        .unwrap();
    assert_eq!(theme, json!("dark"));
    let _: Value = client.call(methods::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}

async fn raw_request(stream: &mut UnixStream, id: u64, method: &str, params: Value) -> Message {
    let msg = Message::request(id, method, params);
    write_frame(stream, &Frame::Json(msg.to_bytes().into())).await.unwrap();
    match read_frame(stream).await.unwrap() {
        Some(Frame::Json(b)) => Message::parse(&b).unwrap(),
        other => panic!("unexpected frame {other:?}"),
    }
}

fn error_code(msg: &Message) -> i64 {
    match msg {
        Message::Response { result: Err(e), .. } => e.code,
        other => panic!("expected an error response, got {other:?}"),
    }
}

#[tokio::test]
async fn requires_hello_and_valid_token() {
    let dir = tempfile::tempdir().unwrap();
    let paths = NornPaths::under(dir.path());
    let (client, _events, _guard) = start(&paths).await;

    let mut raw = UnixStream::connect(paths.socket()).await.unwrap();
    let reply = raw_request(&mut raw, 1, methods::DAEMON_INFO, json!({})).await;
    assert_eq!(error_code(&reply), codes::HELLO_REQUIRED);

    let bad = json!({"client": "test", "clientVersion": "0", "protocol": 1, "token": "0".repeat(64)});
    let reply = raw_request(&mut raw, 2, methods::HELLO, bad).await;
    assert_eq!(error_code(&reply), codes::UNAUTHORIZED);
    // The daemon hangs up after a failed hello.
    assert!(matches!(read_frame(&mut raw).await, Ok(None) | Err(_)));

    let mut raw = UnixStream::connect(paths.socket()).await.unwrap();
    let token = std::fs::read_to_string(paths.token_file()).unwrap();
    let future = json!({"client": "test", "clientVersion": "0", "protocol": 999, "token": token.trim()});
    let reply = raw_request(&mut raw, 1, methods::HELLO, future).await;
    assert_eq!(error_code(&reply), codes::PROTOCOL_MISMATCH);

    let _: Value = client.call(methods::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}

#[tokio::test]
async fn reconnect_replays_missed_events() {
    let dir = tempfile::tempdir().unwrap();
    let paths = NornPaths::under(dir.path());
    let (client, _events, _guard) = start(&paths).await;

    let sub: SubscribeResult = client
        .call(
            methods::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec!["*".into()],
                since_seq: None,
            },
        )
        .await
        .unwrap();
    // Events published while a second client is away.
    for i in 0..3 {
        let set = SettingsSetParams {
            key: format!("k{i}"),
            value: json!(i),
        };
        let _: Value = client.call(methods::SETTINGS_SET, &set).await.unwrap();
    }
    let (late, mut late_events) = Client::connect(&paths, "test", "0").await.unwrap();
    let late_sub: SubscribeResult = late
        .call(
            methods::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec!["*".into()],
                since_seq: Some(sub.last_seq),
            },
        )
        .await
        .unwrap();
    assert!(late_sub.replay_complete);
    let seqs: Vec<u64> = [
        next_event(&mut late_events).await,
        next_event(&mut late_events).await,
        next_event(&mut late_events).await,
    ]
    .iter()
    .map(|e| e.seq)
    .collect();
    assert_eq!(seqs, vec![sub.last_seq + 1, sub.last_seq + 2, sub.last_seq + 3]);

    let _: Value = client.call(methods::DAEMON_SHUTDOWN, json!({})).await.unwrap();
}
