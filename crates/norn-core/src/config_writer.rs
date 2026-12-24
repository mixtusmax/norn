//! Safe, surgical configuration writers for Claude Code and Codex, plus
//! pre-write backups, atomic replacement, external-modification detection,
//! and per-session (file-free) overrides. See `docs/design.md` section 10.2.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use norn_protocol::model::AgentKind;
use norn_protocol::providers::{ApiStyle, AppliedFile, AuthStyle, BackupRestoreResult, Provider};
use sha2::{Digest, Sha256};

use crate::{Db, DbError, jsonc_edit};

const OFFICIAL_ANTHROPIC_URL: &str = "https://api.anthropic.com";
const OFFICIAL_OPENAI_URL: &str = "https://api.openai.com";
const NORN_CODEX_PROVIDER_ID: &str = "norn";
const MAX_CONCURRENT_RETRIES: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("io error on {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Db(#[from] DbError),
    #[error("jsonc edit error: {0}")]
    Jsonc(#[from] jsonc_edit::JsoncError),
    #[error("toml edit error: {0}")]
    Toml(#[from] toml_edit::TomlError),
    #[error("{0}")]
    Invalid(String),
}

/// Result of writing one agent's global CLI config files.
#[derive(Debug, Clone)]
pub struct AgentApplyOutcome {
    pub files: Vec<AppliedFile>,
    pub warnings: Vec<String>,
}

/// Process-only overrides for per-session provider selection (touches no files).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionOverride {
    pub extra_args: Vec<String>,
    pub extra_env: Vec<(String, String)>,
    pub remove_env: Vec<String>,
}

/// Resolves the Claude Code config directory (`$CLAUDE_CONFIG_DIR` or `~/.claude`).
pub fn claude_config_dir(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    env.get("CLAUDE_CONFIG_DIR")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| env.get("HOME").map(|h| Path::new(h).join(".claude")))
}

/// Resolves the Codex home directory (`$CODEX_HOME` or `~/.codex`).
pub fn codex_home_dir(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    env.get("CODEX_HOME")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| env.get("HOME").map(|h| Path::new(h).join(".codex")))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn is_official_anthropic_url(url: &str) -> bool {
    let trimmed = url.trim().trim_end_matches('/');
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case(OFFICIAL_ANTHROPIC_URL)
}

fn is_official_openai_url(url: &str) -> bool {
    let trimmed = url.trim().trim_end_matches('/');
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(OFFICIAL_OPENAI_URL)
        || trimmed.eq_ignore_ascii_case(&format!("{OFFICIAL_OPENAI_URL}/v1"))
}

// ------------------------------------------------ Claude Code global writer

pub fn apply_claude_code(
    db: &Db,
    config_dir: &Path,
    provider: &Provider,
    api_key: Option<&str>,
    model: Option<&str>,
    reason: &str,
) -> Result<AgentApplyOutcome, ConfigError> {
    if provider.api_style != ApiStyle::Anthropic {
        return Err(ConfigError::Invalid(format!(
            "Claude Code requires an Anthropic-compatible provider (got `{}`)",
            provider.api_style.as_str()
        )));
    }
    let settings_path = config_dir.join("settings.json");
    let custom_url = (!is_official_anthropic_url(&provider.base_url)).then(|| provider.base_url.trim().to_owned());
    let chosen_model = model
        .or(provider.default_model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let auth_style = provider.auth_style;
    let key_owned = api_key.map(str::trim).filter(|s| !s.is_empty());

    let backup_id = safe_edit_file(db, AgentKind::ClaudeCode, &settings_path, reason, 0o600, |orig| {
        let mut text = orig.to_owned();
        if auth_style == AuthStyle::OfficialOauth {
            text = jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_BASE_URL"])?;
            text = jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_AUTH_TOKEN"])?;
            text = jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_API_KEY"])?;
        } else {
            text = match custom_url.as_deref() {
                Some(url) => jsonc_edit::set_string(&text, &["env", "ANTHROPIC_BASE_URL"], url)?,
                None => jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_BASE_URL"])?,
            };
            if let Some(key) = key_owned {
                match auth_style {
                    AuthStyle::AnthropicApiKey => {
                        text = jsonc_edit::set_string(&text, &["env", "ANTHROPIC_API_KEY"], key)?;
                        text = jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_AUTH_TOKEN"])?;
                    }
                    _ => {
                        text = jsonc_edit::set_string(&text, &["env", "ANTHROPIC_AUTH_TOKEN"], key)?;
                        text = jsonc_edit::remove_key(&text, &["env", "ANTHROPIC_API_KEY"])?;
                    }
                }
            }
        }
        text = match chosen_model {
            Some(m) => jsonc_edit::set_string(&text, &["model"], m)?,
            None => jsonc_edit::remove_key(&text, &["model"])?,
        };
        Ok(text)
    })?;

    let wrote_plaintext_key = auth_style != AuthStyle::OfficialOauth && key_owned.is_some();
    let mut warnings = Vec::new();
    if wrote_plaintext_key {
        warnings.push(format!(
            "Claude Code reads credentials from {} (written with 0600 permissions; Norn's database never stores raw keys).",
            settings_path.display()
        ));
    }
    Ok(AgentApplyOutcome {
        files: vec![AppliedFile {
            agent: AgentKind::ClaudeCode,
            path: settings_path.display().to_string(),
            backup_id,
            wrote_plaintext_key,
        }],
        warnings,
    })
}

// ------------------------------------------------------ Codex global writer

pub fn apply_codex(
    db: &Db,
    codex_home: &Path,
    provider: &Provider,
    api_key: Option<&str>,
    model: Option<&str>,
    reason: &str,
) -> Result<AgentApplyOutcome, ConfigError> {
    let wire_api = match provider.api_style {
        ApiStyle::OpenaiResponses => "responses",
        ApiStyle::OpenaiChat => "chat",
        other => {
            return Err(ConfigError::Invalid(format!(
                "Codex requires an OpenAI-compatible provider (got `{}`)",
                other.as_str()
            )));
        }
    };
    let config_path = codex_home.join("config.toml");
    let auth_path = codex_home.join("auth.json");
    let chosen_model = model
        .or(provider.default_model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let key_owned = api_key.map(str::trim).filter(|s| !s.is_empty());
    let is_oauth = provider.auth_style == AuthStyle::OfficialOauth;
    let official =
        is_oauth || (provider.api_style == ApiStyle::OpenaiResponses && is_official_openai_url(&provider.base_url));

    let mut files = Vec::new();
    let mut warnings = Vec::new();

    let cfg_backup = safe_edit_file(db, AgentKind::Codex, &config_path, reason, 0o600, |orig| {
        let mut doc = orig.parse::<toml_edit::DocumentMut>()?;
        if let Some(m) = chosen_model {
            doc["model"] = toml_edit::value(m);
        }
        if is_oauth {
            doc.remove("model_provider");
        } else if official {
            doc["model_provider"] = toml_edit::value("openai");
        } else {
            doc["model_provider"] = toml_edit::value(NORN_CODEX_PROVIDER_ID);
            if !doc.contains_key("model_providers") {
                let mut mp = toml_edit::Table::new();
                mp.set_implicit(true);
                doc["model_providers"] = toml_edit::Item::Table(mp);
            }
            let mp = doc["model_providers"]
                .as_table_mut()
                .ok_or_else(|| ConfigError::Invalid("`model_providers` in config.toml is not a table".into()))?;
            if !mp.contains_key(NORN_CODEX_PROVIDER_ID) {
                mp[NORN_CODEX_PROVIDER_ID] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let entry = mp[NORN_CODEX_PROVIDER_ID]
                .as_table_mut()
                .ok_or_else(|| ConfigError::Invalid("`model_providers.norn` is not a table".into()))?;
            entry["name"] = toml_edit::value(provider.name.as_str());
            entry["base_url"] = toml_edit::value(provider.base_url.trim());
            entry["wire_api"] = toml_edit::value(wire_api);
            entry["requires_openai_auth"] = toml_edit::value(false);
            if let Some(key) = key_owned {
                entry["experimental_bearer_token"] = toml_edit::value(key);
            } else {
                entry.remove("experimental_bearer_token");
            }
        }
        Ok(doc.to_string())
    })?;

    let wrote_key_in_toml = !official && key_owned.is_some();
    files.push(AppliedFile {
        agent: AgentKind::Codex,
        path: config_path.display().to_string(),
        backup_id: cfg_backup,
        wrote_plaintext_key: wrote_key_in_toml,
    });
    if wrote_key_in_toml {
        warnings.push(format!(
            "Codex custom provider token was written to {} (0600 permissions; Norn's database never stores raw keys).",
            config_path.display()
        ));
    }

    if official
        && !is_oauth
        && let Some(key) = key_owned
    {
        let auth_backup = safe_edit_file(db, AgentKind::Codex, &auth_path, reason, 0o600, |orig| {
            Ok(jsonc_edit::set_string(orig, &["OPENAI_API_KEY"], key)?)
        })?;
        files.push(AppliedFile {
            agent: AgentKind::Codex,
            path: auth_path.display().to_string(),
            backup_id: auth_backup,
            wrote_plaintext_key: true,
        });
        warnings.push(format!(
            "OpenAI API key was written to {} (0600 permissions).",
            auth_path.display()
        ));
    }

    Ok(AgentApplyOutcome { files, warnings })
}

// ------------------------------------------------- Per-session overrides

/// Builds CLI args and environment variables for a single session without
/// modifying any file on disk. For `OfficialOauth` accounts, points
/// `CLAUDE_CONFIG_DIR` / `CODEX_HOME` at the account's isolated directory so
/// multiple official accounts and relays can run in parallel without conflict.
pub fn session_override(
    agent: AgentKind,
    provider: &Provider,
    api_key: Option<&str>,
    model: Option<&str>,
    account_dir: Option<&Path>,
) -> Result<SessionOverride, ConfigError> {
    let chosen_model = model
        .or(provider.default_model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let key = api_key.map(str::trim).filter(|s| !s.is_empty());
    let mut out = SessionOverride::default();

    match agent {
        AgentKind::ClaudeCode => {
            if provider.api_style != ApiStyle::Anthropic {
                return Err(ConfigError::Invalid(format!(
                    "Claude Code requires an Anthropic-compatible provider (got `{}`)",
                    provider.api_style.as_str()
                )));
            }
            if provider.auth_style == AuthStyle::OfficialOauth {
                out.remove_env.push("ANTHROPIC_BASE_URL".into());
                out.remove_env.push("ANTHROPIC_AUTH_TOKEN".into());
                out.remove_env.push("ANTHROPIC_API_KEY".into());
                if let Some(dir) = account_dir {
                    out.extra_env
                        .push(("CLAUDE_CONFIG_DIR".into(), dir.display().to_string()));
                }
            } else {
                if is_official_anthropic_url(&provider.base_url) {
                    out.remove_env.push("ANTHROPIC_BASE_URL".into());
                } else {
                    out.extra_env
                        .push(("ANTHROPIC_BASE_URL".into(), provider.base_url.trim().to_owned()));
                }
                if let Some(k) = key {
                    match provider.auth_style {
                        AuthStyle::AnthropicApiKey => {
                            out.extra_env.push(("ANTHROPIC_API_KEY".into(), k.to_owned()));
                            out.remove_env.push("ANTHROPIC_AUTH_TOKEN".into());
                        }
                        _ => {
                            out.extra_env.push(("ANTHROPIC_AUTH_TOKEN".into(), k.to_owned()));
                            out.remove_env.push("ANTHROPIC_API_KEY".into());
                        }
                    }
                }
            }
            if let Some(m) = chosen_model {
                out.extra_args.push("--model".into());
                out.extra_args.push(m.to_owned());
            }
        }
        AgentKind::Codex => {
            let wire_api = match provider.api_style {
                ApiStyle::OpenaiResponses => "responses",
                ApiStyle::OpenaiChat => "chat",
                other => {
                    return Err(ConfigError::Invalid(format!(
                        "Codex requires an OpenAI-compatible provider (got `{}`)",
                        other.as_str()
                    )));
                }
            };
            if let Some(m) = chosen_model {
                out.extra_args.push("-c".into());
                out.extra_args.push(format!("model={}", toml_quote(m)));
            }
            if provider.auth_style == AuthStyle::OfficialOauth {
                out.remove_env.push("OPENAI_API_KEY".into());
                out.remove_env.push("NORN_CODEX_API_KEY".into());
                if let Some(dir) = account_dir {
                    out.extra_env.push(("CODEX_HOME".into(), dir.display().to_string()));
                }
            } else {
                let official =
                    provider.api_style == ApiStyle::OpenaiResponses && is_official_openai_url(&provider.base_url);
                if official {
                    out.extra_args.push("-c".into());
                    out.extra_args.push("model_provider=\"openai\"".into());
                    if let Some(k) = key {
                        out.extra_env.push(("OPENAI_API_KEY".into(), k.to_owned()));
                    }
                } else {
                    out.extra_args.push("-c".into());
                    out.extra_args
                        .push(format!("model_provider={}", toml_quote(NORN_CODEX_PROVIDER_ID)));
                    out.extra_args.push("-c".into());
                    out.extra_args.push(format!(
                        "model_providers.{NORN_CODEX_PROVIDER_ID}.name={}",
                        toml_quote(&provider.name)
                    ));
                    out.extra_args.push("-c".into());
                    out.extra_args.push(format!(
                        "model_providers.{NORN_CODEX_PROVIDER_ID}.base_url={}",
                        toml_quote(provider.base_url.trim())
                    ));
                    out.extra_args.push("-c".into());
                    out.extra_args.push(format!(
                        "model_providers.{NORN_CODEX_PROVIDER_ID}.wire_api={}",
                        toml_quote(wire_api)
                    ));
                    out.extra_args.push("-c".into());
                    out.extra_args.push(format!(
                        "model_providers.{NORN_CODEX_PROVIDER_ID}.requires_openai_auth=false"
                    ));
                    if let Some(k) = key {
                        out.extra_args.push("-c".into());
                        out.extra_args.push(format!(
                            "model_providers.{NORN_CODEX_PROVIDER_ID}.env_key=\"NORN_CODEX_API_KEY\""
                        ));
                        out.extra_env.push(("NORN_CODEX_API_KEY".into(), k.to_owned()));
                    }
                }
            }
        }
        AgentKind::Shell => {}
    }
    Ok(out)
}

fn toml_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

// ------------------------------------------ Atomic edit, backup & restore

/// Reads `path`, computes its hash, runs `edit`, saves a pre-write backup,
/// checks for concurrent external modifications (re-reading and re-applying
/// if changed), and atomically replaces `path`.
pub fn safe_edit_file<F>(
    db: &Db,
    agent: AgentKind,
    path: &Path,
    reason: &str,
    default_mode: u32,
    mut edit: F,
) -> Result<Option<String>, ConfigError>
where
    F: FnMut(&str) -> Result<String, ConfigError>,
{
    for attempt in 0..MAX_CONCURRENT_RETRIES {
        let (existed, orig_bytes) = read_optional(path)?;
        let orig_hash = sha256_hex(&orig_bytes);
        let orig_text = String::from_utf8(orig_bytes.clone())
            .map_err(|_| ConfigError::Invalid(format!("{} is not valid UTF-8; refusing to modify", path.display())))?;

        let new_text = edit(&orig_text)?;
        if existed && new_text.as_bytes() == orig_bytes.as_slice() {
            return Ok(None);
        }

        // Detect concurrent external edits before committing.
        let (now_exists, now_bytes) = read_optional(path)?;
        if now_exists != existed || sha256_hex(&now_bytes) != orig_hash {
            if attempt + 1 < MAX_CONCURRENT_RETRIES {
                tracing::info!(path = %path.display(), "config changed externally during edit; re-reading");
                continue;
            }
            return Err(ConfigError::Invalid(format!(
                "{} kept changing concurrently; aborted to avoid overwriting external edits",
                path.display()
            )));
        }

        let backup = db.insert_backup(
            agent,
            &path.display().to_string(),
            existed,
            &orig_bytes,
            &orig_hash,
            reason,
        )?;
        atomic_write(path, new_text.as_bytes(), default_mode)?;
        return Ok(Some(backup.id));
    }
    unreachable!()
}

/// Restores a previously saved config backup, first backing up whatever is
/// currently on disk as a safety net.
pub fn restore_backup(db: &Db, backup_id: &str) -> Result<BackupRestoreResult, ConfigError> {
    let record = db
        .backup(backup_id)?
        .ok_or_else(|| ConfigError::Invalid(format!("no backup with id `{backup_id}`")))?;
    let path = PathBuf::from(&record.meta.target_path);
    let (cur_exists, cur_bytes) = read_optional(&path)?;
    let safety = db.insert_backup(
        record.meta.agent,
        &record.meta.target_path,
        cur_exists,
        &cur_bytes,
        &sha256_hex(&cur_bytes),
        &format!("before restore {}", &backup_id[..backup_id.len().min(8)]),
    )?;
    if record.meta.existed {
        atomic_write(&path, &record.bytes, 0o600)?;
    } else if path.exists() {
        std::fs::remove_file(&path).map_err(|source| ConfigError::Io {
            path: path.display().to_string(),
            source,
        })?;
    }
    Ok(BackupRestoreResult {
        restored_path: record.meta.target_path,
        safety_backup_id: Some(safety.id),
    })
}

fn read_optional(path: &Path) -> Result<(bool, Vec<u8>), ConfigError> {
    match std::fs::read(path) {
        Ok(b) => Ok((true, b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((false, Vec::new())),
        Err(source) => Err(ConfigError::Io {
            path: path.display().to_string(),
            source,
        }),
    }
}

fn atomic_write(path: &Path, content: &[u8], default_mode: u32) -> Result<(), ConfigError> {
    let dir = path
        .parent()
        .ok_or_else(|| ConfigError::Invalid(format!("invalid path: {}", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|source| ConfigError::Io {
        path: dir.display().to_string(),
        source,
    })?;

    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(default_mode)
    };
    #[cfg(not(unix))]
    let _ = default_mode;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    let tmp = dir.join(format!(".{file_name}.norn.{}.tmp", crate::store::new_id()));
    let io_err = |p: &Path, source: std::io::Error| ConfigError::Io {
        path: p.display().to_string(),
        source,
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(mode)
            .open(&tmp)
            .map_err(|e| io_err(&tmp, e))?;
        f.write_all(content).map_err(|e| io_err(&tmp, e))?;
        f.sync_all().map_err(|e| io_err(&tmp, e))?;
        // Explicitly set mode in case umask masked bits on an existing file.
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)).map_err(|e| io_err(&tmp, e))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &str, api_style: ApiStyle, auth_style: AuthStyle, base_url: &str) -> Provider {
        Provider {
            id: "p1".into(),
            name: name.into(),
            preset_id: None,
            api_style,
            auth_style,
            base_url: base_url.into(),
            has_key: true,
            key_hint: Some("sk-...1234".into()),
            account_dir: None,
            account_logged_in: false,
            account_label: None,
            models: vec![],
            default_model: None,
            balance_query: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    #[test]
    fn claude_writer_preserves_comments_and_restores_backup() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{
  // My personal Claude Code config
  "permissions": { "allow": ["Read"] },
  "hooks": { "Stop": [] },
  "env": {
    "DISABLE_AUTOUPDATER": "1"
  }
}
"#;
        std::fs::write(&path, original).unwrap();

        let relay_a = provider(
            "Relay A",
            ApiStyle::Anthropic,
            AuthStyle::AnthropicAuthToken,
            "https://relay-a.example",
        );
        let res = apply_claude_code(
            &db,
            dir.path(),
            &relay_a,
            Some("tok-relay-a"),
            Some("claude-sonnet-4-5"),
            "apply Relay A",
        )
        .unwrap();
        let backup_id = res.files[0].backup_id.clone().unwrap();
        let after_a = std::fs::read_to_string(&path).unwrap();
        assert!(after_a.contains("// My personal Claude Code config"));
        assert!(after_a.contains(r#""DISABLE_AUTOUPDATER": "1""#));
        assert!(after_a.contains(r#""permissions": { "allow": ["Read"] }"#));
        assert!(after_a.contains(r#""ANTHROPIC_BASE_URL": "https://relay-a.example""#));
        assert!(after_a.contains(r#""ANTHROPIC_AUTH_TOKEN": "tok-relay-a""#));
        assert!(after_a.contains(r#""model": "claude-sonnet-4-5""#));

        // Switch to official Anthropic -> removes ANTHROPIC_BASE_URL & ANTHROPIC_AUTH_TOKEN, writes API key.
        let official = provider(
            "Anthropic Official",
            ApiStyle::Anthropic,
            AuthStyle::AnthropicApiKey,
            "https://api.anthropic.com",
        );
        apply_claude_code(&db, dir.path(), &official, Some("sk-ant-real"), None, "apply Official").unwrap();
        let after_off = std::fs::read_to_string(&path).unwrap();
        assert!(!after_off.contains("ANTHROPIC_BASE_URL"));
        assert!(!after_off.contains("ANTHROPIC_AUTH_TOKEN"));
        assert!(after_off.contains(r#""ANTHROPIC_API_KEY": "sk-ant-real""#));
        assert!(after_off.contains("// My personal Claude Code config"));

        // Restore original backup -> byte-for-byte identical to original!
        restore_backup(&db, &backup_id).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn codex_writer_preserves_comments_projects_and_mcp() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        let original = r#"# User's Codex configuration
sandbox_mode = "workspace-write"
notify = ["notify-send", "Codex"]

# Keep MCP servers intact
[mcp_servers.my_tool]
command = "my-mcp"

[projects."/home/user/repo"]
trust_level = "trusted"
"#;
        std::fs::write(&cfg, original).unwrap();

        let relay = provider(
            "Codex Relay",
            ApiStyle::OpenaiResponses,
            AuthStyle::Bearer,
            "https://codex-relay.example/v1",
        );
        let res = apply_codex(
            &db,
            dir.path(),
            &relay,
            Some("sk-relay-999"),
            Some("gpt-5.3-codex"),
            "apply Codex Relay",
        )
        .unwrap();
        let backup_id = res.files[0].backup_id.clone().unwrap();
        let after = std::fs::read_to_string(&cfg).unwrap();
        assert!(after.contains("# User's Codex configuration"));
        assert!(after.contains("# Keep MCP servers intact"));
        assert!(after.contains("sandbox_mode = \"workspace-write\""));
        assert!(after.contains("notify = [\"notify-send\", \"Codex\"]"));
        assert!(after.contains("[mcp_servers.my_tool]"));
        assert!(after.contains("[projects.\"/home/user/repo\"]"));
        assert!(after.contains("model = \"gpt-5.3-codex\""));
        assert!(after.contains("model_provider = \"norn\""));
        assert!(after.contains("base_url = \"https://codex-relay.example/v1\""));
        assert!(after.contains("wire_api = \"responses\""));
        assert!(after.contains("experimental_bearer_token = \"sk-relay-999\""));

        // Restore original -> byte-for-byte identical.
        restore_backup(&db, &backup_id).unwrap();
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), original);
    }

    #[test]
    fn detects_external_modification_and_reapplies() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\n  \"a\": \"1\"\n}\n").unwrap();

        let mut runs = 0;
        safe_edit_file(&db, AgentKind::ClaudeCode, &path, "test", 0o600, |orig| {
            runs += 1;
            if runs == 1 {
                // Simulate another program writing to the file before Norn commits.
                std::fs::write(&path, "{\n  \"a\": \"1\",\n  \"external\": \"kept\"\n}\n").unwrap();
            }
            Ok(jsonc_edit::set_string(orig, &["b"], "2")?)
        })
        .unwrap();

        assert_eq!(runs, 2);
        let final_text = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&final_text).unwrap();
        assert_eq!(v["external"], "kept");
        assert_eq!(v["b"], "2");
    }

    #[test]
    fn session_override_builds_env_and_args_without_files() {
        let claude_p = provider(
            "Relay",
            ApiStyle::Anthropic,
            AuthStyle::AnthropicAuthToken,
            "https://r.example",
        );
        let ov = session_override(
            AgentKind::ClaudeCode,
            &claude_p,
            Some("tok-1"),
            Some("claude-opus-4-6"),
            None,
        )
        .unwrap();
        assert_eq!(ov.extra_args, ["--model", "claude-opus-4-6"]);
        assert!(
            ov.extra_env
                .contains(&("ANTHROPIC_BASE_URL".into(), "https://r.example".into()))
        );
        assert!(ov.extra_env.contains(&("ANTHROPIC_AUTH_TOKEN".into(), "tok-1".into())));

        let codex_p = provider("Relay", ApiStyle::OpenaiChat, AuthStyle::Bearer, "https://c.example/v1");
        let ov2 = session_override(AgentKind::Codex, &codex_p, Some("sk-2"), Some("gpt-4.1"), None).unwrap();
        assert!(ov2.extra_args.iter().any(|a| a == "model=\"gpt-4.1\""));
        assert!(
            ov2.extra_args
                .iter()
                .any(|a| a == "model_providers.norn.wire_api=\"chat\"")
        );
        assert!(ov2.extra_env.contains(&("NORN_CODEX_API_KEY".into(), "sk-2".into())));
    }
}
