//! SQLite storage for M2 entities: providers, profiles, config backups,
//! usage events and transcript scan cursors.

use std::collections::BTreeMap;

use norn_protocol::model::AgentKind;
use norn_protocol::providers::{ApiStyle, AuthStyle, BalanceQuery, ConfigBackup, Profile, ProfileEntry, Provider};
use rusqlite::{OptionalExtension, Row, params};

use crate::{Db, DbError};

/// Keep at most this many backups per target config path.
pub const MAX_BACKUPS_PER_TARGET: usize = 20;

/// Stored provider row, including the secret reference (which is not sent to clients).
#[derive(Debug, Clone)]
pub struct ProviderRecord {
    pub provider: Provider,
    pub secret_ref: Option<String>,
}

/// Raw backup row including bytes.
#[derive(Debug, Clone)]
pub struct BackupRecord {
    pub meta: ConfigBackup,
    pub bytes: Vec<u8>,
}

/// A single usage record persisted to `usage_event`.
#[derive(Debug, Clone)]
pub struct UsageRecord {
    pub ts: i64,
    pub session_id: Option<String>,
    pub agent: AgentKind,
    pub provider_id: Option<String>,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_micros: i64,
    pub source: String,
    pub dedup_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageCursor {
    pub file_path: String,
    pub agent: AgentKind,
    pub mtime_ms: i64,
    pub file_size: i64,
    pub updated_at: i64,
}

const PROVIDER_COLS: &str = "id, name, preset_id, api_style, auth_style, base_url, secret_ref, key_hint, \
                             models_json, default_model, balance_query_json, created_at, updated_at";

fn provider_row(r: &Row<'_>) -> rusqlite::Result<ProviderRecord> {
    let api_style: String = r.get(3)?;
    let auth_style: String = r.get(4)?;
    let secret_ref: Option<String> = r.get(6)?;
    let key_hint: Option<String> = r.get(7)?;
    let models_json: String = r.get(8)?;
    let balance_query_json: Option<String> = r.get(10)?;
    let models: Vec<String> = serde_json::from_str(&models_json).unwrap_or_default();
    let balance_query: Option<BalanceQuery> = balance_query_json.and_then(|s| serde_json::from_str(&s).ok());
    Ok(ProviderRecord {
        provider: Provider {
            id: r.get(0)?,
            name: r.get(1)?,
            preset_id: r.get(2)?,
            api_style: ApiStyle::parse(&api_style).unwrap_or(ApiStyle::Anthropic),
            auth_style: AuthStyle::parse(&auth_style).unwrap_or(AuthStyle::Bearer),
            base_url: r.get(5)?,
            has_key: secret_ref.is_some(),
            key_hint,
            account_dir: None,
            account_logged_in: false,
            account_label: None,
            models,
            default_model: r.get(9)?,
            balance_query,
            created_at_ms: r.get(11)?,
            updated_at_ms: r.get(12)?,
        },
        secret_ref,
    })
}

const PROFILE_COLS: &str = "id, name, mapping_json, is_active, created_at, updated_at";

fn profile_row(r: &Row<'_>) -> rusqlite::Result<Profile> {
    let mapping_json: String = r.get(2)?;
    let mapping: BTreeMap<String, ProfileEntry> = serde_json::from_str(&mapping_json).unwrap_or_default();
    let active: i64 = r.get(3)?;
    Ok(Profile {
        id: r.get(0)?,
        name: r.get(1)?,
        mapping,
        is_active: active != 0,
        created_at_ms: r.get(4)?,
        updated_at_ms: r.get(5)?,
    })
}

const BACKUP_COLS: &str = "id, agent, target_path, existed, content, sha256, reason, created_at";

fn backup_row(r: &Row<'_>) -> rusqlite::Result<BackupRecord> {
    let agent_s: String = r.get(1)?;
    let existed: i64 = r.get(3)?;
    let bytes: Vec<u8> = r.get(4)?;
    let size_bytes = bytes.len() as u64;
    Ok(BackupRecord {
        meta: ConfigBackup {
            id: r.get(0)?,
            agent: AgentKind::parse(&agent_s).unwrap_or(AgentKind::Shell),
            target_path: r.get(2)?,
            existed: existed != 0,
            sha256: r.get(5)?,
            size_bytes,
            reason: r.get(6)?,
            created_at_ms: r.get(7)?,
            content: None,
        },
        bytes,
    })
}

impl Db {
    // --------------------------------------------------------- providers

    pub fn providers(&self) -> Result<Vec<ProviderRecord>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROVIDER_COLS} FROM provider ORDER BY name COLLATE NOCASE"
        ))?;
        Ok(stmt.query_map([], provider_row)?.collect::<Result<_, _>>()?)
    }

    pub fn provider(&self, id: &str) -> Result<Option<ProviderRecord>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PROVIDER_COLS} FROM provider WHERE id = ?1"),
                [id],
                provider_row,
            )
            .optional()?)
    }

    pub fn upsert_provider(&self, rec: &ProviderRecord) -> Result<(), DbError> {
        let p = &rec.provider;
        let models_json = serde_json::to_string(&p.models).map_err(|e| DbError::Invalid(e.to_string()))?;
        let balance_json = p
            .balance_query
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| DbError::Invalid(e.to_string()))?;
        self.conn().execute(
            &format!(
                "INSERT INTO provider ({PROVIDER_COLS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   preset_id = excluded.preset_id,
                   api_style = excluded.api_style,
                   auth_style = excluded.auth_style,
                   base_url = excluded.base_url,
                   secret_ref = excluded.secret_ref,
                   key_hint = excluded.key_hint,
                   models_json = excluded.models_json,
                   default_model = excluded.default_model,
                   balance_query_json = excluded.balance_query_json,
                   updated_at = excluded.updated_at"
            ),
            params![
                p.id,
                p.name,
                p.preset_id,
                p.api_style.as_str(),
                p.auth_style.as_str(),
                p.base_url,
                rec.secret_ref,
                p.key_hint,
                models_json,
                p.default_model,
                balance_json,
                p.created_at_ms,
                p.updated_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn delete_provider(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM provider WHERE id = ?1", [id])? > 0)
    }

    // ---------------------------------------------------------- profiles

    pub fn profiles(&self) -> Result<Vec<Profile>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROFILE_COLS} FROM profile ORDER BY is_active DESC, name COLLATE NOCASE"
        ))?;
        Ok(stmt.query_map([], profile_row)?.collect::<Result<_, _>>()?)
    }

    pub fn profile(&self, id: &str) -> Result<Option<Profile>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {PROFILE_COLS} FROM profile WHERE id = ?1"),
                [id],
                profile_row,
            )
            .optional()?)
    }

    pub fn upsert_profile(&self, p: &Profile) -> Result<(), DbError> {
        let mapping_json = serde_json::to_string(&p.mapping).map_err(|e| DbError::Invalid(e.to_string()))?;
        self.conn().execute(
            &format!(
                "INSERT INTO profile ({PROFILE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   mapping_json = excluded.mapping_json,
                   updated_at = excluded.updated_at"
            ),
            params![
                p.id,
                p.name,
                mapping_json,
                i64::from(p.is_active),
                p.created_at_ms,
                p.updated_at_ms
            ],
        )?;
        Ok(())
    }

    pub fn set_active_profile(&self, id: &str) -> Result<bool, DbError> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        tx.execute("UPDATE profile SET is_active = 0 WHERE is_active != 0", [])?;
        let n = tx.execute(
            "UPDATE profile SET is_active = 1, updated_at = ?2 WHERE id = ?1",
            params![id, crate::now_ms()],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    pub fn delete_profile(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM profile WHERE id = ?1", [id])? > 0)
    }

    // ----------------------------------------------------- config_backup

    /// Inserts a backup and prunes old entries for the same `target_path`
    /// beyond [`MAX_BACKUPS_PER_TARGET`].
    pub fn insert_backup(
        &self,
        agent: AgentKind,
        target_path: &str,
        existed: bool,
        bytes: &[u8],
        sha256: &str,
        reason: &str,
    ) -> Result<ConfigBackup, DbError> {
        let id = crate::store::new_id();
        let created_at = crate::now_ms();
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            &format!("INSERT INTO config_backup ({BACKUP_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"),
            params![
                id,
                agent.as_str(),
                target_path,
                i64::from(existed),
                bytes,
                sha256,
                reason,
                created_at
            ],
        )?;
        tx.execute(
            "DELETE FROM config_backup
             WHERE target_path = ?1 AND id NOT IN (
                 SELECT id FROM config_backup WHERE target_path = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2
             )",
            params![target_path, MAX_BACKUPS_PER_TARGET as i64],
        )?;
        tx.commit()?;
        Ok(ConfigBackup {
            id,
            agent,
            target_path: target_path.to_owned(),
            existed,
            sha256: sha256.to_owned(),
            size_bytes: bytes.len() as u64,
            reason: reason.to_owned(),
            created_at_ms: created_at,
            content: None,
        })
    }

    pub fn backups(
        &self,
        target_path: Option<&str>,
        agent: Option<AgentKind>,
        include_content: bool,
    ) -> Result<Vec<ConfigBackup>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {BACKUP_COLS} FROM config_backup
             WHERE (?1 IS NULL OR target_path = ?1)
               AND (?2 IS NULL OR agent = ?2)
             ORDER BY created_at DESC, id DESC
             LIMIT 100"
        ))?;
        let agent_s = agent.map(AgentKind::as_str);
        let rows = stmt
            .query_map(params![target_path, agent_s], backup_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|mut r| {
                if include_content {
                    r.meta.content = Some(String::from_utf8_lossy(&r.bytes).into_owned());
                }
                r.meta
            })
            .collect())
    }

    pub fn backup(&self, id: &str) -> Result<Option<BackupRecord>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {BACKUP_COLS} FROM config_backup WHERE id = ?1"),
                [id],
                backup_row,
            )
            .optional()?)
    }

    // ------------------------------------------------------- usage_event

    pub fn upsert_usage_events(&self, events: &[UsageRecord]) -> Result<usize, DbError> {
        if events.is_empty() {
            return Ok(0);
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let mut count = 0;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO usage_event (
                    ts, session_id, agent, provider_id, model,
                    input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                    cost_micros, source, dedup_key
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(dedup_key) DO UPDATE SET
                    ts = excluded.ts,
                    model = excluded.model,
                    input_tokens = excluded.input_tokens,
                    output_tokens = excluded.output_tokens,
                    cache_read_tokens = excluded.cache_read_tokens,
                    cache_write_tokens = excluded.cache_write_tokens,
                    cost_micros = excluded.cost_micros",
            )?;
            for e in events {
                stmt.execute(params![
                    e.ts,
                    e.session_id,
                    e.agent.as_str(),
                    e.provider_id,
                    e.model,
                    e.input_tokens,
                    e.output_tokens,
                    e.cache_read_tokens,
                    e.cache_write_tokens,
                    e.cost_micros,
                    e.source,
                    e.dedup_key,
                ])?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Recomputes `cost_micros` for every stored usage event using `calc`.
    pub fn reprice_usage_events<F>(&self, mut calc: F) -> Result<(), DbError>
    where
        F: FnMut(&str, i64, i64, i64, i64) -> i64,
    {
        let conn = self.conn();
        let rows: Vec<(i64, String, i64, i64, i64, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT id, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens FROM usage_event",
            )?;
            stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })?
            .collect::<Result<_, _>>()?
        };
        let tx = conn.unchecked_transaction()?;
        {
            let mut upd = tx.prepare("UPDATE usage_event SET cost_micros = ?2 WHERE id = ?1")?;
            for (id, model, inp, out, cr, cw) in rows {
                let cost = calc(&model, inp, out, cr, cw);
                upd.execute(params![id, cost])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn usage_events_since(&self, since_ms: i64) -> Result<Vec<UsageRecord>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT ts, session_id, agent, provider_id, model,
                    input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                    cost_micros, source, dedup_key
             FROM usage_event WHERE ts >= ?1",
        )?;
        Ok(stmt
            .query_map([since_ms], |r| {
                let agent_s: String = r.get(2)?;
                Ok(UsageRecord {
                    ts: r.get(0)?,
                    session_id: r.get(1)?,
                    agent: AgentKind::parse(&agent_s).unwrap_or(AgentKind::Shell),
                    provider_id: r.get(3)?,
                    model: r.get(4)?,
                    input_tokens: r.get(5)?,
                    output_tokens: r.get(6)?,
                    cache_read_tokens: r.get(7)?,
                    cache_write_tokens: r.get(8)?,
                    cost_micros: r.get(9)?,
                    source: r.get(10)?,
                    dedup_key: r.get(11)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    // ------------------------------------------------------ usage_cursor

    pub fn usage_cursor(&self, file_path: &str) -> Result<Option<UsageCursor>, DbError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT file_path, agent, mtime_ms, file_size, updated_at FROM usage_cursor WHERE file_path = ?1",
                [file_path],
                |r| {
                    let agent_s: String = r.get(1)?;
                    Ok(UsageCursor {
                        file_path: r.get(0)?,
                        agent: AgentKind::parse(&agent_s).unwrap_or(AgentKind::Shell),
                        mtime_ms: r.get(2)?,
                        file_size: r.get(3)?,
                        updated_at: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_usage_cursor(&self, c: &UsageCursor) -> Result<(), DbError> {
        self.conn().execute(
            "INSERT INTO usage_cursor (file_path, agent, mtime_ms, file_size, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(file_path) DO UPDATE SET
               mtime_ms = excluded.mtime_ms,
               file_size = excluded.file_size,
               updated_at = excluded.updated_at",
            params![c.file_path, c.agent.as_str(), c.mtime_ms, c.file_size, c.updated_at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_profile_and_backup_pruning() {
        let db = Db::open_in_memory().unwrap();
        let rec = ProviderRecord {
            provider: Provider {
                id: "p1".into(),
                name: "Relay A".into(),
                preset_id: Some("anthropic-relay".into()),
                api_style: ApiStyle::Anthropic,
                auth_style: AuthStyle::AnthropicAuthToken,
                base_url: "https://a.example".into(),
                has_key: true,
                key_hint: Some("sk-...1234".into()),
                account_dir: None,
                account_logged_in: false,
                account_label: None,
                models: vec!["claude-sonnet-4-5".into()],
                default_model: Some("claude-sonnet-4-5".into()),
                balance_query: None,
                created_at_ms: 10,
                updated_at_ms: 10,
            },
            secret_ref: Some("provider:p1".into()),
        };
        db.upsert_provider(&rec).unwrap();
        assert_eq!(db.providers().unwrap().len(), 1);
        assert_eq!(db.provider("p1").unwrap().unwrap().provider.name, "Relay A");

        let mut mapping = BTreeMap::new();
        mapping.insert(
            "claude-code".into(),
            ProfileEntry {
                provider_id: "p1".into(),
                model: Some("claude-sonnet-4-5".into()),
            },
        );
        let prof = Profile {
            id: "pr1".into(),
            name: "Work".into(),
            mapping,
            is_active: false,
            created_at_ms: 10,
            updated_at_ms: 10,
        };
        db.upsert_profile(&prof).unwrap();
        assert!(db.set_active_profile("pr1").unwrap());
        assert!(db.profile("pr1").unwrap().unwrap().is_active);

        for i in 0..(MAX_BACKUPS_PER_TARGET + 5) {
            db.insert_backup(
                AgentKind::ClaudeCode,
                "/tmp/settings.json",
                true,
                format!("v{i}").as_bytes(),
                "abc",
                "test",
            )
            .unwrap();
        }
        let kept = db.backups(Some("/tmp/settings.json"), None, false).unwrap();
        assert_eq!(kept.len(), MAX_BACKUPS_PER_TARGET);
    }
}
