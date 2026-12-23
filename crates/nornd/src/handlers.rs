//! Request handlers for authenticated clients.

use norn_core::DbError;
use norn_protocol::RpcError;
use norn_protocol::api::{DaemonInfo, SettingsChanged, SettingsGetParams, SettingsSetParams, methods, topics};
use norn_protocol::message::codes;
use serde_json::Value;

use crate::server::{Daemon, parse};

pub async fn dispatch(daemon: &Daemon, method: &str, params: Value) -> Result<Value, RpcError> {
    match method {
        methods::PING => Ok(Value::String("pong".into())),
        methods::DAEMON_INFO => to_value(daemon_info(daemon)),
        methods::SETTINGS_GET => {
            let p: SettingsGetParams = parse(params)?;
            match p.key {
                Some(key) => Ok(daemon.db.setting(&key).map_err(db_error)?.unwrap_or(Value::Null)),
                None => Ok(Value::Object(daemon.db.settings().map_err(db_error)?)),
            }
        }
        methods::SETTINGS_SET => {
            let p: SettingsSetParams = parse(params)?;
            if daemon.db.set_setting(&p.key, &p.value).map_err(db_error)? {
                let changed = SettingsChanged {
                    key: p.key,
                    value: p.value,
                };
                daemon.bus.publish(topics::SETTINGS_CHANGED, to_value(changed)?);
            }
            Ok(Value::Null)
        }
        _ => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method {method:?}"),
        )),
    }
}

fn daemon_info(d: &Daemon) -> DaemonInfo {
    DaemonInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: norn_protocol::PROTOCOL_VERSION,
        pid: std::process::id(),
        started_at_ms: d.started_at_ms,
        uptime_ms: d.uptime_ms(),
        clients: d.clients(),
        data_dir: d.paths.data_dir.display().to_string(),
        socket_path: d.paths.socket().display().to_string(),
    }
}

fn to_value<T: serde::Serialize>(v: T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::internal(e.to_string()))
}

fn db_error(e: DbError) -> RpcError {
    match e {
        DbError::Invalid(msg) => RpcError::invalid_params(msg),
        other => {
            tracing::error!(error = %other, "database error");
            RpcError::internal("database error")
        }
    }
}
