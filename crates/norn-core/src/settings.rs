//! Flat key/value settings stored as JSON.

use rusqlite::OptionalExtension;
use serde_json::{Map, Value};

use crate::{Db, DbError};

const MAX_KEY_LEN: usize = 200;

/// Keys are dotted identifiers: `ui.theme`, `terminal.scrollback`.
pub fn validate_key(key: &str) -> Result<(), DbError> {
    let ok = !key.is_empty()
        && key.len() <= MAX_KEY_LEN
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !key.starts_with('.')
        && !key.ends_with('.');
    if ok {
        Ok(())
    } else {
        Err(DbError::Invalid(format!(
            "invalid setting key {key:?}: use letters, digits, '.', '_' or '-'"
        )))
    }
}

impl Db {
    pub fn setting(&self, key: &str) -> Result<Option<Value>, DbError> {
        validate_key(key)?;
        let raw: Option<String> = self
            .conn()
            .query_row("SELECT value_json FROM setting WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(|e| DbError::Invalid(e.to_string())))
            .transpose()
    }

    pub fn settings(&self) -> Result<Map<String, Value>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value_json FROM setting ORDER BY key")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Map::new();
        for row in rows {
            let (k, v) = row?;
            match serde_json::from_str(&v) {
                Ok(v) => {
                    out.insert(k, v);
                }
                Err(e) => tracing::warn!(key = %k, error = %e, "skipping unreadable setting"),
            }
        }
        Ok(out)
    }

    /// Sets a value; `null` deletes the key. Returns true if anything changed.
    pub fn set_setting(&self, key: &str, value: &Value) -> Result<bool, DbError> {
        validate_key(key)?;
        let conn = self.conn();
        if value.is_null() {
            return Ok(conn.execute("DELETE FROM setting WHERE key = ?1", [key])? > 0);
        }
        let json = serde_json::to_string(value).map_err(|e| DbError::Invalid(e.to_string()))?;
        let changed = conn.execute(
            "INSERT INTO setting (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json,
                                            updated_at = excluded.updated_at
             WHERE setting.value_json IS NOT excluded.value_json",
            (key, &json, crate::now_ms()),
        )?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn set_get_delete() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.setting("ui.theme").unwrap(), None);
        assert!(db.set_setting("ui.theme", &json!("dark")).unwrap());
        assert!(
            !db.set_setting("ui.theme", &json!("dark")).unwrap(),
            "same value is not a change"
        );
        assert_eq!(db.setting("ui.theme").unwrap(), Some(json!("dark")));
        assert!(db.set_setting("terminal.scrollback", &json!(10000)).unwrap());
        assert_eq!(db.settings().unwrap().len(), 2);
        assert!(db.set_setting("ui.theme", &Value::Null).unwrap());
        assert_eq!(db.setting("ui.theme").unwrap(), None);
    }

    #[test]
    fn rejects_bad_keys() {
        for k in ["", ".a", "a.", "a b", "ключ", &"x".repeat(201)] {
            assert!(validate_key(k).is_err(), "{k:?} should be rejected");
        }
        assert!(validate_key("ui.theme-mode_2").is_ok());
    }
}
