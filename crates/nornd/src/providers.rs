//! Providers, official multi-account isolation, profiles, safe CLI config
//! switching, backups, pricing and usage tracking (M2). See
//! `docs/modules/providers.md`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use norn_core::accounts::{self, AccountStatus};
use norn_core::config_writer::{self, ConfigError, SessionOverride, claude_config_dir, codex_home_dir, restore_backup};
use norn_core::presets::{cost_micros, find_price, load_presets, load_pricing, save_pricing};
use norn_core::provider_http::{query_balance, test_provider};
use norn_core::provider_store::ProviderRecord;
use norn_core::secrets::mask_key;
use norn_core::usage::{scan_transcripts, summarize_usage};
use norn_protocol::RpcError;
use norn_protocol::model::AgentKind;
use norn_protocol::providers::{
    ApiStyle, AppliedFile, AuthStyle, BackupListParams, BackupRestoreResult, ConfigBackup, ModelPrice, Profile,
    ProfileApplyResult, ProfileSaveParams, Provider, ProviderBalanceResult, ProviderLoginParams, ProviderLoginResult,
    ProviderPreset, ProviderSaveParams, ProviderTestParams, ProviderTestResult, UsageSummary, topics,
};
use serde_json::json;

use crate::agents;
use crate::handlers::{db_error, to_value};
use crate::server::Daemon;
use crate::terminal::SpawnSpec;

impl Daemon {
    /// Fills dynamic account status fields (`account_dir`, `account_logged_in`,
    /// `account_label`) for `OfficialOauth` providers.
    pub fn hydrate_provider(&self, mut p: Provider) -> Provider {
        if p.auth_style == AuthStyle::OfficialOauth
            && let Some(agent) = accounts::agent_for_style(p.api_style)
        {
            let dir = accounts::account_dir(&self.paths.data_dir, agent, &p.id);
            let status = accounts::probe_account(agent, &dir);
            p.account_dir = Some(dir.display().to_string());
            p.account_logged_in = status.logged_in;
            p.account_label = status.label;
        }
        p
    }

    pub fn publish_provider(&self, p: Provider) {
        let view = self.hydrate_provider(p);
        if let Ok(v) = to_value(&view) {
            self.bus.publish(topics::PROVIDER_CHANGED, v);
        }
    }

    pub fn provider_presets(&self) -> Vec<ProviderPreset> {
        load_presets(&self.paths.data_dir)
    }

    pub fn provider_list(&self) -> Result<Vec<Provider>, RpcError> {
        let recs = self.db.providers().map_err(db_error)?;
        Ok(recs.into_iter().map(|r| self.hydrate_provider(r.provider)).collect())
    }

    pub async fn provider_save(&self, p: ProviderSaveParams) -> Result<Provider, RpcError> {
        let name = p.name.trim();
        if name.is_empty() {
            return Err(RpcError::invalid_params("provider name cannot be empty"));
        }
        if p.auth_style == AuthStyle::OfficialOauth && accounts::agent_for_style(p.api_style).is_none() {
            return Err(RpcError::invalid_params(
                "official-oauth is currently supported for Claude Code (anthropic) and Codex (openai-responses)",
            ));
        }

        let now = norn_core::now_ms();
        let existing = match &p.id {
            Some(id) => self.db.provider(id).map_err(db_error)?,
            None => None,
        };
        if p.id.is_some() && existing.is_none() {
            return Err(RpcError::failed("no such provider"));
        }
        let id = p.id.unwrap_or_else(norn_core::store::new_id);
        let created_at_ms = existing.as_ref().map_or(now, |e| e.provider.created_at_ms);

        let mut secret_ref = existing.as_ref().and_then(|e| e.secret_ref.clone());
        let mut key_hint = existing.as_ref().and_then(|e| e.provider.key_hint.clone());

        if p.auth_style == AuthStyle::OfficialOauth || p.clear_key {
            if let Some(ref sref) = secret_ref {
                let _ = self.secrets.delete(sref);
            }
            secret_ref = None;
            key_hint = None;
        } else if let Some(raw) = p.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let sref = secret_ref.unwrap_or_else(|| format!("provider:{id}"));
            self.secrets
                .set(&sref, raw)
                .map_err(|e| RpcError::failed(format!("could not store API key: {e}")))?;
            secret_ref = Some(sref);
            key_hint = Some(mask_key(raw));
        }

        let models: Vec<String> = p
            .models
            .into_iter()
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
            .collect();
        let default_model = p
            .default_model
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
            .or_else(|| models.first().cloned());

        let rec = ProviderRecord {
            provider: Provider {
                id: id.clone(),
                name: name.to_owned(),
                preset_id: p.preset_id,
                api_style: p.api_style,
                auth_style: p.auth_style,
                base_url: p.base_url.trim().to_owned(),
                has_key: secret_ref.is_some(),
                key_hint,
                account_dir: None,
                account_logged_in: false,
                account_label: None,
                models,
                default_model,
                balance_query: p.balance_query,
                created_at_ms,
                updated_at_ms: now,
            },
            secret_ref,
        };
        if let Err(e) = self.db.upsert_provider(&rec) {
            let msg = e.to_string();
            if msg.contains("UNIQUE") {
                return Err(RpcError::failed(format!("a provider named \"{name}\" already exists")));
            }
            return Err(db_error(e));
        }

        if p.auth_style == AuthStyle::OfficialOauth
            && let Some(agent) = accounts::agent_for_style(p.api_style)
        {
            let env = self.base_env().await;
            accounts::ensure_account_dir(&self.paths.data_dir, &env.vars, agent, &id).map_err(config_error)?;
        }

        let view = self.hydrate_provider(rec.provider);
        if let Ok(v) = to_value(&view) {
            self.bus.publish(topics::PROVIDER_CHANGED, v);
        }
        Ok(view)
    }

    pub fn provider_delete(&self, id: &str) -> Result<(), RpcError> {
        let Some(existing) = self.db.provider(id).map_err(db_error)? else {
            return Err(RpcError::failed("no such provider"));
        };
        let profiles = self.db.profiles().map_err(db_error)?;
        if let Some(used_by) = profiles
            .iter()
            .find(|pr| pr.mapping.values().any(|e| e.provider_id == id))
        {
            return Err(RpcError::failed(format!(
                "provider is still used by profile \"{}\"; update or delete that profile first",
                used_by.name
            )));
        }
        if let Some(ref sref) = existing.secret_ref {
            let _ = self.secrets.delete(sref);
        }
        if existing.provider.auth_style == AuthStyle::OfficialOauth
            && let Some(agent) = accounts::agent_for_style(existing.provider.api_style)
        {
            accounts::delete_account_dir(&self.paths.data_dir, agent, id);
        }
        self.db.delete_provider(id).map_err(db_error)?;
        self.bus.publish(topics::PROVIDER_REMOVED, json!({ "id": id }));
        Ok(())
    }

    pub async fn provider_test(&self, p: ProviderTestParams) -> Result<ProviderTestResult, RpcError> {
        let saved = match &p.id {
            Some(id) => Some(
                self.db
                    .provider(id)
                    .map_err(db_error)?
                    .ok_or_else(|| RpcError::failed("no such provider"))?,
            ),
            None => None,
        };
        let api_style = p
            .api_style
            .or_else(|| saved.as_ref().map(|s| s.provider.api_style))
            .ok_or_else(|| RpcError::invalid_params("apiStyle is required"))?;
        let auth_style = p
            .auth_style
            .or_else(|| saved.as_ref().map(|s| s.provider.auth_style))
            .unwrap_or(match api_style {
                ApiStyle::Anthropic => AuthStyle::AnthropicAuthToken,
                ApiStyle::Gemini => AuthStyle::GeminiApiKey,
                ApiStyle::OpenaiChat | ApiStyle::OpenaiResponses => AuthStyle::Bearer,
            });

        if auth_style == AuthStyle::OfficialOauth {
            let saved = saved.ok_or_else(|| {
                RpcError::invalid_params("save the official account first, then sign in and test its status")
            })?;
            return self.test_oauth_account(&saved.provider).await;
        }

        let base_url = p
            .base_url
            .or_else(|| saved.as_ref().map(|s| s.provider.base_url.clone()))
            .unwrap_or_default();
        let api_key = match p.api_key.filter(|k| !k.trim().is_empty()) {
            Some(k) => Some(k),
            None => match saved.as_ref().and_then(|s| s.secret_ref.as_deref()) {
                Some(sref) => self
                    .secrets
                    .get(sref)
                    .map_err(|e| RpcError::failed(format!("could not read stored API key: {e}")))?,
                None => None,
            },
        };
        let model = p
            .model
            .filter(|m| !m.trim().is_empty())
            .or_else(|| saved.as_ref().and_then(|s| s.provider.default_model.clone()))
            .or_else(|| saved.as_ref().and_then(|s| s.provider.models.first().cloned()))
            .unwrap_or_else(|| default_test_model(api_style).to_owned());

        Ok(test_provider(api_style, auth_style, &base_url, api_key.as_deref(), &model).await)
    }

    async fn test_oauth_account(&self, provider: &Provider) -> Result<ProviderTestResult, RpcError> {
        let agent =
            accounts::agent_for_style(provider.api_style).ok_or_else(|| RpcError::failed("unsupported OAuth agent"))?;
        let base_env = self.base_env().await.clone();
        let dir = accounts::ensure_account_dir(&self.paths.data_dir, &base_env.vars, agent, &provider.id)
            .map_err(config_error)?;
        let override_key = format!("agents.{}.path", agent.as_str());
        let binary_override = self
            .db
            .setting(&override_key)
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_owned));
        let Some(program) = agents::locate(agent, &base_env, binary_override.as_deref()) else {
            return Ok(ProviderTestResult {
                ok: false,
                latency_ms: 0,
                http_status: None,
                model: "oauth".into(),
                message: format!("{} is not installed on your PATH", agent.display_name()),
            });
        };

        let dir_clone = dir.clone();
        let (ok, latency_ms, message, email) = tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let mut cmd = std::process::Command::new(&program);
            cmd.env_clear().envs(&base_env.vars);
            match agent {
                AgentKind::ClaudeCode => {
                    cmd.args(["auth", "status"]);
                    cmd.env("CLAUDE_CONFIG_DIR", &dir_clone);
                    cmd.env_remove("ANTHROPIC_BASE_URL");
                    cmd.env_remove("ANTHROPIC_AUTH_TOKEN");
                    cmd.env_remove("ANTHROPIC_API_KEY");
                }
                AgentKind::Codex => {
                    cmd.args(["login", "status"]);
                    cmd.env("CODEX_HOME", &dir_clone);
                    cmd.env_remove("OPENAI_API_KEY");
                }
                AgentKind::Shell => {}
            }
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());

            let out = match cmd.output() {
                Ok(o) => o,
                Err(e) => return (false, started.elapsed().as_millis() as u64, e.to_string(), None),
            };
            let latency_ms = started.elapsed().as_millis() as u64;
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let trimmed = combined
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let email = accounts::extract_email_from_text(&combined);
            let logged_in = out.status.success() && !combined.to_ascii_lowercase().contains("not logged in");
            let msg = if trimmed.is_empty() {
                if logged_in {
                    "Signed in".into()
                } else {
                    "Not signed in".into()
                }
            } else {
                trimmed.chars().take(240).collect()
            };
            (logged_in, latency_ms, msg, email)
        })
        .await
        .unwrap_or_else(|e| (false, 0, e.to_string(), None));

        accounts::write_verified_marker(
            &dir,
            &AccountStatus {
                logged_in: ok,
                label: email,
            },
        );
        self.publish_provider(provider.clone());

        Ok(ProviderTestResult {
            ok,
            latency_ms,
            http_status: None,
            model: "oauth".into(),
            message,
        })
    }

    /// Launches an interactive PTY running `claude auth login` or `codex login`
    /// inside this official account's isolated directory.
    pub async fn provider_login(&self, p: ProviderLoginParams) -> Result<ProviderLoginResult, RpcError> {
        let saved = self
            .db
            .provider(&p.id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such provider"))?;
        if saved.provider.auth_style != AuthStyle::OfficialOauth {
            return Err(RpcError::invalid_params(
                "only official-oauth accounts support CLI login",
            ));
        }
        let agent = accounts::agent_for_style(saved.provider.api_style)
            .ok_or_else(|| RpcError::failed("unsupported OAuth agent"))?;
        let base_env = self.base_env().await;
        let dir = accounts::ensure_account_dir(&self.paths.data_dir, &base_env.vars, agent, &saved.provider.id)
            .map_err(config_error)?;

        let override_key = format!("agents.{}.path", agent.as_str());
        let binary_override = self.db.setting(&override_key).ok().flatten();
        let program =
            agents::locate(agent, base_env, binary_override.as_ref().and_then(|v| v.as_str())).ok_or_else(|| {
                RpcError::failed(format!(
                    "{} is not installed (could not find `{}` on your PATH)",
                    agent.display_name(),
                    agents::binary_name(agent)
                ))
            })?;

        let mut env: Vec<(String, String)> = base_env.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        env.extend([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ]);

        let (args, cmd_label) = match agent {
            AgentKind::ClaudeCode => {
                env.retain(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "CLAUDE_CONFIG_DIR" | "ANTHROPIC_BASE_URL" | "ANTHROPIC_AUTH_TOKEN" | "ANTHROPIC_API_KEY"
                    )
                });
                env.push(("CLAUDE_CONFIG_DIR".into(), dir.display().to_string()));
                (vec!["auth".into(), "login".into()], "claude auth login".to_owned())
            }
            AgentKind::Codex => {
                env.retain(|(k, _)| !matches!(k.as_str(), "CODEX_HOME" | "OPENAI_API_KEY" | "NORN_CODEX_API_KEY"));
                env.push(("CODEX_HOME".into(), dir.display().to_string()));
                (vec!["login".into()], "codex login".to_owned())
            }
            AgentKind::Shell => return Err(RpcError::failed("unsupported agent")),
        };

        let cwd = base_env
            .vars
            .get("HOME")
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| dir.clone());
        let terminal = self
            .terminals
            .spawn(SpawnSpec {
                program,
                args,
                cwd,
                env,
                cols: p.cols.max(40),
                rows: p.rows.max(12),
            })
            .map_err(|e| RpcError::failed(format!("could not start {cmd_label}: {e}")))?;

        self.login_terminals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(terminal.id, saved.provider.id.clone());

        tracing::info!(
            provider = %saved.provider.id,
            agent = agent.as_str(),
            terminal = terminal.id,
            "started official account login terminal"
        );
        Ok(ProviderLoginResult {
            terminal_id: terminal.id,
            account_dir: dir.display().to_string(),
            command: cmd_label,
        })
    }

    /// Called when a login PTY exits: refreshes the account status & notifies clients.
    pub fn on_login_terminal_exit(&self, terminal_id: u64) -> bool {
        let provider_id = self
            .login_terminals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&terminal_id);
        let Some(pid) = provider_id else {
            return false;
        };
        if let Ok(Some(rec)) = self.db.provider(&pid) {
            self.publish_provider(rec.provider);
        }
        true
    }

    pub async fn provider_import_account(&self, id: &str) -> Result<Provider, RpcError> {
        let saved = self
            .db
            .provider(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such provider"))?;
        if saved.provider.auth_style != AuthStyle::OfficialOauth {
            return Err(RpcError::invalid_params(
                "only official-oauth accounts can import CLI logins",
            ));
        }
        let agent = accounts::agent_for_style(saved.provider.api_style)
            .ok_or_else(|| RpcError::failed("unsupported OAuth agent"))?;
        let env = self.base_env().await;
        accounts::import_from_primary(&self.paths.data_dir, &env.vars, agent, id).map_err(config_error)?;
        let view = self.hydrate_provider(saved.provider);
        if let Ok(v) = to_value(&view) {
            self.bus.publish(topics::PROVIDER_CHANGED, v);
        }
        Ok(view)
    }

    pub fn provider_logout(&self, id: &str) -> Result<Provider, RpcError> {
        let saved = self
            .db
            .provider(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such provider"))?;
        if saved.provider.auth_style != AuthStyle::OfficialOauth {
            return Err(RpcError::invalid_params("only official-oauth accounts support logout"));
        }
        let agent = accounts::agent_for_style(saved.provider.api_style)
            .ok_or_else(|| RpcError::failed("unsupported OAuth agent"))?;
        accounts::clear_account_credentials(&self.paths.data_dir, agent, id);
        let view = self.hydrate_provider(saved.provider);
        if let Ok(v) = to_value(&view) {
            self.bus.publish(topics::PROVIDER_CHANGED, v);
        }
        Ok(view)
    }

    pub async fn provider_balance(&self, id: &str) -> Result<ProviderBalanceResult, RpcError> {
        let saved = self
            .db
            .provider(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such provider"))?;
        let Some(query) = saved.provider.balance_query.as_ref() else {
            return Err(RpcError::failed("this provider has no balance query configured"));
        };
        let api_key = match saved.secret_ref.as_deref() {
            Some(sref) => self
                .secrets
                .get(sref)
                .map_err(|e| RpcError::failed(format!("could not read stored API key: {e}")))?,
            None => None,
        };
        Ok(query_balance(query, api_key.as_deref()).await)
    }

    // ---------------------------------------------------------- profiles

    pub fn profile_list(&self) -> Result<Vec<Profile>, RpcError> {
        self.db.profiles().map_err(db_error)
    }

    pub fn profile_save(&self, p: ProfileSaveParams) -> Result<Profile, RpcError> {
        let name = p.name.trim();
        if name.is_empty() {
            return Err(RpcError::invalid_params("profile name cannot be empty"));
        }
        for (agent_key, entry) in &p.mapping {
            let kind = AgentKind::parse(agent_key)
                .ok_or_else(|| RpcError::invalid_params(format!("unknown agent `{agent_key}`")))?;
            if kind == AgentKind::Shell {
                return Err(RpcError::invalid_params("shell cannot be mapped in a profile"));
            }
            let prov = self
                .db
                .provider(&entry.provider_id)
                .map_err(db_error)?
                .ok_or_else(|| RpcError::invalid_params(format!("no provider `{}`", entry.provider_id)))?;
            validate_agent_provider(kind, prov.provider.api_style)?;
        }

        let now = norn_core::now_ms();
        let existing = match &p.id {
            Some(id) => self.db.profile(id).map_err(db_error)?,
            None => None,
        };
        if p.id.is_some() && existing.is_none() {
            return Err(RpcError::failed("no such profile"));
        }
        let prof = Profile {
            id: p.id.unwrap_or_else(norn_core::store::new_id),
            name: name.to_owned(),
            mapping: p.mapping,
            is_active: existing.as_ref().is_some_and(|e| e.is_active),
            created_at_ms: existing.as_ref().map_or(now, |e| e.created_at_ms),
            updated_at_ms: now,
        };
        if let Err(e) = self.db.upsert_profile(&prof) {
            let msg = e.to_string();
            if msg.contains("UNIQUE") {
                return Err(RpcError::failed(format!("a profile named \"{name}\" already exists")));
            }
            return Err(db_error(e));
        }
        if let Ok(v) = to_value(&prof) {
            self.bus.publish(topics::PROFILE_CHANGED, v);
        }
        Ok(prof)
    }

    pub fn profile_delete(&self, id: &str) -> Result<(), RpcError> {
        if !self.db.delete_profile(id).map_err(db_error)? {
            return Err(RpcError::failed("no such profile"));
        }
        self.bus.publish(topics::PROFILE_REMOVED, json!({ "id": id }));
        Ok(())
    }

    pub async fn profile_apply(&self, id: &str) -> Result<ProfileApplyResult, RpcError> {
        let profile = self
            .db
            .profile(id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed("no such profile"))?;
        let env = self.base_env().await;
        let reason = format!("apply profile \"{}\"", profile.name);
        let mut written_files = Vec::new();
        let mut warnings = Vec::new();

        for (agent_key, entry) in &profile.mapping {
            let Some(agent) = AgentKind::parse(agent_key) else {
                continue;
            };
            let rec =
                self.db.provider(&entry.provider_id).map_err(db_error)?.ok_or_else(|| {
                    RpcError::failed(format!("mapped provider `{}` no longer exists", entry.provider_id))
                })?;
            let api_key = match rec.secret_ref.as_deref() {
                Some(sref) => self
                    .secrets
                    .get(sref)
                    .map_err(|e| RpcError::failed(format!("could not read stored API key: {e}")))?,
                None => None,
            };

            if rec.provider.auth_style == AuthStyle::OfficialOauth {
                accounts::ensure_account_dir(&self.paths.data_dir, &env.vars, agent, &rec.provider.id)
                    .map_err(config_error)?;
            } else {
                // Save back any refreshed OAuth token from a previously active official account.
                accounts::save_back_global_credentials(&self.db, &self.paths.data_dir, &env.vars, agent, None);
            }

            let outcome = match agent {
                AgentKind::ClaudeCode => {
                    let dir = claude_config_dir(&env.vars)
                        .ok_or_else(|| RpcError::failed("cannot determine Claude Code config directory"))?;
                    config_writer::apply_claude_code(
                        &self.db,
                        &dir,
                        &rec.provider,
                        api_key.as_deref(),
                        entry.model.as_deref(),
                        &reason,
                    )
                    .map_err(config_error)?
                }
                AgentKind::Codex => {
                    let dir = codex_home_dir(&env.vars)
                        .ok_or_else(|| RpcError::failed("cannot determine Codex config directory"))?;
                    config_writer::apply_codex(
                        &self.db,
                        &dir,
                        &rec.provider,
                        api_key.as_deref(),
                        entry.model.as_deref(),
                        &reason,
                    )
                    .map_err(config_error)?
                }
                AgentKind::Shell => continue,
            };
            written_files.extend(outcome.files);
            warnings.extend(outcome.warnings);

            if rec.provider.auth_style == AuthStyle::OfficialOauth
                && let Some((cred_path, backup_id)) = accounts::sync_to_global(
                    &self.db,
                    &self.paths.data_dir,
                    &env.vars,
                    agent,
                    &rec.provider.id,
                    &reason,
                )
                .map_err(config_error)?
            {
                written_files.push(AppliedFile {
                    agent,
                    path: cred_path,
                    backup_id,
                    wrote_plaintext_key: false,
                });
            }
        }

        self.db.set_active_profile(&profile.id).map_err(db_error)?;
        if let Ok(all) = self.db.profiles() {
            for pr in all {
                if let Ok(v) = to_value(&pr) {
                    self.bus.publish(topics::PROFILE_CHANGED, v);
                }
            }
        }
        tracing::info!(
            profile = %profile.id,
            name = %profile.name,
            files = written_files.len(),
            "applied provider profile"
        );
        Ok(ProfileApplyResult {
            profile_id: profile.id,
            written_files,
            warnings,
        })
    }

    /// Resolves a per-session override (env/CLI args only, touches no files)
    /// when `profile_id` is explicitly passed, OR isolates `CLAUDE_CONFIG_DIR`
    /// / `CODEX_HOME` automatically when the currently active profile uses an
    /// `OfficialOauth` account (so multiple official accounts run in parallel).
    pub async fn resolve_session_override(
        &self,
        profile_id: Option<&str>,
        agent: AgentKind,
    ) -> Result<Option<SessionOverride>, RpcError> {
        let (profile, explicit) = match profile_id {
            Some(pid) => {
                let pr = self
                    .db
                    .profile(pid)
                    .map_err(db_error)?
                    .ok_or_else(|| RpcError::failed("no such profile"))?;
                (pr, true)
            }
            None => {
                let profiles = self.db.profiles().map_err(db_error)?;
                let Some(active) = profiles.into_iter().find(|p| p.is_active) else {
                    return Ok(None);
                };
                (active, false)
            }
        };

        let Some(entry) = profile.mapping.get(agent.as_str()) else {
            return Ok(None);
        };
        let rec = self
            .db
            .provider(&entry.provider_id)
            .map_err(db_error)?
            .ok_or_else(|| RpcError::failed(format!("mapped provider `{}` no longer exists", entry.provider_id)))?;

        // When no explicit per-session profile was chosen, we only need to
        // inject isolation env vars for OfficialOauth accounts (relays/API keys
        // are already written into the global CLI config by `profile.apply`).
        if !explicit && rec.provider.auth_style != AuthStyle::OfficialOauth {
            return Ok(None);
        }

        let account_dir = if rec.provider.auth_style == AuthStyle::OfficialOauth {
            let env = self.base_env().await;
            Some(
                accounts::ensure_account_dir(&self.paths.data_dir, &env.vars, agent, &rec.provider.id)
                    .map_err(config_error)?,
            )
        } else {
            None
        };
        let api_key = match rec.secret_ref.as_deref() {
            Some(sref) => self
                .secrets
                .get(sref)
                .map_err(|e| RpcError::failed(format!("could not read stored API key: {e}")))?,
            None => None,
        };
        let ov = config_writer::session_override(
            agent,
            &rec.provider,
            api_key.as_deref(),
            entry.model.as_deref(),
            account_dir.as_deref(),
        )
        .map_err(config_error)?;
        Ok(Some(ov))
    }

    // ----------------------------------------------------------- backups

    pub fn backup_list(&self, p: BackupListParams) -> Result<Vec<ConfigBackup>, RpcError> {
        self.db
            .backups(p.target_path.as_deref(), p.agent, p.include_content)
            .map_err(db_error)
    }

    pub fn backup_restore(&self, id: &str) -> Result<BackupRestoreResult, RpcError> {
        let res = restore_backup(&self.db, id).map_err(config_error)?;
        tracing::info!(backup = %id, path = %res.restored_path, "restored config backup");
        Ok(res)
    }

    // ---------------------------------------------------- pricing & usage

    pub fn pricing_list(&self) -> Vec<ModelPrice> {
        load_pricing(&self.paths.data_dir)
    }

    pub fn pricing_save(&self, prices: Vec<ModelPrice>) -> Result<Vec<ModelPrice>, RpcError> {
        save_pricing(&self.paths.data_dir, &prices)
            .map_err(|e| RpcError::failed(format!("could not save pricing: {e}")))?;
        self.db
            .reprice_usage_events(|model, inp, out, cr, cw| {
                find_price(&prices, model)
                    .map(|pr| cost_micros(pr, inp, out, cr, cw))
                    .unwrap_or(0)
            })
            .map_err(db_error)?;
        if let Ok(sum) = self.usage_summary(Some(7))
            && let Ok(v) = to_value(&sum)
        {
            self.bus.publish(topics::USAGE_UPDATED, v);
        }
        Ok(prices)
    }

    pub fn usage_summary(&self, days: Option<u32>) -> Result<UsageSummary, RpcError> {
        let prices = load_pricing(&self.paths.data_dir);
        let last_scanned = self.last_usage_scan_ms.load(Ordering::Relaxed);
        summarize_usage(&self.db, &prices, days.unwrap_or(7), last_scanned).map_err(db_error)
    }

    pub async fn refresh_usage(&self, force_publish: bool) -> Result<UsageSummary, RpcError> {
        let env_vars = self.base_env().await.vars.clone();
        let prices = load_pricing(&self.paths.data_dir);
        let (extra_claude, extra_codex) = self.isolated_account_dirs();
        let report = tokio::task::block_in_place(|| {
            scan_transcripts(&self.db, &env_vars, &extra_claude, &extra_codex, &prices, || {
                self.is_shutting_down()
            })
        })
        .map_err(db_error)?;
        let now = norn_core::now_ms();
        self.last_usage_scan_ms.store(now, Ordering::Relaxed);
        let summary = summarize_usage(&self.db, &prices, 7, now).map_err(db_error)?;

        let prev_cost = self
            .last_today_cost_micros
            .swap(summary.today_cost_micros, Ordering::Relaxed);
        let prev_tokens = self.last_today_tokens.swap(summary.today_tokens, Ordering::Relaxed);
        if (force_publish
            || report.files_scanned > 0
            || prev_cost != summary.today_cost_micros
            || prev_tokens != summary.today_tokens)
            && let Ok(v) = to_value(&summary)
        {
            self.bus.publish(topics::USAGE_UPDATED, v);
        }
        Ok(summary)
    }

    fn isolated_account_dirs(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut claude = Vec::new();
        let mut codex = Vec::new();
        let Ok(recs) = self.db.providers() else {
            return (claude, codex);
        };
        for r in recs {
            if r.provider.auth_style != AuthStyle::OfficialOauth {
                continue;
            }
            match accounts::agent_for_style(r.provider.api_style) {
                Some(AgentKind::ClaudeCode) => {
                    claude.push(accounts::account_dir(
                        &self.paths.data_dir,
                        AgentKind::ClaudeCode,
                        &r.provider.id,
                    ));
                }
                Some(AgentKind::Codex) => {
                    codex.push(accounts::account_dir(
                        &self.paths.data_dir,
                        AgentKind::Codex,
                        &r.provider.id,
                    ));
                }
                _ => {}
            }
        }
        (claude, codex)
    }
}

fn default_test_model(style: ApiStyle) -> &'static str {
    match style {
        ApiStyle::Anthropic => "claude-sonnet-4-5",
        ApiStyle::OpenaiResponses => "gpt-5.2-codex",
        ApiStyle::OpenaiChat => "gpt-4.1",
        ApiStyle::Gemini => "gemini-2.5-flash",
    }
}

fn validate_agent_provider(kind: AgentKind, style: ApiStyle) -> Result<(), RpcError> {
    match (kind, style) {
        (AgentKind::ClaudeCode, ApiStyle::Anthropic) => Ok(()),
        (AgentKind::Codex, ApiStyle::OpenaiResponses | ApiStyle::OpenaiChat) => Ok(()),
        _ => Err(RpcError::invalid_params(format!(
            "{} is not compatible with `{}` providers",
            kind.display_name(),
            style.as_str()
        ))),
    }
}

fn config_error(e: ConfigError) -> RpcError {
    match e {
        ConfigError::Invalid(msg) => RpcError::failed(msg),
        other => RpcError::failed(other.to_string()),
    }
}

#[allow(dead_code)]
const _STATUS_TIMEOUT: Duration = Duration::from_secs(15);
