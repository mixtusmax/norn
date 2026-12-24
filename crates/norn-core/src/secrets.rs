//! API key storage outside SQLite (design 4.2 D8, 10.2 #5).
//!
//! Uses the OS keychain via `keyring` in normal desktop sessions. When running
//! in an isolated environment (`NORN_HOME` set, e.g. dev or tests) or when no
//! system keyring service is reachable (headless Linux, CI), falls back to a
//! private `0600` JSON file in the data directory so secrets still never enter
//! `norn.db`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const SERVICE_NAME: &str = "norn";

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("secret store io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("secret store format error: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct SecretStore {
    fallback_path: PathBuf,
    use_keyring: AtomicBool,
    file_lock: Mutex<()>,
}

impl SecretStore {
    /// Creates a store backed by the system keyring when `prefer_keyring` is
    /// true, falling back to `<data_dir>/secrets.json` (`0600`) if unavailable.
    pub fn new(data_dir: &Path, prefer_keyring: bool) -> Self {
        Self {
            fallback_path: data_dir.join("secrets.json"),
            use_keyring: AtomicBool::new(prefer_keyring),
            file_lock: Mutex::new(()),
        }
    }

    pub fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        if self.use_keyring.load(Ordering::Relaxed) {
            match keyring::Entry::new(SERVICE_NAME, key).and_then(|e| e.set_password(secret)) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::warn!(error = %e, "system keyring unavailable; falling back to 0600 secrets file");
                    self.use_keyring.store(false, Ordering::Relaxed);
                }
            }
        }
        self.file_set(key, secret)
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if self.use_keyring.load(Ordering::Relaxed) {
            match keyring::Entry::new(SERVICE_NAME, key).and_then(|e| e.get_password()) {
                Ok(v) => return Ok(Some(v)),
                Err(keyring::Error::NoEntry) => {
                    // Check file fallback too in case a key was stored before keyring came online.
                    return self.file_get(key);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "system keyring unavailable; falling back to 0600 secrets file");
                    self.use_keyring.store(false, Ordering::Relaxed);
                }
            }
        }
        self.file_get(key)
    }

    pub fn delete(&self, key: &str) -> Result<(), SecretError> {
        if self.use_keyring.load(Ordering::Relaxed) {
            match keyring::Entry::new(SERVICE_NAME, key).and_then(|e| e.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "system keyring delete failed; checking fallback file");
                    self.use_keyring.store(false, Ordering::Relaxed);
                }
            }
        }
        self.file_delete(key)
    }

    fn file_get(&self, key: &str) -> Result<Option<String>, SecretError> {
        let _g = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let map = self.read_map()?;
        Ok(map.get(key).cloned())
    }

    fn file_set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        let _g = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.read_map()?;
        map.insert(key.to_owned(), value.to_owned());
        self.write_map(&map)
    }

    fn file_delete(&self, key: &str) -> Result<(), SecretError> {
        let _g = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.fallback_path.exists() {
            return Ok(());
        }
        let mut map = self.read_map()?;
        if map.remove(key).is_some() {
            self.write_map(&map)?;
        }
        Ok(())
    }

    fn read_map(&self) -> Result<BTreeMap<String, String>, SecretError> {
        match std::fs::read_to_string(&self.fallback_path) {
            Ok(s) if !s.trim().is_empty() => Ok(serde_json::from_str(&s)?),
            Ok(_) => Ok(BTreeMap::new()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn write_map(&self, map: &BTreeMap<String, String>) -> Result<(), SecretError> {
        if let Some(dir) = self.fallback_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(map)?;
        let tmp = self.fallback_path.with_extension("json.tmp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.fallback_path)?;
        Ok(())
    }
}

/// Returns a safe, masked preview of an API key for UI display.
pub fn mask_key(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_owned();
    }
    let head_len = if chars.len() >= 18 { 6 } else { 3 };
    let head: String = chars[..head_len].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}...{tail}")
}

/// Removes any literal occurrence of `secret` from a diagnostic message.
pub fn redact(text: &str, secret: Option<&str>) -> String {
    match secret.filter(|s| s.len() >= 6) {
        Some(s) => text.replace(s, "[REDACTED]"),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_file_roundtrip_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let store = SecretStore::new(dir.path(), false);
        assert_eq!(store.get("provider:1").unwrap(), None);
        store.set("provider:1", "sk-test-secret-value-9999").unwrap();
        assert_eq!(
            store.get("provider:1").unwrap().as_deref(),
            Some("sk-test-secret-value-9999")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("secrets.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        store.delete("provider:1").unwrap();
        assert_eq!(store.get("provider:1").unwrap(), None);
    }

    #[test]
    fn masks_and_redacts() {
        assert_eq!(mask_key("short"), "••••••••");
        assert_eq!(mask_key("sk-ant-api03-abcdefgh1234"), "sk-ant...1234");
        assert_eq!(
            redact("auth failed for sk-secret-12345", Some("sk-secret-12345")),
            "auth failed for [REDACTED]"
        );
    }
}
