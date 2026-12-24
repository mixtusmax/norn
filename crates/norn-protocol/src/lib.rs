//! Norn wire protocol.
//!
//! Transport: a byte stream (Unix socket locally) carrying length-prefixed frames.
//! JSON frames carry JSON-RPC 2.0 messages; terminal frames carry raw PTY bytes.
//! See `docs/design.md` section 5.

pub mod api;
pub mod frame;
pub mod message;
pub mod model;
pub mod paths;
pub mod providers;
pub mod review;

pub use frame::{Frame, FrameError, read_frame, write_frame};
pub use message::{Message, RpcError};

/// Current protocol version. Bump only for incompatible changes.
pub const PROTOCOL_VERSION: u32 = 1;
/// Oldest protocol version this build can still talk to.
pub const PROTOCOL_MIN: u32 = 1;
