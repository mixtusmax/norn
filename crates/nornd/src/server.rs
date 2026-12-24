//! Socket server: one task per connection, hello handshake, request dispatch,
//! event forwarding.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use norn_core::Db;
use norn_core::secrets::SecretStore;
use norn_protocol::api::{self, HelloParams, HelloResult, SubscribeParams, SubscribeResult, methods, topics};
use norn_protocol::message::codes;
use norn_protocol::paths::NornPaths;
use norn_protocol::{Frame, Message, PROTOCOL_MIN, PROTOCOL_VERSION, RpcError, read_frame, write_frame};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use norn_protocol::model::{self, TerminalAttachParams, TerminalAttachResult, TerminalIdParams};

use crate::env::BaseEnv;
use crate::events::EventBus;
use crate::handlers;
use crate::sessions::LiveSessions;
use crate::terminal::{TermEvent, TerminalManager};
use crate::watcher::WorkspaceWatcher;

/// Outgoing frames queued per connection before the writer applies backpressure.
const OUTBOX_CAPACITY: usize = 1024;

pub struct Daemon {
    pub paths: NornPaths,
    pub db: Db,
    pub secrets: SecretStore,
    pub bus: EventBus,
    pub terminals: TerminalManager,
    pub live: LiveSessions,
    /// Login terminals (`terminal_id -> provider_id`) so exiting refreshes status.
    pub login_terminals: Mutex<HashMap<u64, String>>,
    /// Per-repository write locks so concurrent git writes serialize cleanly.
    pub git_locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// Debounced filesystem watcher for active workspaces.
    pub watcher: WorkspaceWatcher,
    /// The `norn` binary hooks call back through; `None` disables hooks.
    pub norn_bin: Option<PathBuf>,
    pub started_at_ms: i64,
    pub last_usage_scan_ms: AtomicI64,
    pub last_today_cost_micros: AtomicI64,
    pub last_today_tokens: AtomicI64,
    started: Instant,
    token: String,
    clients: AtomicU32,
    next_conn: AtomicU64,
    base_env: tokio::sync::OnceCell<BaseEnv>,
    shutdown: watch::Sender<bool>,
}

impl Daemon {
    pub fn new(
        paths: NornPaths,
        db: Db,
        token: String,
        norn_bin: Option<PathBuf>,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<TermEvent>,
        mpsc::UnboundedReceiver<String>,
    ) {
        let (term_tx, term_rx) = mpsc::unbounded_channel();
        // Keep isolated/test instances (`NORN_HOME` set) out of the host keyring.
        let prefer_keyring = std::env::var_os("NORN_HOME").is_none();
        let secrets = SecretStore::new(&paths.data_dir, prefer_keyring);
        let (watcher, fs_rx) = WorkspaceWatcher::start();
        let daemon = Self {
            paths,
            db,
            secrets,
            bus: EventBus::new(),
            terminals: TerminalManager::new(term_tx),
            live: LiveSessions::default(),
            login_terminals: Mutex::new(HashMap::new()),
            git_locks: Mutex::new(HashMap::new()),
            watcher,
            norn_bin,
            started_at_ms: norn_core::now_ms(),
            last_usage_scan_ms: AtomicI64::new(0),
            last_today_cost_micros: AtomicI64::new(-1),
            last_today_tokens: AtomicI64::new(-1),
            started: Instant::now(),
            token,
            clients: AtomicU32::new(0),
            next_conn: AtomicU64::new(1),
            base_env: tokio::sync::OnceCell::new(),
            shutdown: watch::channel(false).0,
        };
        (daemon, term_rx, fs_rx)
    }

    /// The environment agents run with, captured once from the login shell.
    pub async fn base_env(&self) -> &BaseEnv {
        self.base_env
            .get_or_init(|| async {
                tokio::task::spawn_blocking(BaseEnv::capture)
                    .await
                    .unwrap_or_else(|_| BaseEnv::capture())
            })
            .await
    }

    pub fn uptime_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn clients(&self) -> u32 {
        self.clients.load(Ordering::Relaxed)
    }

    pub fn request_shutdown(&self) {
        self.shutdown.send_replace(true);
    }

    pub fn is_shutting_down(&self) -> bool {
        *self.shutdown.borrow()
    }

    pub async fn wait_shutdown(&self) {
        let mut rx = self.shutdown.subscribe();
        let _ = rx.wait_for(|stop| *stop).await;
    }

    fn token_matches(&self, given: &str) -> bool {
        // Length and content compared without early exit.
        let (a, b) = (self.token.as_bytes(), given.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

pub async fn serve(daemon: Arc<Daemon>, listener: UnixListener) {
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    tokio::spawn(handle_connection(daemon.clone(), stream));
                }
                Err(e) => {
                    tracing::warn!(error = %e, "accept failed");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            },
            _ = daemon.wait_shutdown() => break,
        }
    }
}

struct Connection {
    id: u64,
    daemon: Arc<Daemon>,
    out: mpsc::Sender<Frame>,
    client: Option<String>,
    subscription: Option<JoinHandle<()>>,
}

impl Connection {
    async fn send(&self, msg: Message) -> bool {
        self.out.send(Frame::Json(msg.to_bytes().into())).await.is_ok()
    }

    async fn respond(&self, id: u64, result: Result<Value, RpcError>) -> bool {
        self.send(Message::Response { id, result }).await
    }
}

async fn handle_connection(daemon: Arc<Daemon>, stream: UnixStream) {
    let (mut rd, mut wr) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<Frame>(OUTBOX_CAPACITY);
    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if let Err(e) = write_frame(&mut wr, &frame).await {
                tracing::debug!(error = %e, "client write failed");
                break;
            }
        }
    });

    let mut conn = Connection {
        id: daemon.next_conn.fetch_add(1, Ordering::Relaxed),
        daemon: daemon.clone(),
        out: out_tx,
        client: None,
        subscription: None,
    };
    loop {
        let frame = tokio::select! {
            f = read_frame(&mut rd) => f,
            _ = daemon.wait_shutdown() => break,
        };
        let bytes = match frame {
            Ok(Some(Frame::Json(b))) => b,
            Ok(Some(Frame::Terminal { terminal_id, data })) => {
                // Input is only accepted after hello.
                if conn.client.is_some()
                    && let Some(t) = daemon.terminals.get(terminal_id)
                {
                    if let Err(e) = t.write(&data) {
                        tracing::debug!(terminal = terminal_id, error = %e, "terminal write failed");
                    }
                    daemon.on_terminal_input(terminal_id, &data);
                }
                continue;
            }
            Ok(None) => break,
            Err(e) => {
                tracing::debug!(error = %e, "client read failed");
                break;
            }
        };
        let (id, method, params) = match Message::parse(&bytes) {
            Ok(Message::Request { id, method, params }) => (id, method, params),
            Ok(_) => continue, // Clients send no notifications or responses yet.
            Err(e) => {
                // Without a parseable id JSON-RPC answers with id null; we use 0.
                conn.respond(0, Err(e)).await;
                continue;
            }
        };
        if !handle_request(&mut conn, id, &method, params).await {
            break;
        }
    }

    if let Some(task) = conn.subscription.take() {
        task.abort();
    }
    daemon.terminals.detach_connection(conn.id);
    if let Some(client) = conn.client.take() {
        daemon.clients.fetch_sub(1, Ordering::Relaxed);
        tracing::info!(%client, "client disconnected");
    }
    drop(conn);
    let _ = writer.await;
}

/// Returns false when the connection should close.
async fn handle_request(conn: &mut Connection, id: u64, method: &str, params: Value) -> bool {
    if conn.client.is_none() {
        if method != methods::HELLO {
            let err = RpcError::new(codes::HELLO_REQUIRED, "send hello first");
            return conn.respond(id, Err(err)).await;
        }
        return match hello(conn, params) {
            Ok(result) => conn.respond(id, Ok(result)).await,
            Err(err) => {
                conn.respond(id, Err(err)).await;
                false
            }
        };
    }

    let daemon = conn.daemon.clone();
    let result = match method {
        methods::HELLO => Err(RpcError::new(codes::INVALID_REQUEST, "already said hello")),
        methods::EVENTS_SUBSCRIBE => match parse::<SubscribeParams>(params) {
            Ok(p) => return subscribe(conn, id, p).await,
            Err(e) => Err(e),
        },
        model::methods::TERMINAL_ATTACH => parse::<TerminalAttachParams>(params).and_then(|p| {
            let t = daemon
                .terminals
                .get(p.terminal_id)
                .ok_or_else(|| RpcError::failed(format!("no terminal {}", p.terminal_id)))?;
            // Queues the snapshot frame on this connection's outbox.
            let info = t.attach(conn.id, conn.out.clone(), p.cols, p.rows);
            handlers::to_value(TerminalAttachResult {
                terminal_id: t.id,
                cols: info.cols,
                rows: info.rows,
                exited: info.exited,
            })
        }),
        model::methods::TERMINAL_DETACH => parse::<TerminalIdParams>(params).map(|p| {
            if let Some(t) = daemon.terminals.get(p.terminal_id) {
                t.detach(conn.id);
            }
            Value::Null
        }),
        methods::DAEMON_SHUTDOWN => {
            tracing::info!("shutdown requested by client");
            daemon.bus.publish(topics::DAEMON_SHUTDOWN, json!({}));
            let ok = conn.respond(id, Ok(Value::Null)).await;
            // Give writers a moment to flush the reply and the event.
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                daemon.request_shutdown();
            });
            return ok;
        }
        _ => handlers::dispatch(&daemon, method, params).await,
    };
    conn.respond(id, result).await
}

fn hello(conn: &mut Connection, params: Value) -> Result<Value, RpcError> {
    let p: HelloParams = parse(params)?;
    if !conn.daemon.token_matches(&p.token) {
        tracing::warn!(client = %p.client, "rejected client with a wrong token");
        return Err(RpcError::new(codes::UNAUTHORIZED, "invalid token"));
    }
    if p.protocol < PROTOCOL_MIN || p.protocol > PROTOCOL_VERSION {
        let mut err = RpcError::new(
            codes::PROTOCOL_MISMATCH,
            format!(
                "protocol {} not supported (daemon speaks {PROTOCOL_MIN}..={PROTOCOL_VERSION})",
                p.protocol
            ),
        );
        err.data = Some(json!({"min": PROTOCOL_MIN, "max": PROTOCOL_VERSION}));
        return Err(err);
    }
    conn.daemon.clients.fetch_add(1, Ordering::Relaxed);
    tracing::info!(client = %p.client, version = %p.client_version, "client connected");
    conn.client = Some(p.client);
    let result = HelloResult {
        daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: PROTOCOL_VERSION,
        protocol_min: PROTOCOL_MIN,
        pid: std::process::id(),
    };
    serde_json::to_value(result).map_err(|e| RpcError::internal(e.to_string()))
}

/// Replaces any previous subscription on this connection.
async fn subscribe(conn: &mut Connection, id: u64, p: SubscribeParams) -> bool {
    if let Some(old) = conn.subscription.take() {
        old.abort();
    }
    let sub = conn.daemon.bus.subscribe(p.since_seq);
    let result = SubscribeResult {
        last_seq: sub.last_seq,
        replay_complete: sub.replay_complete,
    };
    // The reply is queued before any event, so clients see it first.
    if !conn
        .respond(id, Ok(serde_json::to_value(result).unwrap_or_default()))
        .await
    {
        return false;
    }
    let out = conn.out.clone();
    let patterns = p.topics;
    let wanted = move |topic: &str| patterns.iter().any(|p| api::topic_matches(p, topic));
    let mut live = sub.live;
    let replay = sub.replay;
    conn.subscription = Some(tokio::spawn(async move {
        let send = |event: &api::Event| {
            let msg = Message::notification(api::EVENT_NOTIFICATION, serde_json::to_value(event).unwrap_or_default());
            out.send(Frame::Json(msg.to_bytes().into()))
        };
        for event in replay.iter().filter(|e| wanted(&e.topic)) {
            if send(event).await.is_err() {
                return;
            }
        }
        loop {
            match live.recv().await {
                Ok(event) if wanted(&event.topic) => {
                    if send(&event).await.is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    // Tell the client it must refetch state.
                    let event = api::Event {
                        seq: 0,
                        topic: "events.lagged".into(),
                        data: json!({"missed": missed}),
                    };
                    if send(&event).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }));
    true
}

pub fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    let params = if params.is_null() { json!({}) } else { params };
    serde_json::from_value(params).map_err(|e| RpcError::invalid_params(e.to_string()))
}
