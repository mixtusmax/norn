//! Method names and their parameter / result types.
//!
//! Every type here derives `TS`; `cargo test -p norn-protocol export_bindings`
//! (or `just gen-types`) writes them to `apps/desktop/src/generated/`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

/// Method names, `domain.action`.
pub mod methods {
    pub const HELLO: &str = "hello";
    pub const PING: &str = "ping";
    pub const DAEMON_INFO: &str = "daemon.info";
    pub const DAEMON_SHUTDOWN: &str = "daemon.shutdown";
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    pub const SETTINGS_GET: &str = "settings.get";
    pub const SETTINGS_SET: &str = "settings.set";
}

/// Notification method used for every pushed event.
pub const EVENT_NOTIFICATION: &str = "event";

/// Event topics.
pub mod topics {
    pub const SETTINGS_CHANGED: &str = "settings.changed";
    pub const DAEMON_SHUTDOWN: &str = "daemon.shutdown";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct HelloParams {
    /// Kind of client, e.g. `desktop` or `cli`.
    pub client: String,
    pub client_version: String,
    /// Protocol version the client speaks.
    pub protocol: u32,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct HelloResult {
    pub daemon_version: String,
    pub protocol: u32,
    pub protocol_min: u32,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct DaemonInfo {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
    /// Unix time in milliseconds.
    #[ts(type = "number")]
    pub started_at_ms: i64,
    #[ts(type = "number")]
    pub uptime_ms: u64,
    pub clients: u32,
    pub data_dir: String,
    pub socket_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Event {
    /// Strictly increasing per daemon run.
    #[ts(type = "number")]
    pub seq: u64,
    pub topic: String,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SubscribeParams {
    /// Topic patterns: an exact topic, a prefix ending in `.*`, or `*` for all.
    pub topics: Vec<String>,
    /// Replay buffered events with `seq` greater than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub since_seq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SubscribeResult {
    /// Seq of the newest event at subscription time.
    #[ts(type = "number")]
    pub last_seq: u64,
    /// False when `sinceSeq` was older than the replay buffer: the client
    /// missed events and should refetch full state.
    pub replay_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SettingsGetParams {
    /// One key, or every setting when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
}

/// Settings as a flat `key -> JSON value` map.
pub type SettingsMap = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SettingsSetParams {
    pub key: String,
    /// `null` deletes the key.
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct SettingsChanged {
    pub key: String,
    pub value: Value,
}

/// Returns true when `topic` matches `pattern` (`*`, `prefix.*`, or exact).
pub fn topic_matches(pattern: &str, topic: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix(".*") {
        Some(prefix) => {
            topic.len() > prefix.len() && topic.starts_with(prefix) && topic.as_bytes()[prefix.len()] == b'.'
        }
        None => pattern == topic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_patterns() {
        assert!(topic_matches("*", "settings.changed"));
        assert!(topic_matches("settings.*", "settings.changed"));
        assert!(!topic_matches("settings.*", "settingsx.changed"));
        assert!(!topic_matches("settings.*", "settings"));
        assert!(topic_matches("settings.changed", "settings.changed"));
        assert!(!topic_matches("settings.changed", "settings.removed"));
    }
}
