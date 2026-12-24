//! CLI subcommands for M2: `norn provider`, `norn profile`, `norn backup`,
//! and `norn usage`.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use norn_client::Client;
use norn_protocol::model::{AgentKind, IdParams};
use norn_protocol::providers::{
    ApiStyle, AuthStyle, BackupListParams, BackupRestoreResult, ConfigBackup, Profile, ProfileApplyResult,
    ProfileEntry, ProfileSaveParams, Provider, ProviderBalanceResult, ProviderLoginParams, ProviderLoginResult,
    ProviderPreset, ProviderSaveParams, ProviderTestParams, ProviderTestResult, UsageSummary, UsageSummaryParams,
    methods,
};
use serde_json::{Value, json};

use crate::pick;

#[derive(Subcommand)]
pub enum ProviderAction {
    /// List configured providers.
    Ls,
    /// List built-in provider presets.
    Presets,
    /// Add or update a provider.
    Add {
        name: String,
        /// Optional preset id (see `norn provider presets`).
        #[arg(long)]
        preset: Option<String>,
        #[arg(long, value_enum)]
        style: Option<CliApiStyle>,
        #[arg(long)]
        base_url: Option<String>,
        /// API key or token (stored in system keyring, not SQLite).
        #[arg(long)]
        key: Option<String>,
        /// Comma-separated model list.
        #[arg(long, value_delimiter = ',')]
        models: Vec<String>,
        #[arg(long)]
        default_model: Option<String>,
    },
    /// Delete a provider.
    Rm { provider: String },
    /// Test connectivity and credentials for a provider.
    Test {
        provider: String,
        #[arg(long)]
        model: Option<String>,
    },
    /// Query balance for a provider (requires balance query configuration).
    Balance { provider: String },
    /// Sign in to an official OAuth subscription account in its isolated directory.
    Login { provider: String },
    /// Import the current primary CLI OAuth login into an isolated official account.
    ImportAccount { provider: String },
    /// Clear saved OAuth credentials from an isolated official account.
    Logout { provider: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CliApiStyle {
    Anthropic,
    OpenaiResponses,
    OpenaiChat,
    Gemini,
}

impl From<CliApiStyle> for ApiStyle {
    fn from(s: CliApiStyle) -> Self {
        match s {
            CliApiStyle::Anthropic => ApiStyle::Anthropic,
            CliApiStyle::OpenaiResponses => ApiStyle::OpenaiResponses,
            CliApiStyle::OpenaiChat => ApiStyle::OpenaiChat,
            CliApiStyle::Gemini => ApiStyle::Gemini,
        }
    }
}

#[derive(Subcommand)]
pub enum ProfileAction {
    /// List profiles.
    Ls,
    /// Create or update a profile.
    Save {
        name: String,
        /// Mappings as `agent=provider[:model]`, e.g. `claude-code=RelayA:claude-sonnet-4-5`.
        #[arg(short, long = "map", value_name = "AGENT=PROVIDER[:MODEL]", required = true)]
        mappings: Vec<String>,
    },
    /// Apply a profile globally (updates CLI config files with automatic backups).
    Apply { profile: String },
    /// Delete a profile.
    Rm { profile: String },
}

#[derive(Subcommand)]
pub enum BackupAction {
    /// List automatic config backups.
    Ls {
        #[arg(long)]
        path: Option<String>,
    },
    /// Restore a config file from a backup.
    Restore { backup_id: String },
}

pub async fn run_provider(client: &Client, action: ProviderAction) -> Result<()> {
    match action {
        ProviderAction::Ls => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            if list.is_empty() {
                println!("No providers configured. See `norn provider presets` or use the desktop app.");
                return Ok(());
            }
            for p in list {
                let auth_desc = if p.auth_style == AuthStyle::OfficialOauth {
                    if p.account_logged_in {
                        match &p.account_label {
                            Some(lbl) => format!("oauth ({lbl})"),
                            None => "oauth (signed in)".into(),
                        }
                    } else {
                        "oauth (not signed in)".into()
                    }
                } else {
                    p.key_hint
                        .clone()
                        .unwrap_or_else(|| if p.has_key { "set".into() } else { "none".into() })
                };
                let url = if p.auth_style == AuthStyle::OfficialOauth {
                    p.account_dir.as_deref().unwrap_or("(isolated)")
                } else if p.base_url.is_empty() {
                    "(default)"
                } else {
                    &p.base_url
                };
                println!(
                    "{}  {:<22} {:<16} {:<24} {}",
                    pick::short(&p.id),
                    p.name,
                    p.api_style.as_str(),
                    auth_desc,
                    url
                );
            }
        }
        ProviderAction::Presets => {
            let presets: Vec<ProviderPreset> = client.call(methods::PROVIDER_PRESETS, json!({})).await?;
            for pr in presets {
                println!(
                    "{:<24} {:<16} {:<30} {}",
                    pr.id,
                    pr.api_style.as_str(),
                    pr.name,
                    if pr.base_url.is_empty() {
                        "(custom URL)"
                    } else {
                        &pr.base_url
                    }
                );
            }
        }
        ProviderAction::Add {
            name,
            preset,
            style,
            base_url,
            key,
            models,
            default_model,
        } => {
            let presets: Vec<ProviderPreset> = client.call(methods::PROVIDER_PRESETS, json!({})).await?;
            let found_preset = match &preset {
                Some(id) => Some(
                    presets
                        .iter()
                        .find(|p| p.id == *id)
                        .ok_or_else(|| anyhow::anyhow!("unknown preset `{id}`"))?
                        .clone(),
                ),
                None => None,
            };
            let api_style = style
                .map(ApiStyle::from)
                .or_else(|| found_preset.as_ref().map(|p| p.api_style))
                .ok_or_else(|| anyhow::anyhow!("specify either --preset or --style"))?;
            let auth_style = found_preset.as_ref().map(|p| p.auth_style).unwrap_or(match api_style {
                ApiStyle::Anthropic => AuthStyle::AnthropicAuthToken,
                ApiStyle::Gemini => AuthStyle::GeminiApiKey,
                ApiStyle::OpenaiChat | ApiStyle::OpenaiResponses => AuthStyle::Bearer,
            });
            let url = base_url
                .or_else(|| found_preset.as_ref().map(|p| p.base_url.clone()))
                .unwrap_or_default();
            let final_models = if models.is_empty() {
                found_preset.as_ref().map(|p| p.models.clone()).unwrap_or_default()
            } else {
                models
            };
            let saved: Provider = client
                .call(
                    methods::PROVIDER_SAVE,
                    ProviderSaveParams {
                        id: None,
                        name,
                        preset_id: preset,
                        api_style,
                        auth_style,
                        base_url: url,
                        api_key: key,
                        clear_key: false,
                        models: final_models,
                        default_model,
                        balance_query: None,
                    },
                )
                .await?;
            println!("saved provider {} ({})", saved.name, pick::short(&saved.id));
        }
        ProviderAction::Rm { provider } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let _: Value = client
                .call(methods::PROVIDER_DELETE, IdParams { id: p.id.clone() })
                .await?;
            println!("deleted provider {}", p.name);
        }
        ProviderAction::Test { provider, model } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let res: ProviderTestResult = client
                .call(
                    methods::PROVIDER_TEST,
                    ProviderTestParams {
                        id: Some(p.id.clone()),
                        model,
                        ..Default::default()
                    },
                )
                .await?;
            if res.ok {
                println!("OK  {} ({}) in {} ms", p.name, res.model, res.latency_ms);
            } else {
                bail!("{} ({}) failed: {}", p.name, res.model, res.message);
            }
        }
        ProviderAction::Balance { provider } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let res: ProviderBalanceResult = client
                .call(methods::PROVIDER_BALANCE, IdParams { id: p.id.clone() })
                .await?;
            if res.ok {
                println!("{}: {}", p.name, res.formatted.as_deref().unwrap_or(&res.message));
            } else {
                bail!("{}: {}", p.name, res.message);
            }
        }
        ProviderAction::Login { provider } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let (cols, rows) = crossterm::terminal::size().unwrap_or((100, 30));
            let res: ProviderLoginResult = client
                .call(
                    methods::PROVIDER_LOGIN,
                    ProviderLoginParams {
                        id: p.id.clone(),
                        cols,
                        rows,
                    },
                )
                .await?;
            eprintln!("running `{}` in {} (Ctrl+] to close)", res.command, res.account_dir);
            attach_login_terminal(client, res.terminal_id, cols, rows).await?;
        }
        ProviderAction::ImportAccount { provider } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let updated: Provider = client
                .call(methods::PROVIDER_IMPORT_ACCOUNT, IdParams { id: p.id.clone() })
                .await?;
            let label = updated.account_label.as_deref().unwrap_or("signed in");
            println!("imported current CLI login into {} ({label})", updated.name);
        }
        ProviderAction::Logout { provider } => {
            let list: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let p = pick_provider(&list, &provider)?;
            let _: Provider = client
                .call(methods::PROVIDER_LOGOUT, IdParams { id: p.id.clone() })
                .await?;
            println!("cleared OAuth credentials for {}", p.name);
        }
    }
    Ok(())
}

async fn attach_login_terminal(client: &Client, terminal_id: u64, cols: u16, rows: u16) -> Result<()> {
    use std::io::Write;
    use tokio::io::AsyncReadExt;

    let (info, mut out) = client.attach_terminal(terminal_id, cols, rows).await?;
    if info.exited {
        while let Some(bytes) = out.recv().await {
            let _ = std::io::stdout().write_all(&bytes);
        }
        return Ok(());
    }
    let _raw = RawMode::enter()?;
    let mut stdin = tokio::io::stdin();
    let mut buf = [0u8; 1024];
    loop {
        tokio::select! {
            chunk = out.recv() => match chunk {
                Some(bytes) => {
                    let mut stdout = std::io::stdout().lock();
                    let _ = stdout.write_all(&bytes);
                    let _ = stdout.flush();
                }
                None => break,
            },
            n = stdin.read(&mut buf) => match n {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if buf[..n].contains(&0x1d) {
                        break;
                    }
                    let _ = client.write_terminal(terminal_id, buf[..n].to_vec()).await;
                }
            }
        }
    }
    let _ = client.detach_terminal(terminal_id).await;
    Ok(())
}

struct RawMode;
impl RawMode {
    fn enter() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}
impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

pub async fn run_profile(client: &Client, action: ProfileAction) -> Result<()> {
    match action {
        ProfileAction::Ls => {
            let profiles: Vec<Profile> = client.call(methods::PROFILE_LIST, json!({})).await?;
            let providers: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            if profiles.is_empty() {
                println!("No profiles yet. Create one with `norn profile save`.");
                return Ok(());
            }
            for pr in profiles {
                let mark = if pr.is_active { "*" } else { " " };
                let desc: Vec<String> = pr
                    .mapping
                    .iter()
                    .map(|(agent, entry)| {
                        let pname = providers
                            .iter()
                            .find(|p| p.id == entry.provider_id)
                            .map(|p| p.name.as_str())
                            .unwrap_or("?");
                        match &entry.model {
                            Some(m) => format!("{agent}={pname}:{m}"),
                            None => format!("{agent}={pname}"),
                        }
                    })
                    .collect();
                println!("{} {}  {:<18} {}", mark, pick::short(&pr.id), pr.name, desc.join(", "));
            }
        }
        ProfileAction::Save { name, mappings } => {
            let providers: Vec<Provider> = client.call(methods::PROVIDER_LIST, json!({})).await?;
            let profiles: Vec<Profile> = client.call(methods::PROFILE_LIST, json!({})).await?;
            let existing_id = profiles
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&name))
                .map(|p| p.id.clone());
            let mut map = BTreeMap::new();
            for spec in mappings {
                let Some((agent_s, rest)) = spec.split_once('=') else {
                    bail!("invalid mapping `{spec}` (expected AGENT=PROVIDER[:MODEL])");
                };
                let agent = match agent_s {
                    "claude" | "claude-code" => AgentKind::ClaudeCode,
                    "codex" => AgentKind::Codex,
                    _ => bail!("unsupported agent `{agent_s}` (use claude-code or codex)"),
                };
                let (prov_q, model) = match rest.split_once(':') {
                    Some((p, m)) => (p, Some(m.to_owned()).filter(|s| !s.is_empty())),
                    None => (rest, None),
                };
                let prov = pick_provider(&providers, prov_q)?;
                map.insert(
                    agent.as_str().to_owned(),
                    ProfileEntry {
                        provider_id: prov.id.clone(),
                        model,
                    },
                );
            }
            let saved: Profile = client
                .call(
                    methods::PROFILE_SAVE,
                    ProfileSaveParams {
                        id: existing_id,
                        name,
                        mapping: map,
                    },
                )
                .await?;
            println!("saved profile {} ({})", saved.name, pick::short(&saved.id));
        }
        ProfileAction::Apply { profile } => {
            let profiles: Vec<Profile> = client.call(methods::PROFILE_LIST, json!({})).await?;
            let pr = pick_profile(&profiles, &profile)?;
            let res: ProfileApplyResult = client
                .call(methods::PROFILE_APPLY, IdParams { id: pr.id.clone() })
                .await?;
            println!("applied profile {}", pr.name);
            for f in res.written_files {
                let bak = f
                    .backup_id
                    .as_deref()
                    .map(|id| format!(" (backup {})", pick::short(id)))
                    .unwrap_or_default();
                println!("  {} -> {}{}", f.agent.display_name(), f.path, bak);
            }
            for w in res.warnings {
                eprintln!("note: {w}");
            }
        }
        ProfileAction::Rm { profile } => {
            let profiles: Vec<Profile> = client.call(methods::PROFILE_LIST, json!({})).await?;
            let pr = pick_profile(&profiles, &profile)?;
            let _: Value = client
                .call(methods::PROFILE_DELETE, IdParams { id: pr.id.clone() })
                .await?;
            println!("deleted profile {}", pr.name);
        }
    }
    Ok(())
}

pub async fn run_backup(client: &Client, action: BackupAction) -> Result<()> {
    match action {
        BackupAction::Ls { path } => {
            let list: Vec<ConfigBackup> = client
                .call(
                    methods::BACKUP_LIST,
                    BackupListParams {
                        target_path: path,
                        agent: None,
                        include_content: false,
                    },
                )
                .await?;
            if list.is_empty() {
                println!("No config backups yet.");
                return Ok(());
            }
            for b in list {
                println!(
                    "{}  {:<12} {:>6} B  {:<28} {}",
                    pick::short(&b.id),
                    b.agent.as_str(),
                    b.size_bytes,
                    b.reason,
                    b.target_path
                );
            }
        }
        BackupAction::Restore { backup_id } => {
            let list: Vec<ConfigBackup> = client.call(methods::BACKUP_LIST, BackupListParams::default()).await?;
            let q = backup_id.trim().to_ascii_lowercase();
            let matched: Vec<_> = list
                .iter()
                .filter(|b| {
                    let id = b.id.to_ascii_lowercase();
                    id == q || id.ends_with(&q)
                })
                .collect();
            let target = match matched.as_slice() {
                [one] => one,
                [] => bail!("no backup matches `{backup_id}`"),
                _ => bail!("`{backup_id}` matches multiple backups; give more characters"),
            };
            let res: BackupRestoreResult = client
                .call(methods::BACKUP_RESTORE, IdParams { id: target.id.clone() })
                .await?;
            println!("restored {}", res.restored_path);
            if let Some(safety) = res.safety_backup_id {
                println!("  previous state saved as backup {}", pick::short(&safety));
            }
        }
    }
    Ok(())
}

pub async fn run_usage(client: &Client, days: u32, refresh: bool) -> Result<()> {
    let summary: UsageSummary = if refresh {
        let _: UsageSummary = client.call(methods::USAGE_REFRESH, json!({})).await?;
        client
            .call(methods::USAGE_SUMMARY, UsageSummaryParams { days: Some(days) })
            .await?
    } else {
        client
            .call(methods::USAGE_SUMMARY, UsageSummaryParams { days: Some(days) })
            .await?
    };
    println!(
        "Today:       {}  ({} tokens)",
        fmt_usd(summary.today_cost_micros),
        fmt_tokens(summary.today_tokens)
    );
    println!(
        "Last {:>2}d:    {}  ({} tokens)",
        summary.period_days,
        fmt_usd(summary.period_cost_micros),
        fmt_tokens(summary.period_tokens)
    );
    if !summary.by_model.is_empty() {
        println!();
        println!("By model:");
        for m in &summary.by_model {
            let total_tok = m.input_tokens + m.output_tokens + m.cache_read_tokens + m.cache_write_tokens;
            println!(
                "  {:<32} {:>10}  {:>10} tok  ({} req)",
                m.key,
                fmt_usd(m.cost_micros),
                fmt_tokens(total_tok),
                m.requests
            );
        }
    }
    if !summary.unpriced_models.is_empty() {
        println!();
        println!("Unpriced models: {}", summary.unpriced_models.join(", "));
    }
    Ok(())
}

pub fn pick_provider<'a>(list: &'a [Provider], query: &str) -> Result<&'a Provider> {
    let q = query.trim();
    let ql = q.to_ascii_lowercase();
    let matches: Vec<_> = list
        .iter()
        .filter(|p| {
            let id = p.id.to_ascii_lowercase();
            id == ql || id.ends_with(&ql) || p.name.eq_ignore_ascii_case(q)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("no provider matches `{query}`"),
        _ => bail!("`{query}` matches multiple providers"),
    }
}

pub fn pick_profile<'a>(list: &'a [Profile], query: &str) -> Result<&'a Profile> {
    let q = query.trim();
    let ql = q.to_ascii_lowercase();
    let matches: Vec<_> = list
        .iter()
        .filter(|p| {
            let id = p.id.to_ascii_lowercase();
            id == ql || id.ends_with(&ql) || p.name.eq_ignore_ascii_case(q)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("no profile matches `{query}`"),
        _ => bail!("`{query}` matches multiple profiles"),
    }
}

fn fmt_usd(micros: i64) -> String {
    format!("${:.4}", micros as f64 / 1_000_000.0)
}

fn fmt_tokens(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
