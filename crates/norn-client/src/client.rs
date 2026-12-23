use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use norn_protocol::api::{self, Event, HelloParams, HelloResult, methods};
use norn_protocol::model::{self, TerminalAttachParams, TerminalAttachResult, TerminalIdParams};
use norn_protocol::paths::NornPaths;
use norn_protocol::{Frame, Message, PROTOCOL_VERSION, RpcError, read_frame, write_frame};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, watch};

use crate::ClientError;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;
type Routes = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<Bytes>>>>;

/// Output of one attached terminal: a snapshot first, then live bytes.
/// Ends when the terminal is detached or the connection closes.
pub type TerminalStream = mpsc::UnboundedReceiver<Bytes>;

/// Events pushed by the daemon after `events.subscribe`. Ends when the
/// connection closes.
pub type EventStream = mpsc::UnboundedReceiver<Event>;

/// A connection to nornd. Cheap to clone; all clones share the connection.
#[derive(Clone)]
pub struct Client {
    out: mpsc::Sender<Frame>,
    pending: Pending,
    routes: Routes,
    next_id: Arc<AtomicU64>,
    closed: watch::Receiver<bool>,
    hello: HelloResult,
}

impl Client {
    /// Connects, authenticates with the token file, and returns the client
    /// with its event stream.
    pub async fn connect(
        paths: &NornPaths,
        client_kind: &str,
        client_version: &str,
    ) -> Result<(Self, EventStream), ClientError> {
        Self::connect_to(&paths.socket(), &paths.token_file(), client_kind, client_version).await
    }

    /// Connects to an explicit socket and token file (as given to agent
    /// processes in `NORN_SOCKET` / `NORN_TOKEN_FILE`).
    pub async fn connect_to(
        socket: &std::path::Path,
        token_file: &std::path::Path,
        client_kind: &str,
        client_version: &str,
    ) -> Result<(Self, EventStream), ClientError> {
        let token = std::fs::read_to_string(token_file).map_err(|source| ClientError::Token {
            path: token_file.display().to_string(),
            source,
        })?;
        let stream = UnixStream::connect(socket)
            .await
            .map_err(|source| ClientError::Connect {
                path: socket.display().to_string(),
                source,
            })?;
        let (client, events) = Self::start(stream);
        let params = HelloParams {
            client: client_kind.to_owned(),
            client_version: client_version.to_owned(),
            protocol: PROTOCOL_VERSION,
            token: token.trim().to_owned(),
        };
        let hello: HelloResult = client.call(methods::HELLO, params).await?;
        Ok((Self { hello, ..client }, events))
    }

    fn start(stream: UnixStream) -> (Self, EventStream) {
        let (mut rd, mut wr) = stream.into_split();
        let (out_tx, mut out_rx) = mpsc::channel::<Frame>(256);
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (closed_tx, closed_rx) = watch::channel(false);
        let pending: Pending = Arc::default();

        tokio::spawn(async move {
            while let Some(frame) = out_rx.recv().await {
                if write_frame(&mut wr, &frame).await.is_err() {
                    break;
                }
            }
        });

        let routes: Routes = Arc::default();
        let reader_pending = pending.clone();
        let reader_routes = routes.clone();
        tokio::spawn(async move {
            loop {
                let bytes = match read_frame(&mut rd).await {
                    Ok(Some(Frame::Json(b))) => b,
                    Ok(Some(Frame::Terminal { terminal_id, data })) => {
                        let mut routes = reader_routes.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(tx) = routes.get(&terminal_id)
                            && tx.send(data).is_err()
                        {
                            routes.remove(&terminal_id);
                        }
                        continue;
                    }
                    Ok(None) | Err(_) => break,
                };
                match Message::parse(&bytes) {
                    Ok(Message::Response { id, result }) => {
                        let waiter = reader_pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                        if let Some(waiter) = waiter {
                            let _ = waiter.send(result);
                        }
                    }
                    Ok(Message::Notification { method, params }) if method == api::EVENT_NOTIFICATION => {
                        match serde_json::from_value::<Event>(params) {
                            Ok(event) => {
                                let _ = event_tx.send(event);
                            }
                            Err(e) => tracing::warn!(error = %e, "malformed event"),
                        }
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "malformed message from daemon"),
                }
            }
            // Fail every outstanding request.
            reader_pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
            reader_routes.lock().unwrap_or_else(|e| e.into_inner()).clear();
            let _ = closed_tx.send(true);
        });

        let client = Self {
            out: out_tx,
            pending,
            routes,
            next_id: Arc::new(AtomicU64::new(1)),
            closed: closed_rx,
            hello: HelloResult {
                daemon_version: String::new(),
                protocol: 0,
                protocol_min: 0,
                pid: 0,
            },
        };
        (client, event_rx)
    }

    /// What the daemon said during the handshake.
    pub fn hello(&self) -> &HelloResult {
        &self.hello
    }

    pub async fn call<T: DeserializeOwned>(&self, method: &str, params: impl Serialize) -> Result<T, ClientError> {
        self.call_with_timeout(method, params, DEFAULT_TIMEOUT).await
    }

    pub async fn call_with_timeout<T: DeserializeOwned>(
        &self,
        method: &str,
        params: impl Serialize,
        timeout: Duration,
    ) -> Result<T, ClientError> {
        let params = serde_json::to_value(params).map_err(|e| ClientError::Decode(e.to_string()))?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let msg = Message::request(id, method, params);
        if self.out.send(Frame::Json(msg.to_bytes().into())).await.is_err() {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            return Err(ClientError::Closed);
        }
        let result = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result?,
            Ok(Err(_)) => return Err(ClientError::Closed),
            Err(_) => {
                self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                return Err(ClientError::Timeout(method.to_owned()));
            }
        };
        serde_json::from_value(result).map_err(|e| ClientError::Decode(e.to_string()))
    }

    /// Attaches to a terminal at the given size. The stream starts with a
    /// snapshot of the screen; write it to a fresh emulator of that size.
    pub async fn attach_terminal(
        &self,
        terminal_id: u64,
        cols: u16,
        rows: u16,
    ) -> Result<(TerminalAttachResult, TerminalStream), ClientError> {
        let (tx, rx) = mpsc::unbounded_channel();
        // Route before asking, so the snapshot frame cannot arrive unrouted.
        self.routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(terminal_id, tx);
        let params = TerminalAttachParams {
            terminal_id,
            cols,
            rows,
        };
        match self.call(model::methods::TERMINAL_ATTACH, params).await {
            Ok(info) => Ok((info, rx)),
            Err(e) => {
                self.routes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&terminal_id);
                Err(e)
            }
        }
    }

    pub async fn detach_terminal(&self, terminal_id: u64) -> Result<(), ClientError> {
        self.routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&terminal_id);
        self.call::<Value>(model::methods::TERMINAL_DETACH, TerminalIdParams { terminal_id })
            .await?;
        Ok(())
    }

    /// Sends keyboard input (or pasted text) to a terminal.
    pub async fn write_terminal(&self, terminal_id: u64, data: impl Into<Bytes>) -> Result<(), ClientError> {
        self.out
            .send(Frame::Terminal {
                terminal_id,
                data: data.into(),
            })
            .await
            .map_err(|_| ClientError::Closed)
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Resolves when the connection is gone.
    pub async fn closed(&self) {
        let mut rx = self.closed.clone();
        let _ = rx.wait_for(|c| *c).await;
    }
}
