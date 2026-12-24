//! Multi-official-account isolation and seamless credential switching for
//! Claude Code (`CLAUDE_CONFIG_DIR`) and Codex (`CODEX_HOME`).
//!
//! Each `official-oauth` provider owns a private directory under
//! `<data_dir>/accounts/<agent>/<provider_id>` (mode `0700`):
//! - Inside Norn, sessions run with `CLAUDE_CONFIG_DIR` / `CODEX_HOME` pointed
//!   at that account's directory, so multiple official accounts and relays can
//!   run in parallel with zero token conflicts.
//! - Shared non-credential directories (`skills`, `plugins`, `keybindings.json`,
//!   etc.) are symlinked from the user's primary config directory so extensions
//!   and preferences stay shared.
//! - When applying an official account globally (`profile.apply`), Norn saves
//!   back any refreshed credentials from the previously active official account
//!   before swapping credentials into the primary CLI directory (with backups).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use norn_protocol::model::AgentKind;
use norn_protocol::providers::ApiStyle;
use serde_json::{Value, json};

use crate::config_writer::{ConfigError, claude_config_dir, codex_home_dir, sha256_hex};
use crate::{Db, jsonc_edit};

const VERIFIED_MARKER: &str = ".norn-oauth-verified.json";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountStatus {
    pub logged_in: bool,
    pub label: Option<String>,
}

/// Maps a provider's API style to the agent that owns its OAuth account.
pub fn agent_for_style(style: ApiStyle) -> Option<AgentKind> {
    match style {
        ApiStyle::Anthropic => Some(AgentKind::ClaudeCode),
        ApiStyle::OpenaiResponses | ApiStyle::OpenaiChat => Some(AgentKind::Codex),
        ApiStyle::Gemini => None,
    }
}

/// Returns the managed isolated directory for an official OAuth account.
pub fn account_dir(data_dir: &Path, agent: AgentKind, provider_id: &str) -> PathBuf {
    data_dir.join("accounts").join(agent.as_str()).join(provider_id)
}

/// Prepares the isolated directory for an official account, symlinking shared
/// user extensions (`skills`, `plugins`, etc.) and creating a clean, relay-free
/// base config file if none exists yet.
pub fn ensure_account_dir(
    data_dir: &Path,
    env: &BTreeMap<String, String>,
    agent: AgentKind,
    provider_id: &str,
) -> Result<PathBuf, ConfigError> {
    let dir = account_dir(data_dir, agent, provider_id);
    std::fs::create_dir_all(&dir).map_err(|source| ConfigError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }

    match agent {
        AgentKind::ClaudeCode => {
            if let Some(primary) = claude_config_dir(env)
                && primary != dir
            {
                for item in ["skills", "plugins", "commands", "agents", "keybindings.json", "ide"] {
                    symlink_if_missing(&primary.join(item), &dir.join(item));
                }
                let isolated_settings = dir.join("settings.json");
                if !isolated_settings.exists() {
                    let src = primary.join("settings.json");
                    let base = std::fs::read_to_string(&src).unwrap_or_else(|_| "{\n}\n".into());
                    let cleaned = strip_claude_relay_fields(&base).unwrap_or_else(|_| "{\n}\n".into());
                    write_private_file(&isolated_settings, cleaned.as_bytes())?;
                }
            }
        }
        AgentKind::Codex => {
            if let Some(primary) = codex_home_dir(env)
                && primary != dir
            {
                for item in ["skills", "plugins", "hooks.json", "rules"] {
                    symlink_if_missing(&primary.join(item), &dir.join(item));
                }
                let isolated_cfg = dir.join("config.toml");
                if !isolated_cfg.exists() {
                    let src = primary.join("config.toml");
                    let base = std::fs::read_to_string(&src).unwrap_or_default();
                    let cleaned = strip_codex_relay_fields(&base).unwrap_or_default();
                    write_private_file(&isolated_cfg, cleaned.as_bytes())?;
                }
            }
        }
        AgentKind::Shell => {}
    }

    Ok(dir)
}

/// Inspects `dir` for local OAuth credentials and non-secret account email/label.
pub fn probe_account(agent: AgentKind, dir: &Path) -> AccountStatus {
    let marker = read_verified_marker(dir);
    match agent {
        AgentKind::ClaudeCode => {
            let mut logged_in = false;
            let mut label = None;

            if let Ok(text) = std::fs::read_to_string(dir.join(".credentials.json"))
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && claude_creds_present(&v)
            {
                logged_in = true;
            }
            if let Ok(text) = std::fs::read_to_string(dir.join(".claude.json"))
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && let Some(oa) = v.get("oauthAccount").and_then(Value::as_object)
            {
                logged_in = true;
                label = oa
                    .get("emailAddress")
                    .or_else(|| oa.get("displayName"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            if let Some(m) = marker {
                logged_in = logged_in || m.logged_in;
                if label.is_none() {
                    label = m.label;
                }
            }
            AccountStatus { logged_in, label }
        }
        AgentKind::Codex => {
            if let Ok(text) = std::fs::read_to_string(dir.join("auth.json"))
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && codex_oauth_present(&v)
            {
                let label = extract_codex_email(&v).or_else(|| marker.and_then(|m| m.label));
                return AccountStatus { logged_in: true, label };
            }
            marker.unwrap_or_default()
        }
        AgentKind::Shell => AccountStatus::default(),
    }
}

/// Records non-secret verification status discovered via `claude auth status`
/// or `codex login status` (important when credentials live in OS keyring).
pub fn write_verified_marker(dir: &Path, status: &AccountStatus) {
    let path = dir.join(VERIFIED_MARKER);
    if !status.logged_in {
        let _ = std::fs::remove_file(path);
        return;
    }
    let body = json!({
        "loggedIn": true,
        "label": status.label,
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&body) {
        let _ = write_private_file(&path, &bytes);
    }
}

fn read_verified_marker(dir: &Path) -> Option<AccountStatus> {
    let text = std::fs::read_to_string(dir.join(VERIFIED_MARKER)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let logged_in = v.get("loggedIn").and_then(Value::as_bool).unwrap_or(false);
    let label = v.get("label").and_then(Value::as_str).map(str::to_owned);
    Some(AccountStatus { logged_in, label })
}

/// Copies the user's current primary CLI OAuth credentials into the isolated
/// account directory so an already-signed-in account can be imported in 1 click.
pub fn import_from_primary(
    data_dir: &Path,
    env: &BTreeMap<String, String>,
    agent: AgentKind,
    provider_id: &str,
) -> Result<AccountStatus, ConfigError> {
    let dir = ensure_account_dir(data_dir, env, agent, provider_id)?;
    match agent {
        AgentKind::ClaudeCode => {
            let primary = claude_config_dir(env)
                .ok_or_else(|| ConfigError::Invalid("cannot determine Claude Code config directory".into()))?;
            let mut imported = false;
            let src_creds = primary.join(".credentials.json");
            if src_creds.is_file() {
                let bytes = std::fs::read(&src_creds).map_err(|source| ConfigError::Io {
                    path: src_creds.display().to_string(),
                    source,
                })?;
                write_private_file(&dir.join(".credentials.json"), &bytes)?;
                imported = true;
            }
            // Claude Code stores `oauthAccount` in `~/.claude.json` (or `<CLAUDE_CONFIG_DIR>/.claude.json`).
            if let Some(oa) = read_primary_claude_oauth_account(env, &primary) {
                write_claude_oauth_account(&dir.join(".claude.json"), &oa)?;
                imported = true;
            }
            if !imported {
                return Err(ConfigError::Invalid(
                    "no local Claude Code OAuth credentials found to import; use Login to sign in instead".into(),
                ));
            }
            Ok(probe_account(agent, &dir))
        }
        AgentKind::Codex => {
            let primary = codex_home_dir(env)
                .ok_or_else(|| ConfigError::Invalid("cannot determine Codex config directory".into()))?;
            let src = primary.join("auth.json");
            let text = std::fs::read_to_string(&src).map_err(|_| {
                ConfigError::Invalid("no ~/.codex/auth.json found to import; use Login to sign in instead".into())
            })?;
            let v: Value = serde_json::from_str(&text)
                .map_err(|e| ConfigError::Invalid(format!("invalid Codex auth.json: {e}")))?;
            if !codex_oauth_present(&v) {
                return Err(ConfigError::Invalid(
                    "~/.codex/auth.json does not contain a ChatGPT OAuth session; use Login to sign in".into(),
                ));
            }
            write_private_file(&dir.join("auth.json"), text.as_bytes())?;
            Ok(probe_account(agent, &dir))
        }
        AgentKind::Shell => Err(ConfigError::Invalid("shell does not support accounts".into())),
    }
}

/// Saves back any refreshed global credentials to the previously active
/// official account, so OAuth refresh token rotations are never lost.
pub fn save_back_global_credentials(
    db: &Db,
    data_dir: &Path,
    env: &BTreeMap<String, String>,
    agent: AgentKind,
    next_provider_id: Option<&str>,
) {
    let key = format!("accounts.{}.global_provider_id", agent.as_str());
    let Ok(Some(Value::String(prev_id))) = db.setting(&key) else {
        return;
    };
    if next_provider_id == Some(prev_id.as_str()) {
        return;
    }
    let prev_dir = account_dir(data_dir, agent, &prev_id);
    if !prev_dir.is_dir() {
        return;
    }
    match agent {
        AgentKind::ClaudeCode => {
            if let Some(primary) = claude_config_dir(env) {
                let src = primary.join(".credentials.json");
                if let Ok(bytes) = std::fs::read(&src) {
                    let _ = write_private_file(&prev_dir.join(".credentials.json"), &bytes);
                }
                if let Some(oa) = read_primary_claude_oauth_account(env, &primary) {
                    let _ = write_claude_oauth_account(&prev_dir.join(".claude.json"), &oa);
                }
            }
        }
        AgentKind::Codex => {
            if let Some(primary) = codex_home_dir(env) {
                let src = primary.join("auth.json");
                if let Ok(text) = std::fs::read_to_string(&src)
                    && let Ok(v) = serde_json::from_str::<Value>(&text)
                    && codex_oauth_present(&v)
                {
                    let _ = write_private_file(&prev_dir.join("auth.json"), text.as_bytes());
                }
            }
        }
        AgentKind::Shell => {}
    }
}

/// Syncs `provider_id`'s isolated credentials into the user's primary CLI
/// directory (creating a backup first) so external terminals also use this
/// official account. Returns `(path, backup_id)` if a credential file was updated.
pub fn sync_to_global(
    db: &Db,
    data_dir: &Path,
    env: &BTreeMap<String, String>,
    agent: AgentKind,
    provider_id: &str,
    reason: &str,
) -> Result<Option<(String, Option<String>)>, ConfigError> {
    save_back_global_credentials(db, data_dir, env, agent, Some(provider_id));
    let src_dir = account_dir(data_dir, agent, provider_id);
    let key = format!("accounts.{}.global_provider_id", agent.as_str());
    let _ = db.set_setting(&key, &Value::String(provider_id.to_owned()));

    match agent {
        AgentKind::ClaudeCode => {
            let Some(primary) = claude_config_dir(env) else {
                return Ok(None);
            };
            let src_creds = src_dir.join(".credentials.json");
            let mut result = None;
            if src_creds.is_file() {
                let bytes = std::fs::read(&src_creds).map_err(|source| ConfigError::Io {
                    path: src_creds.display().to_string(),
                    source,
                })?;
                let dst = primary.join(".credentials.json");
                let backup_id = backup_and_write_bytes(db, agent, &dst, &bytes, reason)?;
                result = Some((dst.display().to_string(), backup_id));
            }
            if let Ok(text) = std::fs::read_to_string(src_dir.join(".claude.json"))
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && let Some(oa) = v.get("oauthAccount")
                && let Some(dst_claude_json) = primary_claude_json_path(env, &primary)
            {
                let _ = write_claude_oauth_account(&dst_claude_json, oa);
            }
            Ok(result)
        }
        AgentKind::Codex => {
            let Some(primary) = codex_home_dir(env) else {
                return Ok(None);
            };
            let src_auth = src_dir.join("auth.json");
            if !src_auth.is_file() {
                return Ok(None);
            }
            let bytes = std::fs::read(&src_auth).map_err(|source| ConfigError::Io {
                path: src_auth.display().to_string(),
                source,
            })?;
            let dst = primary.join("auth.json");
            let backup_id = backup_and_write_bytes(db, agent, &dst, &bytes, reason)?;
            Ok(Some((dst.display().to_string(), backup_id)))
        }
        AgentKind::Shell => Ok(None),
    }
}

/// Removes local OAuth credentials from an isolated account directory.
pub fn clear_account_credentials(data_dir: &Path, agent: AgentKind, provider_id: &str) {
    let dir = account_dir(data_dir, agent, provider_id);
    let _ = std::fs::remove_file(dir.join(VERIFIED_MARKER));
    match agent {
        AgentKind::ClaudeCode => {
            let _ = std::fs::remove_file(dir.join(".credentials.json"));
            let cj = dir.join(".claude.json");
            if let Ok(text) = std::fs::read_to_string(&cj)
                && let Ok(cleaned) = jsonc_edit::remove_key(&text, &["oauthAccount"])
            {
                let _ = write_private_file(&cj, cleaned.as_bytes());
            }
        }
        AgentKind::Codex => {
            let _ = std::fs::remove_file(dir.join("auth.json"));
        }
        AgentKind::Shell => {}
    }
}

/// Removes the entire managed directory when deleting an OAuth provider.
pub fn delete_account_dir(data_dir: &Path, agent: AgentKind, provider_id: &str) {
    let dir = account_dir(data_dir, agent, provider_id);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Parses an email address out of CLI status output (e.g. `claude auth status`
/// or `codex login status`), if present.
pub fn extract_email_from_text(text: &str) -> Option<String> {
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | ',' | ';'))
    {
        if let Some((local, domain)) = token.split_once('@')
            && !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
        {
            return Some(token.to_owned());
        }
    }
    None
}

// ------------------------------------------------------------ internal helpers

fn claude_creds_present(v: &Value) -> bool {
    if let Some(oauth) = v.get("claudeAiOauth").and_then(Value::as_object) {
        return oauth
            .get("accessToken")
            .or_else(|| oauth.get("refreshToken"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    }
    v.get("accessToken")
        .or_else(|| v.get("refreshToken"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn codex_oauth_present(v: &Value) -> bool {
    let Some(tokens) = v.get("tokens").and_then(Value::as_object) else {
        return false;
    };
    tokens
        .get("access_token")
        .or_else(|| tokens.get("refresh_token"))
        .or_else(|| tokens.get("id_token"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn extract_codex_email(v: &Value) -> Option<String> {
    let id_token = v.get("tokens")?.get("id_token")?.as_str()?;
    let payload_b64 = id_token.split('.').nth(1)?;
    let decoded = decode_base64url(payload_b64)?;
    let claims: Value = serde_json::from_slice(&decoded).ok()?;
    claims
        .get("email")
        .or_else(|| {
            claims
                .get("https://api.openai.com/profile")
                .and_then(|p| p.get("email"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn primary_claude_json_path(env: &BTreeMap<String, String>, primary_dir: &Path) -> Option<PathBuf> {
    if env.get("CLAUDE_CONFIG_DIR").is_some_and(|s| !s.trim().is_empty()) {
        Some(primary_dir.join(".claude.json"))
    } else {
        env.get("HOME").map(|h| Path::new(h).join(".claude.json"))
    }
}

fn read_primary_claude_oauth_account(env: &BTreeMap<String, String>, primary_dir: &Path) -> Option<Value> {
    let path = primary_claude_json_path(env, primary_dir)?;
    let text = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("oauthAccount").filter(|o| o.is_object()).cloned()
}

fn write_claude_oauth_account(path: &Path, oa: &Value) -> Result<(), ConfigError> {
    let mut root: serde_json::Map<String, Value> = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    root.insert("oauthAccount".into(), oa.clone());
    let bytes = serde_json::to_vec_pretty(&Value::Object(root)).map_err(|e| ConfigError::Invalid(e.to_string()))?;
    write_private_file(path, &bytes)
}

fn strip_claude_relay_fields(src: &str) -> Result<String, jsonc_edit::JsoncError> {
    let s = jsonc_edit::remove_key(src, &["env", "ANTHROPIC_BASE_URL"])?;
    let s = jsonc_edit::remove_key(&s, &["env", "ANTHROPIC_AUTH_TOKEN"])?;
    jsonc_edit::remove_key(&s, &["env", "ANTHROPIC_API_KEY"])
}

fn strip_codex_relay_fields(src: &str) -> Result<String, toml_edit::TomlError> {
    let mut doc = src.parse::<toml_edit::DocumentMut>()?;
    doc.remove("model_provider");
    if let Some(mp) = doc.get_mut("model_providers").and_then(|i| i.as_table_mut()) {
        mp.remove("norn");
    }
    Ok(doc.to_string())
}

fn backup_and_write_bytes(
    db: &Db,
    agent: AgentKind,
    dst: &Path,
    bytes: &[u8],
    reason: &str,
) -> Result<Option<String>, ConfigError> {
    let (existed, orig) = match std::fs::read(dst) {
        Ok(b) => (true, b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, Vec::new()),
        Err(source) => {
            return Err(ConfigError::Io {
                path: dst.display().to_string(),
                source,
            });
        }
    };
    if existed && orig == bytes {
        return Ok(None);
    }
    let bak = db.insert_backup(
        agent,
        &dst.display().to_string(),
        existed,
        &orig,
        &sha256_hex(&orig),
        reason,
    )?;
    write_private_file(dst, bytes)?;
    Ok(Some(bak.id))
}

fn write_private_file(path: &Path, content: &[u8]) -> Result<(), ConfigError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|source| ConfigError::Io {
            path: dir.display().to_string(),
            source,
        })?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let tmp = path
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".{name}.norn.{}.tmp", crate::store::new_id()));
    let io_err = |p: &Path, source: std::io::Error| ConfigError::Io {
        path: p.display().to_string(),
        source,
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| io_err(&tmp, e))?;
        f.write_all(content).map_err(|e| io_err(&tmp, e))?;
        f.sync_all().map_err(|e| io_err(&tmp, e))?;
    }
    #[cfg(not(unix))]
    {
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)
            .map_err(|e| io_err(&tmp, e))?;
        f.write_all(content).map_err(|e| io_err(&tmp, e))?;
        f.sync_all().map_err(|e| io_err(&tmp, e))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| io_err(path, e))?;
    Ok(())
}

fn symlink_if_missing(src: &Path, dst: &Path) {
    if !src.exists() || dst.exists() || dst.symlink_metadata().is_ok() {
        return;
    }
    #[cfg(unix)]
    {
        let _ = std::os::unix::fs::symlink(src, dst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jwt(email: &str) -> String {
        // Minimal base64url encoder for test fixture.
        fn b64url(s: &[u8]) -> String {
            const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut out = String::new();
            for chunk in s.chunks(3) {
                let b0 = chunk[0];
                let b1 = *chunk.get(1).unwrap_or(&0);
                let b2 = *chunk.get(2).unwrap_or(&0);
                out.push(T[(b0 >> 2) as usize] as char);
                out.push(T[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
                if chunk.len() > 1 {
                    out.push(T[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char);
                }
                if chunk.len() > 2 {
                    out.push(T[(b2 & 63) as usize] as char);
                }
            }
            out
        }
        let h = b64url(br#"{"alg":"none"}"#);
        let p = b64url(format!(r#"{{"email":"{email}"}}"#).as_bytes());
        format!("{h}.{p}.sig")
    }

    #[test]
    fn multi_codex_accounts_swap_and_save_back_refreshed_tokens() {
        let db = Db::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let codex_home = tmp.path().join("codex-home");
        std::fs::create_dir_all(&codex_home).unwrap();

        let mut env = BTreeMap::new();
        env.insert("CODEX_HOME".into(), codex_home.display().to_string());

        // Seed Account A in primary ~/.codex/auth.json and import it.
        let auth_a_v1 = json!({
            "tokens": { "access_token": "acc-a-v1", "refresh_token": "ref-a-v1", "id_token": fake_jwt("alice@example.com") }
        });
        std::fs::write(codex_home.join("auth.json"), auth_a_v1.to_string()).unwrap();

        let status_a = import_from_primary(&data_dir, &env, AgentKind::Codex, "acc_a").unwrap();
        assert!(status_a.logged_in);
        assert_eq!(status_a.label.as_deref(), Some("alice@example.com"));

        // Seed Account B directly into its isolated dir.
        let dir_b = ensure_account_dir(&data_dir, &env, AgentKind::Codex, "acc_b").unwrap();
        let auth_b = json!({
            "tokens": { "access_token": "acc-b-v1", "refresh_token": "ref-b-v1", "id_token": fake_jwt("bob@example.com") }
        });
        std::fs::write(dir_b.join("auth.json"), auth_b.to_string()).unwrap();
        assert_eq!(
            probe_account(AgentKind::Codex, &dir_b).label.as_deref(),
            Some("bob@example.com")
        );

        // Sync Account A globally, then simulate Codex refreshing Account A's token on disk.
        sync_to_global(&db, &data_dir, &env, AgentKind::Codex, "acc_a", "apply A").unwrap();
        let auth_a_v2 = json!({
            "tokens": { "access_token": "acc-a-v2-refreshed", "refresh_token": "ref-a-v2", "id_token": fake_jwt("alice@example.com") }
        });
        std::fs::write(codex_home.join("auth.json"), auth_a_v2.to_string()).unwrap();

        // Switch globally to Account B -> must save back Account A's refreshed token first!
        sync_to_global(&db, &data_dir, &env, AgentKind::Codex, "acc_b", "apply B").unwrap();
        let live_now = std::fs::read_to_string(codex_home.join("auth.json")).unwrap();
        assert!(live_now.contains("acc-b-v1"));

        let saved_a =
            std::fs::read_to_string(account_dir(&data_dir, AgentKind::Codex, "acc_a").join("auth.json")).unwrap();
        assert!(
            saved_a.contains("acc-a-v2-refreshed"),
            "refreshed token must be preserved"
        );

        // Switch back to Account A -> primary now gets the refreshed v2 token!
        sync_to_global(&db, &data_dir, &env, AgentKind::Codex, "acc_a", "apply A again").unwrap();
        let live_back = std::fs::read_to_string(codex_home.join("auth.json")).unwrap();
        assert!(live_back.contains("acc-a-v2-refreshed"));
    }

    #[test]
    fn claude_account_strips_relay_env_and_preserves_skills_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let primary = tmp.path().join("claude-primary");
        std::fs::create_dir_all(primary.join("skills")).unwrap();
        std::fs::write(
            primary.join("settings.json"),
            "{\n  \"theme\": \"dark\",\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://relay.test\",\n    \"ANTHROPIC_AUTH_TOKEN\": \"tok\",\n    \"DISABLE_AUTOUPDATER\": \"1\"\n  }\n}\n",
        )
        .unwrap();

        let mut env = BTreeMap::new();
        env.insert("CLAUDE_CONFIG_DIR".into(), primary.display().to_string());

        let dir = ensure_account_dir(&data_dir, &env, AgentKind::ClaudeCode, "cl_1").unwrap();
        assert!(dir.join("skills").exists());
        let isolated = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(!isolated.contains("ANTHROPIC_BASE_URL"));
        assert!(!isolated.contains("ANTHROPIC_AUTH_TOKEN"));
        assert!(isolated.contains("DISABLE_AUTOUPDATER"));
        assert!(isolated.contains("\"theme\": \"dark\""));
    }
}
