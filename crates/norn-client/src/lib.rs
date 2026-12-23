//! Client for nornd.
//!
//! ```no_run
//! # async fn demo() -> Result<(), norn_client::ClientError> {
//! use norn_client::{Client, ensure_daemon};
//! use norn_protocol::paths::NornPaths;
//! let paths = NornPaths::resolve();
//! ensure_daemon(&paths, None).await?;
//! let (client, mut events) = Client::connect(&paths, "cli", "0.1.0").await?;
//! let info: serde_json::Value = client.call("daemon.info", serde_json::json!({})).await?;
//! # Ok(()) }
//! ```

#[cfg(unix)]
mod client;
#[cfg(unix)]
mod spawn;

#[cfg(unix)]
pub use client::{Client, EventStream, TerminalStream};
#[cfg(unix)]
pub use spawn::{DaemonStart, ensure_daemon, find_daemon_binary};

use norn_protocol::RpcError;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("cannot reach nornd at {path}: {source}")]
    Connect { path: String, source: std::io::Error },
    #[error("cannot read token file {path}: {source}")]
    Token { path: String, source: std::io::Error },
    #[error("{0}")]
    Rpc(#[from] RpcError),
    #[error("connection to nornd closed")]
    Closed,
    #[error("request {0} timed out")]
    Timeout(String),
    #[error("unexpected response: {0}")]
    Decode(String),
    #[error("cannot start nornd: {0}")]
    Spawn(String),
}
