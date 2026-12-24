//! Norn domain logic. M0 holds storage and settings; projects, workspaces,
//! sessions and providers arrive in later milestones.

pub mod accounts;
pub mod config_writer;
pub mod db;
pub mod git;
pub mod git_review;
pub mod jsonc_edit;
pub mod presets;
pub mod provider_http;
pub mod provider_store;
pub mod review;
pub mod secrets;
pub mod settings;
pub mod store;
pub mod usage;

pub use db::{Db, DbError};

/// Current Unix time in milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
