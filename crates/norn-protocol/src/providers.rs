//! Domain entities and RPC parameter/result types for M2: providers, presets,
//! profiles, configuration backups, usage tracking and model pricing.
//! See `docs/modules/providers.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::model::AgentKind;

/// Method names added in M2.
pub mod methods {
    pub const PROVIDER_PRESETS: &str = "provider.presets";
    pub const PROVIDER_LIST: &str = "provider.list";
    pub const PROVIDER_SAVE: &str = "provider.save";
    pub const PROVIDER_DELETE: &str = "provider.delete";
    pub const PROVIDER_TEST: &str = "provider.test";
    pub const PROVIDER_BALANCE: &str = "provider.balance";
    pub const PROVIDER_LOGIN: &str = "provider.login";
    pub const PROVIDER_IMPORT_ACCOUNT: &str = "provider.importAccount";
    pub const PROVIDER_LOGOUT: &str = "provider.logout";

    pub const PROFILE_LIST: &str = "profile.list";
    pub const PROFILE_SAVE: &str = "profile.save";
    pub const PROFILE_DELETE: &str = "profile.delete";
    pub const PROFILE_APPLY: &str = "profile.apply";

    pub const BACKUP_LIST: &str = "backup.list";
    pub const BACKUP_RESTORE: &str = "backup.restore";

    pub const USAGE_SUMMARY: &str = "usage.summary";
    pub const USAGE_REFRESH: &str = "usage.refresh";

    pub const PRICING_LIST: &str = "pricing.list";
    pub const PRICING_SAVE: &str = "pricing.save";
}

/// Event topics added in M2.
pub mod topics {
    pub const PROVIDER_CHANGED: &str = "provider.changed";
    pub const PROVIDER_REMOVED: &str = "provider.removed";
    pub const PROFILE_CHANGED: &str = "profile.changed";
    pub const PROFILE_REMOVED: &str = "profile.removed";
    pub const USAGE_UPDATED: &str = "usage.updated";
}

// ---------------------------------------------------------------- enums

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "protocol/")]
pub enum ApiStyle {
    Anthropic,
    OpenaiResponses,
    OpenaiChat,
    Gemini,
}

impl ApiStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenaiResponses => "openai-responses",
            Self::OpenaiChat => "openai-chat",
            Self::Gemini => "gemini",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "anthropic" => Some(Self::Anthropic),
            "openai-responses" => Some(Self::OpenaiResponses),
            "openai-chat" => Some(Self::OpenaiChat),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "protocol/")]
pub enum AuthStyle {
    /// `x-api-key` header; Claude Code `ANTHROPIC_API_KEY`.
    AnthropicApiKey,
    /// `Authorization: Bearer` header; Claude Code `ANTHROPIC_AUTH_TOKEN`.
    AnthropicAuthToken,
    /// `Authorization: Bearer` header; OpenAI / Codex / OpenRouter.
    Bearer,
    /// `x-goog-api-key` header; Gemini.
    GeminiApiKey,
    /// Official CLI OAuth subscription login (isolated `CLAUDE_CONFIG_DIR` / `CODEX_HOME`).
    OfficialOauth,
}

impl AuthStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicApiKey => "anthropic-api-key",
            Self::AnthropicAuthToken => "anthropic-auth-token",
            Self::Bearer => "bearer",
            Self::GeminiApiKey => "gemini-api-key",
            Self::OfficialOauth => "official-oauth",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "anthropic-api-key" => Some(Self::AnthropicApiKey),
            "anthropic-auth-token" => Some(Self::AnthropicAuthToken),
            "bearer" => Some(Self::Bearer),
            "gemini-api-key" => Some(Self::GeminiApiKey),
            "official-oauth" => Some(Self::OfficialOauth),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "protocol/")]
pub enum PresetCategory {
    Official,
    Relay,
    Compatible,
}

// ---------------------------------------------------------------- entities

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderPreset {
    pub id: String,
    pub name: String,
    pub name_zh: String,
    pub category: PresetCategory,
    pub api_style: ApiStyle,
    pub auth_style: AuthStyle,
    pub base_url: String,
    pub models: Vec<String>,
    pub supported_agents: Vec<AgentKind>,
    pub notes: String,
    pub notes_zh: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct BalanceQuery {
    /// Endpoint to query. May contain `{{apiKey}}` in query params if needed.
    pub url: String,
    /// HTTP method (`GET` or `POST`, default `GET`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub method: Option<String>,
    /// Dot-separated path to extract the numeric balance from the JSON reply,
    /// e.g. `data.total_available`.
    pub json_path: String,
    /// Display unit, e.g. `USD` or `CNY`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unit: Option<String>,
    /// Optional divisor applied to the raw number (e.g. `500000` for quota units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub divisor: Option<f64>,
    /// Custom auth header name (default `Authorization` with `Bearer <key>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub auth_header: Option<String>,
}

/// Public view of a saved provider. Never includes the raw API key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub preset_id: Option<String>,
    pub api_style: ApiStyle,
    pub auth_style: AuthStyle,
    pub base_url: String,
    pub has_key: bool,
    /// Masked preview of the stored key, e.g. `sk-ant-...a9f2`.
    pub key_hint: Option<String>,
    /// Managed isolated config directory for `official-oauth` accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_dir: Option<String>,
    /// True when local OAuth credentials are present in `account_dir`.
    #[serde(default)]
    pub account_logged_in: bool,
    /// Optional non-secret label extracted from OAuth metadata (e.g. account email).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_label: Option<String>,
    pub models: Vec<String>,
    pub default_model: Option<String>,
    pub balance_query: Option<BalanceQuery>,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    #[ts(type = "number")]
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProfileEntry {
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
}

/// A named set of `agent_kind -> { provider_id, model }` mappings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Keyed by `AgentKind` kebab-case string (`"claude-code"`, `"codex"`).
    pub mapping: BTreeMap<String, ProfileEntry>,
    pub is_active: bool,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    #[ts(type = "number")]
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct AppliedFile {
    pub agent: AgentKind,
    pub path: String,
    pub backup_id: Option<String>,
    pub wrote_plaintext_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProfileApplyResult {
    pub profile_id: String,
    pub written_files: Vec<AppliedFile>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ConfigBackup {
    pub id: String,
    pub agent: AgentKind,
    pub target_path: String,
    /// False if the target file did not exist before Norn wrote it.
    pub existed: bool,
    pub sha256: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
    pub reason: String,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    /// Present when requested with `includeContent: true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct BackupRestoreResult {
    pub restored_path: String,
    pub safety_backup_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ModelPrice {
    /// Exact model id or prefix (longest prefix match wins).
    pub model: String,
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub cache_read_per_million: f64,
    pub cache_write_per_million: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct UsageBreakdown {
    pub key: String,
    #[ts(type = "number")]
    pub input_tokens: i64,
    #[ts(type = "number")]
    pub output_tokens: i64,
    #[ts(type = "number")]
    pub cache_read_tokens: i64,
    #[ts(type = "number")]
    pub cache_write_tokens: i64,
    /// Cost in micro-USD (1 USD = 1_000_000).
    #[ts(type = "number")]
    pub cost_micros: i64,
    #[ts(type = "number")]
    pub requests: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct UsageSummary {
    /// Today's cost (since local midnight) in micro-USD.
    #[ts(type = "number")]
    pub today_cost_micros: i64,
    #[ts(type = "number")]
    pub today_tokens: i64,
    pub period_days: u32,
    #[ts(type = "number")]
    pub period_cost_micros: i64,
    #[ts(type = "number")]
    pub period_tokens: i64,
    pub by_agent: Vec<UsageBreakdown>,
    pub by_model: Vec<UsageBreakdown>,
    pub unpriced_models: Vec<String>,
    #[ts(type = "number")]
    pub last_scanned_ms: i64,
}

// ---------------------------------------------------------------- params

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderSaveParams {
    /// Omit to create a new provider; set to update an existing one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset_id: Option<String>,
    pub api_style: ApiStyle,
    pub auth_style: AuthStyle,
    pub base_url: String,
    /// New API key to store in the secret store. Omit to keep existing key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub api_key: Option<String>,
    /// True to remove any stored API key for this provider.
    #[serde(default)]
    pub clear_key: bool,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub balance_query: Option<BalanceQuery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderTestParams {
    /// Existing provider id to test. May be omitted when testing an unsaved draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub api_style: Option<ApiStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub auth_style: Option<AuthStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderTestResult {
    pub ok: bool,
    #[ts(type = "number")]
    pub latency_ms: u64,
    pub http_status: Option<u16>,
    pub model: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderBalanceResult {
    pub ok: bool,
    pub raw_value: Option<f64>,
    pub formatted: Option<String>,
    pub unit: Option<String>,
    pub message: String,
    #[ts(type = "number")]
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderLoginParams {
    pub id: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProviderLoginResult {
    #[ts(type = "number")]
    pub terminal_id: u64,
    pub account_dir: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct ProfileSaveParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    pub name: String,
    pub mapping: BTreeMap<String, ProfileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct BackupListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent: Option<AgentKind>,
    #[serde(default)]
    pub include_content: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct UsageSummaryParams {
    /// Period length in days for breakdown (default 7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub days: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "protocol/")]
pub struct PricingSaveParams {
    pub prices: Vec<ModelPrice>,
}
