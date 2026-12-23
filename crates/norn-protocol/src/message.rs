//! JSON-RPC 2.0 messages. Ids are always unsigned integers in Norn.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Standard and Norn-specific error codes.
pub mod codes {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
    /// Token missing or wrong.
    pub const UNAUTHORIZED: i64 = -32001;
    /// Client and daemon protocol versions are incompatible.
    pub const PROTOCOL_MISMATCH: i64 = -32002;
    /// A request arrived before a successful `hello`.
    pub const HELLO_REQUIRED: i64 = -32003;
    /// Request failed for a domain reason (bad key, missing entity, ...).
    pub const REQUEST_FAILED: i64 = -32010;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("rpc error {code}: {message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(codes::INVALID_PARAMS, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(codes::INTERNAL_ERROR, message)
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(codes::REQUEST_FAILED, message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request { id: u64, method: String, params: Value },
    Response { id: u64, result: Result<Value, RpcError> },
    Notification { method: String, params: Value },
}

#[derive(Deserialize)]
struct Raw {
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

impl Message {
    pub fn request(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self::Request {
            id,
            method: method.into(),
            params,
        }
    }
    pub fn notification(method: impl Into<String>, params: Value) -> Self {
        Self::Notification {
            method: method.into(),
            params,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Request { id, method, params } => {
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            }
            Self::Notification { method, params } => {
                json!({"jsonrpc": "2.0", "method": method, "params": params})
            }
            Self::Response { id, result: Ok(v) } => {
                json!({"jsonrpc": "2.0", "id": id, "result": v})
            }
            Self::Response { id, result: Err(e) } => {
                json!({"jsonrpc": "2.0", "id": id, "error": e})
            }
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        // Serializing a `Value` cannot fail.
        serde_json::to_vec(&self.to_value()).unwrap_or_default()
    }

    /// Parses one message. Errors are returned as JSON-RPC errors so a server
    /// can report them back to the peer.
    pub fn parse(bytes: &[u8]) -> Result<Self, RpcError> {
        let raw: Raw = serde_json::from_slice(bytes)
            .map_err(|e| RpcError::new(codes::PARSE_ERROR, format!("invalid JSON: {e}")))?;
        if raw.jsonrpc.as_deref() != Some("2.0") {
            return Err(RpcError::new(codes::INVALID_REQUEST, "jsonrpc must be \"2.0\""));
        }
        let id = match raw.id {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) => Some(
                n.as_u64()
                    .ok_or_else(|| RpcError::new(codes::INVALID_REQUEST, "id must be an unsigned integer"))?,
            ),
            Some(_) => {
                return Err(RpcError::new(codes::INVALID_REQUEST, "id must be an unsigned integer"));
            }
        };
        match (raw.method, id) {
            (Some(method), Some(id)) => Ok(Self::Request {
                id,
                method,
                params: raw.params.unwrap_or(Value::Null),
            }),
            (Some(method), None) => Ok(Self::Notification {
                method,
                params: raw.params.unwrap_or(Value::Null),
            }),
            (None, Some(id)) => {
                let result = match (raw.result, raw.error) {
                    (_, Some(e)) => Err(e),
                    (Some(v), None) => Ok(v),
                    (None, None) => Ok(Value::Null),
                };
                Ok(Self::Response { id, result })
            }
            (None, None) => Err(RpcError::new(
                codes::INVALID_REQUEST,
                "message has neither method nor id",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_kind() {
        let msgs = [
            Message::request(7, "daemon.info", json!({})),
            Message::notification("event", json!({"seq": 1})),
            Message::Response {
                id: 7,
                result: Ok(json!({"ok": true})),
            },
            Message::Response {
                id: 8,
                result: Err(RpcError::failed("nope")),
            },
        ];
        for m in msgs {
            assert_eq!(Message::parse(&m.to_bytes()).unwrap(), m);
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(Message::parse(b"{").unwrap_err().code, codes::PARSE_ERROR);
        assert_eq!(
            Message::parse(br#"{"id":1,"method":"x"}"#).unwrap_err().code,
            codes::INVALID_REQUEST
        );
        assert_eq!(
            Message::parse(br#"{"jsonrpc":"2.0","id":"a","method":"x"}"#)
                .unwrap_err()
                .code,
            codes::INVALID_REQUEST
        );
    }
}
