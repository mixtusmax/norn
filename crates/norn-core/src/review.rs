//! Code review notes storage, line anchor relocation, agent feedback prompt
//! builder, and commit/PR draft generation (using active provider or local
//! heuristic fallback). See `docs/modules/review.md`.

use std::path::Path;
use std::time::Duration;

use norn_protocol::providers::{ApiStyle, AuthStyle, Provider};
use norn_protocol::review::{CommitDraftResult, DiffFile, GitCommitInfo, PrDraftResult, ReviewNote, ReviewNoteState};
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::config_writer::sha256_hex;
use crate::{Db, DbError};

const DRAFT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_DIFF_CHARS_FOR_MODEL: usize = 14_000;

const NOTE_COLS: &str =
    "id, workspace_id, path, line_start, line_end, anchor_hash, anchor_text, body, state, created_at, updated_at";

fn note_row(r: &Row<'_>) -> rusqlite::Result<ReviewNote> {
    let state_s: String = r.get(8)?;
    Ok(ReviewNote {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        path: r.get(2)?,
        line_start: r.get(3)?,
        line_end: r.get(4)?,
        anchor_hash: r.get(5)?,
        anchor_text: r.get(6)?,
        body: r.get(7)?,
        state: ReviewNoteState::parse(&state_s).unwrap_or(ReviewNoteState::Open),
        created_at_ms: r.get(9)?,
        updated_at_ms: r.get(10)?,
    })
}

impl Db {
    pub fn insert_review_note(&self, n: &ReviewNote) -> Result<(), DbError> {
        self.conn().execute(
            &format!("INSERT INTO review_note ({NOTE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
            params![
                n.id,
                n.workspace_id,
                n.path,
                n.line_start,
                n.line_end,
                n.anchor_hash,
                n.anchor_text,
                n.body,
                n.state.as_str(),
                n.created_at_ms,
                n.updated_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn review_notes(&self, workspace_id: &str, include_resolved: bool) -> Result<Vec<ReviewNote>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {NOTE_COLS} FROM review_note
             WHERE workspace_id = ?1 AND (?2 OR state != 'resolved')
             ORDER BY path, line_start, created_at"
        ))?;
        Ok(stmt
            .query_map(params![workspace_id, include_resolved], note_row)?
            .collect::<Result<_, _>>()?)
    }

    pub fn review_note(&self, id: &str) -> Result<Option<ReviewNote>, DbError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {NOTE_COLS} FROM review_note WHERE id = ?1"),
                [id],
                note_row,
            )
            .optional()?)
    }

    pub fn update_review_note(&self, n: &ReviewNote) -> Result<(), DbError> {
        self.conn().execute(
            "UPDATE review_note
             SET line_start = ?2, line_end = ?3, anchor_hash = ?4, anchor_text = ?5,
                 body = ?6, state = ?7, updated_at = ?8
             WHERE id = ?1",
            params![
                n.id,
                n.line_start,
                n.line_end,
                n.anchor_hash,
                n.anchor_text,
                n.body,
                n.state.as_str(),
                n.updated_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn delete_review_note(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn().execute("DELETE FROM review_note WHERE id = ?1", [id])? > 0)
    }
}

// ---------------------------------------------- Anchor hashing & relocation

/// Normalizes a slice of lines (trimmed per line) and hashes them so minor
/// indentation adjustments or line shifts still match reliably.
pub fn hash_lines(lines: &[&str]) -> String {
    let normalized = lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n");
    sha256_hex(normalized.as_bytes())
}

/// Reads 1-indexed inclusive `line_start..=line_end` from `workspace_dir/rel_path`.
pub fn read_anchor(workspace_dir: &Path, rel_path: &str, line_start: u32, line_end: u32) -> (String, String) {
    let start = line_start.max(1) as usize;
    let end = line_end.max(line_start.max(1)) as usize;
    let Ok(content) = std::fs::read_to_string(workspace_dir.join(rel_path)) else {
        return (String::new(), String::new());
    };
    let all: Vec<&str> = content.lines().collect();
    if start > all.len() {
        return (String::new(), String::new());
    }
    let slice = &all[start - 1..end.min(all.len())];
    (hash_lines(slice), slice.join("\n"))
}

/// Attempts to relocate each non-resolved review note if the file shifted
/// after edits. Marks notes as `Stale` when their anchored code no longer
/// exists, and persists any updated positions/states back to SQLite.
pub fn relocate_notes(db: &Db, workspace_dir: &Path, notes: &mut [ReviewNote]) {
    for note in notes.iter_mut() {
        if note.state == ReviewNoteState::Resolved || note.anchor_hash.is_empty() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(workspace_dir.join(&note.path)) else {
            if note.state != ReviewNoteState::Stale {
                note.state = ReviewNoteState::Stale;
                note.updated_at_ms = crate::now_ms();
                let _ = db.update_review_note(note);
            }
            continue;
        };
        let lines: Vec<&str> = content.lines().collect();
        let span = (note.line_end.saturating_sub(note.line_start) + 1).max(1) as usize;
        if span > lines.len() {
            if note.state != ReviewNoteState::Stale {
                note.state = ReviewNoteState::Stale;
                note.updated_at_ms = crate::now_ms();
                let _ = db.update_review_note(note);
            }
            continue;
        }

        // Fast path: still at the exact same lines.
        let s_idx = note.line_start.saturating_sub(1) as usize;
        if s_idx + span <= lines.len() && hash_lines(&lines[s_idx..s_idx + span]) == note.anchor_hash {
            if note.state == ReviewNoteState::Stale {
                note.state = ReviewNoteState::Open;
                note.updated_at_ms = crate::now_ms();
                let _ = db.update_review_note(note);
            }
            continue;
        }

        // Search for the closest occurrence of the same normalized block.
        let mut best: Option<(usize, usize)> = None; // (start_idx, distance)
        for cand in 0..=(lines.len() - span) {
            if hash_lines(&lines[cand..cand + span]) == note.anchor_hash {
                let dist = cand.abs_diff(s_idx);
                if best.is_none_or(|(_, d)| dist < d) {
                    best = Some((cand, dist));
                }
            }
        }
        match best {
            Some((new_idx, _)) => {
                note.line_start = (new_idx + 1) as u32;
                note.line_end = (new_idx + span) as u32;
                note.anchor_text = lines[new_idx..new_idx + span].join("\n");
                if note.state == ReviewNoteState::Stale {
                    note.state = ReviewNoteState::Open;
                }
                note.updated_at_ms = crate::now_ms();
                let _ = db.update_review_note(note);
            }
            None => {
                if note.state != ReviewNoteState::Stale {
                    note.state = ReviewNoteState::Stale;
                    note.updated_at_ms = crate::now_ms();
                    let _ = db.update_review_note(note);
                }
            }
        }
    }
}

// --------------------------------------------------- Prompt formatting

/// Formats selected review notes into a structured message to send to an Agent.
pub fn format_review_prompt(workspace_dir: &Path, notes: &[ReviewNote], extra_prompt: Option<&str>) -> String {
    let mut out = String::from("Please address the following code review notes:\n");
    for (idx, n) in notes.iter().enumerate() {
        let loc = if n.line_start == n.line_end {
            format!("line {}", n.line_start)
        } else {
            format!("lines {}-{}", n.line_start, n.line_end)
        };
        out.push_str(&format!("\n{}. `{}` ({loc}):\n", idx + 1, n.path));
        let snippet = read_numbered_snippet(workspace_dir, &n.path, n.line_start, n.line_end)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| n.anchor_text.clone());
        if !snippet.is_empty() {
            out.push_str("```\n");
            out.push_str(&snippet);
            if !snippet.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("```\n");
        }
        out.push_str(&format!("Comment: {}\n", n.body.trim()));
    }
    if let Some(extra) = extra_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str(&format!("\nAdditional instruction: {extra}\n"));
    }
    out
}

fn read_numbered_snippet(workspace_dir: &Path, rel_path: &str, line_start: u32, line_end: u32) -> Option<String> {
    let content = std::fs::read_to_string(workspace_dir.join(rel_path)).ok()?;
    let lines: Vec<&str> = content.lines().collect();
    let s = line_start.max(1) as usize;
    let e = line_end.max(line_start.max(1)) as usize;
    if s > lines.len() {
        return None;
    }
    let slice = &lines[s - 1..e.min(lines.len())];
    let formatted = slice
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}: {l}", s + i))
        .collect::<Vec<_>>()
        .join("\n");
    Some(formatted)
}

// ----------------------------------------- Commit & PR draft generation

/// Formats a compact plain-text representation of `files` for LLM prompting.
pub fn render_diff_excerpt(files: &[DiffFile], max_chars: usize) -> String {
    let mut out = String::new();
    for f in files {
        out.push_str(&format!("--- {} (+{} -{})\n", f.path, f.additions, f.deletions));
        for h in &f.hunks {
            out.push_str(&h.header);
            out.push('\n');
            for l in &h.lines {
                let prefix = match l.kind {
                    norn_protocol::review::DiffLineKind::Add => '+',
                    norn_protocol::review::DiffLineKind::Del => '-',
                    norn_protocol::review::DiffLineKind::Context => ' ',
                };
                out.push(prefix);
                out.push_str(&l.content);
                out.push('\n');
                if out.len() >= max_chars {
                    out.push_str("\n... (diff truncated)\n");
                    return out;
                }
            }
        }
    }
    out
}

pub async fn generate_commit_draft(
    files: &[DiffFile],
    provider: Option<(&Provider, &str, Option<&str>)>,
) -> CommitDraftResult {
    let excerpt = render_diff_excerpt(files, MAX_DIFF_CHARS_FOR_MODEL);
    if let Some((prov, api_key, model_override)) = provider {
        let prompt = format!(
            "Write a concise Conventional Commit message (e.g. `feat: ...`, `fix: ...`) for the following git diff. \
             Output ONLY the commit message text with no markdown fences or explanation.\n\n{excerpt}"
        );
        if let Ok(reply) = call_text_model(prov, api_key, model_override, &prompt).await {
            let cleaned = strip_code_fences(&reply);
            if !cleaned.is_empty() {
                return CommitDraftResult {
                    message: cleaned,
                    generated_by: "model".into(),
                    provider_name: Some(prov.name.clone()),
                };
            }
        }
    }
    CommitDraftResult {
        message: heuristic_commit_message(files),
        generated_by: "heuristic".into(),
        provider_name: None,
    }
}

pub async fn generate_pr_draft(
    base_branch: &str,
    head_branch: &str,
    commits: &[GitCommitInfo],
    files: &[DiffFile],
    gh_installed: bool,
    provider: Option<(&Provider, &str, Option<&str>)>,
) -> PrDraftResult {
    let fallback_title = commits
        .first()
        .map(|c| c.subject.clone())
        .unwrap_or_else(|| head_branch.trim_start_matches("norn/").replace('-', " "));
    let fallback_body = heuristic_pr_body(commits, files);

    if let Some((prov, api_key, model_override)) = provider {
        let commits_text = commits
            .iter()
            .map(|c| format!("- {} {}", c.short_hash, c.subject))
            .collect::<Vec<_>>()
            .join("\n");
        let excerpt = render_diff_excerpt(files, MAX_DIFF_CHARS_FOR_MODEL / 2);
        let prompt = format!(
            "Draft a GitHub Pull Request title and Markdown body for branch `{head_branch}` into `{base_branch}`.\n\
             First line: concise PR title (no prefix like `Title:`).\n\
             Blank line, then Markdown body with a short `## Summary` bullet list and `## Verification` section.\n\n\
             Commits:\n{commits_text}\n\nDiff:\n{excerpt}"
        );
        if let Ok(reply) = call_text_model(prov, api_key, model_override, &prompt).await {
            let cleaned = strip_code_fences(&reply);
            let mut lines = cleaned.lines();
            if let Some(first) = lines.next().map(str::trim).filter(|s| !s.is_empty()) {
                let body = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
                return PrDraftResult {
                    title: first.trim_start_matches("# ").to_owned(),
                    body: if body.is_empty() { fallback_body } else { body },
                    base_branch: base_branch.to_owned(),
                    head_branch: head_branch.to_owned(),
                    gh_installed,
                    generated_by: "model".into(),
                };
            }
        }
    }

    PrDraftResult {
        title: fallback_title,
        body: fallback_body,
        base_branch: base_branch.to_owned(),
        head_branch: head_branch.to_owned(),
        gh_installed,
        generated_by: "heuristic".into(),
    }
}

fn heuristic_commit_message(files: &[DiffFile]) -> String {
    if files.is_empty() {
        return "chore: update workspace".into();
    }
    let all_docs = files
        .iter()
        .all(|f| f.path.ends_with(".md") || f.path.starts_with("docs/"));
    let all_tests = files.iter().all(|f| f.path.contains("test") || f.path.contains("spec"));
    let prefix = if all_docs {
        "docs"
    } else if all_tests {
        "test"
    } else if files.iter().all(|f| {
        matches!(
            f.status,
            norn_protocol::review::FileChangeKind::Added | norn_protocol::review::FileChangeKind::Untracked
        )
    }) {
        "feat"
    } else {
        "chore"
    };
    if files.len() == 1 {
        let name = Path::new(&files[0].path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| files[0].path.clone());
        return format!("{prefix}: update {name}");
    }
    let names: Vec<String> = files
        .iter()
        .take(3)
        .map(|f| {
            Path::new(&f.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.path.clone())
        })
        .collect();
    let suffix = if files.len() > 3 {
        format!(" and {} more", files.len() - 3)
    } else {
        String::new()
    };
    format!("{prefix}: update {}{suffix}", names.join(", "))
}

fn heuristic_pr_body(commits: &[GitCommitInfo], files: &[DiffFile]) -> String {
    let mut body = String::from("## Summary\n\n");
    if commits.is_empty() {
        for f in files.iter().take(10) {
            body.push_str(&format!("- Update `{}` (+{} -{})\n", f.path, f.additions, f.deletions));
        }
    } else {
        for c in commits {
            body.push_str(&format!("- {} (`{}`)\n", c.subject, c.short_hash));
        }
    }
    body.push_str("\n## Changed Files\n\n");
    for f in files.iter().take(15) {
        body.push_str(&format!("- `{}` (+{} -{})\n", f.path, f.additions, f.deletions));
    }
    if files.len() > 15 {
        body.push_str(&format!("- ... and {} more files\n", files.len() - 15));
    }
    body
}

fn strip_code_fences(s: &str) -> String {
    let trimmed = s.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest.split_once('\n').map_or(rest, |(_, body)| body);
        return rest.trim_end_matches("```").trim().to_owned();
    }
    trimmed.to_owned()
}

async fn call_text_model(
    prov: &Provider,
    api_key: &str,
    model_override: Option<&str>,
    prompt: &str,
) -> Result<String, String> {
    let model = model_override
        .or(prov.default_model.as_deref())
        .or_else(|| prov.models.first().map(String::as_str))
        .unwrap_or(match prov.api_style {
            ApiStyle::Anthropic => "claude-sonnet-4-5",
            ApiStyle::OpenaiResponses => "gpt-5.2-codex",
            ApiStyle::OpenaiChat => "gpt-4.1",
            ApiStyle::Gemini => "gemini-2.5-flash",
        });

    let base = prov.base_url.trim().trim_end_matches('/');
    let (url, body) = match prov.api_style {
        ApiStyle::Anthropic => {
            let b = if base.is_empty() {
                "https://api.anthropic.com"
            } else {
                base
            };
            let url = if b.ends_with("/v1") {
                format!("{b}/messages")
            } else {
                format!("{b}/v1/messages")
            };
            (
                url,
                json!({
                    "model": model,
                    "max_tokens": 300,
                    "messages": [{"role": "user", "content": prompt}]
                }),
            )
        }
        ApiStyle::OpenaiChat => {
            let b = if base.is_empty() {
                "https://api.openai.com/v1"
            } else {
                base
            };
            let url = if b.ends_with("/v1") {
                format!("{b}/chat/completions")
            } else {
                format!("{b}/v1/chat/completions")
            };
            (
                url,
                json!({
                    "model": model,
                    "max_tokens": 300,
                    "messages": [{"role": "user", "content": prompt}]
                }),
            )
        }
        ApiStyle::OpenaiResponses => {
            let b = if base.is_empty() {
                "https://api.openai.com/v1"
            } else {
                base
            };
            let url = if b.ends_with("/v1") {
                format!("{b}/responses")
            } else {
                format!("{b}/v1/responses")
            };
            (
                url,
                json!({
                    "model": model,
                    "input": prompt,
                    "max_output_tokens": 300
                }),
            )
        }
        ApiStyle::Gemini => {
            let b = if base.is_empty() {
                "https://generativelanguage.googleapis.com"
            } else {
                base
            };
            (
                format!("{b}/v1beta/models/{model}:generateContent"),
                json!({
                    "contents": [{"parts": [{"text": prompt}]}],
                    "generationConfig": {"maxOutputTokens": 300}
                }),
            )
        }
    };

    let mut builder = reqwest::Client::builder().timeout(DRAFT_TIMEOUT);
    if url.contains("127.0.0.1") || url.contains("localhost") {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let mut req = client.post(&url).json(&body);
    if prov.api_style == ApiStyle::Anthropic {
        req = req.header("anthropic-version", "2023-06-01");
    }
    req = match prov.auth_style {
        AuthStyle::AnthropicApiKey => req.header("x-api-key", api_key),
        AuthStyle::GeminiApiKey => req.header("x-goog-api-key", api_key),
        AuthStyle::AnthropicAuthToken | AuthStyle::Bearer | AuthStyle::OfficialOauth => req.bearer_auth(api_key),
    };
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    extract_model_text(prov.api_style, &v).ok_or_else(|| "empty model reply".into())
}

fn extract_model_text(style: ApiStyle, v: &Value) -> Option<String> {
    match style {
        ApiStyle::Anthropic => v
            .get("content")?
            .as_array()?
            .iter()
            .filter_map(|c| c.get("text").and_then(Value::as_str))
            .next()
            .map(str::to_owned),
        ApiStyle::OpenaiChat => v
            .get("choices")?
            .as_array()?
            .first()?
            .get("message")?
            .get("content")?
            .as_str()
            .map(str::to_owned),
        ApiStyle::OpenaiResponses => v
            .get("output_text")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                v.get("output")?
                    .as_array()?
                    .iter()
                    .flat_map(|item| item.get("content").and_then(Value::as_array).into_iter().flatten())
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                    .next()
                    .map(str::to_owned)
            }),
        ApiStyle::Gemini => v
            .get("candidates")?
            .as_array()?
            .first()?
            .get("content")?
            .get("parts")?
            .as_array()?
            .first()?
            .get("text")?
            .as_str()
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norn_protocol::model::{Project, Workspace, WorkspaceKind, WorkspaceState};

    #[test]
    fn note_relocates_after_line_shift_and_marks_stale_when_deleted() {
        let db = Db::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        db.insert_project(&Project {
            id: "p1".into(),
            name: "demo".into(),
            root_path: tmp.path().display().to_string(),
            is_git: true,
            default_branch: Some("main".into()),
            created_at_ms: 1,
        })
        .unwrap();
        db.insert_workspace(&Workspace {
            id: "w1".into(),
            project_id: "p1".into(),
            name: "main".into(),
            path: tmp.path().display().to_string(),
            kind: WorkspaceKind::Main,
            branch: Some("main".into()),
            base_ref: None,
            state: WorkspaceState::Active,
            created_at_ms: 1,
        })
        .unwrap();

        let file = tmp.path().join("app.rs");
        std::fs::write(&file, "fn a() {}\nfn target() {\n    let x = 1;\n}\n").unwrap();
        let (hash, text) = read_anchor(tmp.path(), "app.rs", 2, 3);
        let note = ReviewNote {
            id: "n1".into(),
            workspace_id: "w1".into(),
            path: "app.rs".into(),
            line_start: 2,
            line_end: 3,
            anchor_hash: hash,
            anchor_text: text,
            body: "rename x".into(),
            state: ReviewNoteState::Open,
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        db.insert_review_note(&note).unwrap();

        // Insert 3 new lines above `fn target()`.
        std::fs::write(&file, "// 1\n// 2\n// 3\nfn a() {}\nfn target() {\n    let x = 1;\n}\n").unwrap();
        let mut notes = db.review_notes("w1", false).unwrap();
        relocate_notes(&db, tmp.path(), &mut notes);
        assert_eq!((notes[0].line_start, notes[0].line_end), (5, 6));
        assert_eq!(notes[0].state, ReviewNoteState::Open);

        // Prompt formatting includes updated line numbers and snippet.
        let prompt = format_review_prompt(tmp.path(), &notes, Some("run tests after"));
        assert!(prompt.contains("app.rs"));
        assert!(prompt.contains("lines 5-6"));
        assert!(prompt.contains("5: fn target() {"));
        assert!(prompt.contains("rename x"));
        assert!(prompt.contains("run tests after"));

        // Delete the anchored code -> note becomes Stale.
        std::fs::write(&file, "fn completely_different() {}\n").unwrap();
        relocate_notes(&db, tmp.path(), &mut notes);
        assert_eq!(notes[0].state, ReviewNoteState::Stale);
    }
}
