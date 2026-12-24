//! Transcript-based token usage & cost tracking for Claude Code and Codex
//! (design 10.3). Scans local CLI JSONL logs incrementally using file mtime
//! and size cursors, deduplicates records, and computes micro-USD costs from
//! the pricing table.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Local, TimeZone};
use norn_protocol::model::AgentKind;
use norn_protocol::providers::{ModelPrice, UsageBreakdown, UsageSummary};
use serde_json::Value;

use crate::config_writer::{claude_config_dir, codex_home_dir, sha256_hex};
use crate::presets::{cost_micros, find_price};
use crate::provider_store::{UsageCursor, UsageRecord};
use crate::{Db, DbError};

#[derive(Debug, Default)]
pub struct ScanReport {
    pub files_scanned: usize,
    pub events_upserted: usize,
}

/// Incrementally scans Claude Code and Codex transcript JSONL files (both
/// primary CLI directories and any Norn-managed isolated official account
/// directories) and upserts usage events into SQLite.
pub fn scan_transcripts<F>(
    db: &Db,
    env: &BTreeMap<String, String>,
    extra_claude_dirs: &[PathBuf],
    extra_codex_dirs: &[PathBuf],
    prices: &[ModelPrice],
    should_stop: F,
) -> Result<ScanReport, DbError>
where
    F: Fn() -> bool,
{
    let mut report = ScanReport::default();

    let mut claude_roots = Vec::new();
    if let Some(d) = claude_config_dir(env) {
        claude_roots.push(d);
    }
    claude_roots.extend(extra_claude_dirs.iter().cloned());
    let mut claude_files = Vec::new();
    for root in claude_roots {
        collect_jsonl(&root.join("projects"), &mut claude_files, 3);
    }
    for path in claude_files {
        if should_stop() {
            return Ok(report);
        }
        if scan_one_file(db, AgentKind::ClaudeCode, &path, prices, parse_claude_file)? {
            report.files_scanned += 1;
        }
    }

    let mut codex_roots = Vec::new();
    if let Some(d) = codex_home_dir(env) {
        codex_roots.push(d);
    }
    codex_roots.extend(extra_codex_dirs.iter().cloned());
    let mut codex_files = Vec::new();
    for root in codex_roots {
        collect_jsonl(&root.join("sessions"), &mut codex_files, 6);
    }
    for path in codex_files {
        if should_stop() {
            return Ok(report);
        }
        if scan_one_file(db, AgentKind::Codex, &path, prices, parse_codex_file)? {
            report.files_scanned += 1;
        }
    }

    Ok(report)
}

fn scan_one_file<F>(db: &Db, agent: AgentKind, path: &Path, prices: &[ModelPrice], parser: F) -> Result<bool, DbError>
where
    F: Fn(&Path, &[ModelPrice]) -> std::io::Result<Vec<UsageRecord>>,
{
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(false);
    };
    let file_size = meta.len() as i64;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let path_str = path.display().to_string();

    if let Some(cur) = db.usage_cursor(&path_str)?
        && cur.mtime_ms == mtime_ms
        && cur.file_size == file_size
    {
        return Ok(false);
    }

    let records = match parser(path, prices) {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!(path = %path_str, error = %e, "skipping unreadable transcript");
            return Ok(false);
        }
    };
    db.upsert_usage_events(&records)?;
    db.set_usage_cursor(&UsageCursor {
        file_path: path_str,
        agent,
        mtime_ms,
        file_size,
        updated_at: crate::now_ms(),
    })?;
    Ok(true)
}

fn collect_jsonl(dir: &Path, out: &mut Vec<PathBuf>, max_depth: usize) {
    if max_depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            collect_jsonl(&path, out, max_depth - 1);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

/// Parses a Claude Code session JSONL file, deduplicating streamed lines by
/// `requestId` or `message.id`.
fn parse_claude_file(path: &Path, prices: &[ModelPrice]) -> std::io::Result<Vec<UsageRecord>> {
    let file = std::fs::File::open(path)?;
    let reader = BufReader::new(file);
    let path_hash = &sha256_hex(path.to_string_lossy().as_bytes())[..16];
    let mut by_req: BTreeMap<String, UsageRecord> = BTreeMap::new();

    for (idx, line) in reader.lines().enumerate() {
        let Ok(line) = line else { continue };
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(msg) = v.get("message").and_then(Value::as_object) else {
            continue;
        };
        let Some(model) = msg.get("model").and_then(Value::as_str) else {
            continue;
        };
        if model.is_empty() || model == "<synthetic>" {
            continue;
        }
        let Some(usage) = msg.get("usage").and_then(Value::as_object) else {
            continue;
        };
        let input = num(usage.get("input_tokens"));
        let output = num(usage.get("output_tokens"));
        let cache_read = num(usage.get("cache_read_input_tokens"));
        let cache_write = num(usage.get("cache_creation_input_tokens"));
        if input + output + cache_read + cache_write == 0 {
            continue;
        }
        let ts = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_iso_ms)
            .unwrap_or_else(crate::now_ms);
        let req_key = v
            .get("requestId")
            .and_then(Value::as_str)
            .or_else(|| msg.get("id").and_then(Value::as_str))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("line-{idx}"));
        let session_id = v.get("sessionId").and_then(Value::as_str).map(str::to_owned);
        let cost = find_price(prices, model)
            .map(|p| cost_micros(p, input, output, cache_read, cache_write))
            .unwrap_or(0);

        let rec = UsageRecord {
            ts,
            session_id,
            agent: AgentKind::ClaudeCode,
            provider_id: None,
            model: model.to_owned(),
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            cost_micros: cost,
            source: "transcript".into(),
            dedup_key: format!("claude:{path_hash}:{req_key}"),
        };
        // Keep the latest (highest token count) snapshot for a streamed message.
        match by_req.get(&req_key) {
            Some(prev) if prev.output_tokens > rec.output_tokens => {}
            _ => {
                by_req.insert(req_key, rec);
            }
        }
    }

    Ok(by_req.into_values().collect())
}

/// Parses a Codex rollout JSONL file by taking positive deltas of
/// `token_count.info.total_token_usage`.
fn parse_codex_file(path: &Path, prices: &[ModelPrice]) -> std::io::Result<Vec<UsageRecord>> {
    let file = std::fs::File::open(path)?;
    let reader = BufReader::new(file);
    let path_hash = &sha256_hex(path.to_string_lossy().as_bytes())[..16];

    let mut current_model = String::from("codex-unknown");
    let mut session_id: Option<String> = None;
    let mut prev_in = 0i64;
    let mut prev_cached = 0i64;
    let mut prev_cache_write = 0i64;
    let mut prev_out = 0i64;
    let mut prev_total = 0i64;
    let mut out = Vec::new();

    for line in reader.lines() {
        let Ok(line) = line else { continue };
        // Fast substring filter skips ~98% of rollout lines (tool output, messages) without JSON parsing.
        if !line.contains("\"token_count\"") && !line.contains("\"turn_context\"") && !line.contains("\"session_meta\"")
        {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let top_type = v.get("type").and_then(Value::as_str).unwrap_or("");
        let payload = v.get("payload");
        match top_type {
            "session_meta" => {
                if let Some(id) = payload.and_then(|p| p.get("id")).and_then(Value::as_str) {
                    session_id = Some(id.to_owned());
                }
            }
            "turn_context" => {
                if let Some(m) = payload.and_then(|p| p.get("model")).and_then(Value::as_str)
                    && !m.is_empty()
                {
                    current_model = m.to_owned();
                }
            }
            "event_msg" => {
                let Some(p) = payload.and_then(Value::as_object) else {
                    continue;
                };
                if p.get("type").and_then(Value::as_str) != Some("token_count") {
                    continue;
                }
                let Some(tot) = p
                    .get("info")
                    .and_then(|i| i.get("total_token_usage"))
                    .and_then(Value::as_object)
                else {
                    continue;
                };
                let t_in = num(tot.get("input_tokens"));
                let t_cached = num(tot.get("cached_input_tokens"));
                let t_cw = num(tot.get("cache_write_input_tokens"));
                let t_out = num(tot.get("output_tokens"));
                let t_total = num(tot.get("total_tokens")).max(t_in + t_out);
                if t_total <= prev_total {
                    continue;
                }
                let d_in_raw = (t_in - prev_in).max(0);
                let d_cached = (t_cached - prev_cached).max(0);
                let d_cw = (t_cw - prev_cache_write).max(0);
                let d_out = (t_out - prev_out).max(0);
                // OpenAI's `input_tokens` includes `cached_input_tokens`.
                let d_in_uncached = d_in_raw.saturating_sub(d_cached);
                prev_in = t_in;
                prev_cached = t_cached;
                prev_cache_write = t_cw;
                prev_out = t_out;
                prev_total = t_total;

                if d_in_uncached + d_cached + d_cw + d_out == 0 {
                    continue;
                }
                let ts = v
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_iso_ms)
                    .unwrap_or_else(crate::now_ms);
                let cost = find_price(prices, &current_model)
                    .map(|pr| cost_micros(pr, d_in_uncached, d_out, d_cached, d_cw))
                    .unwrap_or(0);
                out.push(UsageRecord {
                    ts,
                    session_id: session_id.clone(),
                    agent: AgentKind::Codex,
                    provider_id: None,
                    model: current_model.clone(),
                    input_tokens: d_in_uncached,
                    output_tokens: d_out,
                    cache_read_tokens: d_cached,
                    cache_write_tokens: d_cw,
                    cost_micros: cost,
                    source: "transcript".into(),
                    dedup_key: format!("codex:{path_hash}:{t_total}"),
                });
            }
            _ => {}
        }
    }

    Ok(out)
}

fn num(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_i64).unwrap_or(0).max(0)
}

fn parse_iso_ms(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.timestamp_millis())
}

/// Computes local midnight (00:00:00) in UTC milliseconds, offset by `days_ago`.
pub fn local_midnight_ms(days_ago: u32) -> i64 {
    let today = Local::now().date_naive();
    let target = today
        .checked_sub_days(chrono::Days::new(u64::from(days_ago)))
        .unwrap_or(today);
    let naive = target.and_hms_opt(0, 0, 0).expect("valid midnight");
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

/// Builds a summary for today and the last `period_days` days.
pub fn summarize_usage(
    db: &Db,
    prices: &[ModelPrice],
    period_days: u32,
    last_scanned_ms: i64,
) -> Result<UsageSummary, DbError> {
    let period_days = period_days.clamp(1, 365);
    let today_start = local_midnight_ms(0);
    let period_start = local_midnight_ms(period_days.saturating_sub(1));
    let events = db.usage_events_since(period_start.min(today_start))?;

    let mut today_cost_micros = 0i64;
    let mut today_tokens = 0i64;
    let mut period_cost_micros = 0i64;
    let mut period_tokens = 0i64;
    let mut by_agent: BTreeMap<String, UsageBreakdown> = BTreeMap::new();
    let mut by_model: BTreeMap<String, UsageBreakdown> = BTreeMap::new();
    let mut unpriced = BTreeSet::new();

    for e in events {
        let tokens = e.input_tokens + e.output_tokens + e.cache_read_tokens + e.cache_write_tokens;
        if e.ts >= today_start {
            today_cost_micros += e.cost_micros;
            today_tokens += tokens;
        }
        if e.ts >= period_start {
            period_cost_micros += e.cost_micros;
            period_tokens += tokens;
            add_breakdown(&mut by_agent, e.agent.as_str(), &e);
            add_breakdown(&mut by_model, &e.model, &e);
            if find_price(prices, &e.model).is_none() {
                unpriced.insert(e.model);
            }
        }
    }

    let mut by_agent: Vec<_> = by_agent.into_values().collect();
    by_agent.sort_by(|a, b| b.cost_micros.cmp(&a.cost_micros));
    let mut by_model: Vec<_> = by_model.into_values().collect();
    by_model.sort_by(|a, b| b.cost_micros.cmp(&a.cost_micros));

    Ok(UsageSummary {
        today_cost_micros,
        today_tokens,
        period_days,
        period_cost_micros,
        period_tokens,
        by_agent,
        by_model,
        unpriced_models: unpriced.into_iter().collect(),
        last_scanned_ms,
    })
}

fn add_breakdown(map: &mut BTreeMap<String, UsageBreakdown>, key: &str, e: &UsageRecord) {
    let entry = map.entry(key.to_owned()).or_insert_with(|| UsageBreakdown {
        key: key.to_owned(),
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        cost_micros: 0,
        requests: 0,
    });
    entry.input_tokens += e.input_tokens;
    entry.output_tokens += e.output_tokens;
    entry.cache_read_tokens += e.cache_read_tokens;
    entry.cache_write_tokens += e.cache_write_tokens;
    entry.cost_micros += e.cost_micros;
    entry.requests += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::default_pricing;

    #[test]
    fn scans_claude_and_codex_transcripts_and_deduplicates() {
        let db = Db::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let claude_proj = tmp.path().join(".claude/projects/demo");
        let codex_sess = tmp.path().join(".codex/sessions/2026/12/23");
        std::fs::create_dir_all(&claude_proj).unwrap();
        std::fs::create_dir_all(&codex_sess).unwrap();

        let now_iso = chrono::Utc::now().to_rfc3339();
        // Claude transcript: duplicate streamed lines for same requestId, plus synthetic skipped.
        let claude_log = format!(
            concat!(
                r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"s1","requestId":"r1","message":{{"id":"m1","model":"claude-sonnet-4-5","usage":{{"input_tokens":1000,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#,
                "\n",
                r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"s1","requestId":"r1","message":{{"id":"m1","model":"claude-sonnet-4-5","usage":{{"input_tokens":1000,"output_tokens":200,"cache_read_input_tokens":500,"cache_creation_input_tokens":0}}}}}}"#,
                "\n",
                r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"s1","message":{{"id":"m2","model":"<synthetic>","usage":{{"input_tokens":0,"output_tokens":0}}}}}}"#,
                "\n"
            ),
            ts = now_iso
        );
        std::fs::write(claude_proj.join("s1.jsonl"), claude_log).unwrap();

        // Codex transcript: two token_count events + one duplicate emission.
        let codex_log = format!(
            concat!(
                r#"{{"type":"turn_context","timestamp":"{ts}","payload":{{"model":"gpt-5.3-codex"}}}}"#,
                "\n",
                r#"{{"type":"event_msg","timestamp":"{ts}","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":10000,"cached_input_tokens":4000,"cache_write_input_tokens":0,"output_tokens":1000,"total_tokens":11000}}}}}}}}"#,
                "\n",
                r#"{{"type":"event_msg","timestamp":"{ts}","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":10000,"cached_input_tokens":4000,"cache_write_input_tokens":0,"output_tokens":1000,"total_tokens":11000}}}}}}}}"#,
                "\n",
                r#"{{"type":"event_msg","timestamp":"{ts}","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":20000,"cached_input_tokens":10000,"cache_write_input_tokens":0,"output_tokens":2000,"total_tokens":22000}}}}}}}}"#,
                "\n"
            ),
            ts = now_iso
        );
        std::fs::write(codex_sess.join("rollout.jsonl"), codex_log).unwrap();

        let mut env = BTreeMap::new();
        env.insert("HOME".into(), tmp.path().display().to_string());
        let prices = default_pricing();

        let r1 = scan_transcripts(&db, &env, &[], &[], &prices, || false).unwrap();
        assert_eq!(r1.files_scanned, 2);
        // Second scan sees unchanged mtime/size and skips both files.
        let r2 = scan_transcripts(&db, &env, &[], &[], &prices, || false).unwrap();
        assert_eq!(r2.files_scanned, 0);

        let sum = summarize_usage(&db, &prices, 7, crate::now_ms()).unwrap();
        // Claude: 1000*3 + 200*15 + 500*0.3 = 3000 + 3000 + 150 = 6150 micros
        // Codex total across 2 turns: uncached_in = (10000-4000)+(10000-6000) = 10000; cached = 10000; out = 2000
        //   10000*1.25 + 2000*10 + 10000*0.125 = 12500 + 20000 + 1250 = 33750 micros
        assert_eq!(sum.today_cost_micros, 6150 + 33750);
        assert_eq!(sum.by_agent.len(), 2);
        assert_eq!(sum.by_model.len(), 2);
    }
}
