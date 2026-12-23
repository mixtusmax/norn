//! Bridge between the webview and nornd.
//!
//! The webview cannot open Unix sockets, so this layer keeps one connection to
//! the daemon (starting the daemon when needed), forwards `rpc` calls, and
//! re-emits daemon events as Tauri events. If the connection drops it
//! reconnects, starting the daemon again if it is gone.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use norn_client::{Client, DaemonStart, ensure_daemon};
use norn_protocol::api::{DaemonInfo, SubscribeParams, SubscribeResult, methods};
use norn_protocol::model::TerminalAttachResult;
use norn_protocol::paths::NornPaths;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State};
use ts_rs::TS;

/// Tauri event names (`norn://...`).
pub mod events {
    /// Payload: `ConnectionState`.
    pub const CONNECTION: &str = "norn://connection";
    /// Payload: protocol `Event`.
    pub const DAEMON_EVENT: &str = "norn://event";
    /// Events were missed (lag or daemon restart): refetch all state.
    pub const RESYNC: &str = "norn://resync";
}

const CLIENT_KIND: &str = "desktop";
const MAX_BACKOFF: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "state", rename_all = "camelCase")]
#[ts(export, export_to = "desktop/")]
pub enum ConnectionState {
    Connecting,
    #[serde(rename_all = "camelCase")]
    Connected {
        info: DaemonInfo,
        /// True if this app started the daemon for this connection.
        started_daemon: bool,
    },
    #[serde(rename_all = "camelCase")]
    Disconnected {
        error: String,
        retry_in_ms: u32,
    },
}

#[derive(Default)]
pub struct Bridge {
    client: tokio::sync::RwLock<Option<Client>>,
    state: Mutex<Option<ConnectionState>>,
    /// Forwarding task per attached terminal (terminal bytes -> webview).
    terminals: Mutex<HashMap<u64, tauri::async_runtime::JoinHandle<()>>>,
}

impl Bridge {
    fn set_state(&self, app: &AppHandle, state: ConnectionState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = Some(state.clone());
        let _ = app.emit(events::CONNECTION, state);
    }
}

/// Runs for the app's lifetime: connect, forward events, reconnect.
pub async fn supervise(app: AppHandle) {
    let paths = NornPaths::resolve();
    let mut backoff = Duration::from_millis(500);
    let mut last_seq: Option<u64> = None;
    loop {
        let bridge = app.state::<Bridge>();
        bridge.set_state(&app, ConnectionState::Connecting);
        match connect_once(&app, &paths, &mut last_seq).await {
            Ok(()) => {
                // We were connected and the connection ended; retry promptly.
                backoff = Duration::from_millis(500);
            }
            Err(error) => {
                tracing::warn!(%error, "cannot connect to nornd");
                bridge.set_state(
                    &app,
                    ConnectionState::Disconnected {
                        error,
                        retry_in_ms: backoff.as_millis() as u32,
                    },
                );
            }
        }
        *bridge.client.write().await = None;
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

async fn connect_once(app: &AppHandle, paths: &NornPaths, last_seq: &mut Option<u64>) -> Result<(), String> {
    let started = ensure_daemon(paths, None).await.map_err(|e| e.to_string())?;
    let (client, mut events) = Client::connect(paths, CLIENT_KIND, env!("CARGO_PKG_VERSION"))
        .await
        .map_err(|e| e.to_string())?;
    let sub: SubscribeResult = client
        .call(
            methods::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec!["*".into()],
                since_seq: *last_seq,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    if sub.replay_complete {
        // Replayed events (if any) will advance `last_seq` as they arrive.
        last_seq.get_or_insert(sub.last_seq);
    } else {
        // Missed events (buffer overflow or a restarted daemon): start over.
        if last_seq.is_some() {
            let _ = app.emit(events::RESYNC, ());
        }
        *last_seq = Some(sub.last_seq);
    }
    let info: DaemonInfo = client
        .call(methods::DAEMON_INFO, json!({}))
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(pid = info.pid, version = %info.version, "connected to nornd");

    let bridge = app.state::<Bridge>();
    *bridge.client.write().await = Some(client);
    bridge.set_state(
        app,
        ConnectionState::Connected {
            info,
            started_daemon: started == DaemonStart::Started,
        },
    );

    while let Some(event) = events.recv().await {
        if event.topic == "events.lagged" {
            let _ = app.emit(events::RESYNC, ());
            continue;
        }
        *last_seq = Some(event.seq);
        let _ = app.emit(events::DAEMON_EVENT, event);
    }
    tracing::info!("connection to nornd closed");
    Ok(())
}

/// Current connection state (the webview also gets `norn://connection` events).
#[tauri::command]
pub fn connection_state(bridge: State<'_, Bridge>) -> ConnectionState {
    bridge
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or(ConnectionState::Connecting)
}

/// Forwards one JSON-RPC call to the daemon.
#[tauri::command]
pub async fn rpc(bridge: State<'_, Bridge>, method: String, params: Option<Value>) -> Result<Value, String> {
    if method == methods::HELLO {
        return Err("hello is handled by the app".into());
    }
    let client = bridge.client.read().await.clone().ok_or("not connected to nornd")?;
    client
        .call(&method, params.unwrap_or(Value::Null))
        .await
        .map_err(|e| e.to_string())
}

async fn connected(bridge: &Bridge) -> Result<Client, String> {
    bridge
        .client
        .read()
        .await
        .clone()
        .ok_or_else(|| "not connected to nornd".to_owned())
}

/// Attaches to a terminal; its bytes (a snapshot first, then live output)
/// arrive on `on_data` as raw ArrayBuffers. Re-attaching replaces the old
/// stream. Call again after a reconnect.
#[tauri::command]
pub async fn terminal_attach(
    bridge: State<'_, Bridge>,
    terminal_id: u64,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> Result<TerminalAttachResult, String> {
    let client = connected(&bridge).await?;
    let (info, mut stream) = client
        .attach_terminal(terminal_id, cols, rows)
        .await
        .map_err(|e| e.to_string())?;
    let task = tauri::async_runtime::spawn(async move {
        while let Some(bytes) = stream.recv().await {
            if on_data.send(InvokeResponseBody::Raw(bytes.to_vec())).is_err() {
                break;
            }
        }
    });
    if let Some(old) = bridge
        .terminals
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(terminal_id, task)
    {
        old.abort();
    }
    Ok(info)
}

#[tauri::command]
pub async fn terminal_detach(bridge: State<'_, Bridge>, terminal_id: u64) -> Result<(), String> {
    if let Some(task) = bridge
        .terminals
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&terminal_id)
    {
        task.abort();
    }
    let client = connected(&bridge).await?;
    client.detach_terminal(terminal_id).await.map_err(|e| e.to_string())
}

/// Keyboard input or pasted text for a terminal.
#[tauri::command]
pub async fn terminal_write(bridge: State<'_, Bridge>, terminal_id: u64, data: String) -> Result<(), String> {
    let client = connected(&bridge).await?;
    client
        .write_terminal(terminal_id, data.into_bytes())
        .await
        .map_err(|e| e.to_string())
}
