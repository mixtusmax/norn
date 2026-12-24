//! CLI subcommands for M3: `norn git` and `norn review`.

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use norn_client::Client;
use norn_protocol::model::{IdParams, Session, SessionListParams, Workspace, WorkspaceListParams, methods as m1};
use norn_protocol::review::{
    CommitDraftResult, DiffLineKind, DiffScope, GitCommitDraftParams, GitCommitParams, GitCommitResult, GitDiffParams,
    GitDiffResult, GitPrCreateParams, GitPrDraftParams, GitPushParams, GitPushResult, GitStatus, PrCreateResult,
    PrDraftResult, ReviewAddParams, ReviewListParams, ReviewNote, ReviewNoteState, ReviewSendParams, ReviewSendResult,
    ReviewUpdateParams, WorkspaceIdParams, methods,
};
use serde_json::Value;

use crate::pick;

#[derive(Subcommand)]
pub enum GitAction {
    /// Show branch and changed files for a workspace.
    Status {
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Show structured diff summary (or full patch).
    Diff {
        #[arg(long, value_enum, default_value_t = CliDiffScope::Base)]
        scope: CliDiffScope,
        #[arg(long)]
        commit: Option<String>,
        #[arg(long)]
        path: Option<String>,
        /// Print hunk lines, not just file stats.
        #[arg(short, long)]
        patch: bool,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Commit changes (pass `-m <msg>` or `--auto` to draft with AI/heuristics).
    Commit {
        #[arg(short, long)]
        message: Option<String>,
        /// Draft a commit message automatically from the diff.
        #[arg(long)]
        auto: bool,
        /// Stage all modified and untracked files before committing.
        #[arg(short = 'a', long)]
        all: bool,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Push the current workspace branch.
    Push {
        #[arg(long)]
        remote: Option<String>,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Draft or create a GitHub Pull Request via `gh`.
    Pr {
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        draft: bool,
        /// Only print the drafted PR title/body without calling `gh pr create`.
        #[arg(long)]
        dry_run: bool,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CliDiffScope {
    Base,
    Unstaged,
    Staged,
    Commit,
}

impl From<CliDiffScope> for DiffScope {
    fn from(s: CliDiffScope) -> Self {
        match s {
            CliDiffScope::Base => DiffScope::Base,
            CliDiffScope::Unstaged => DiffScope::Unstaged,
            CliDiffScope::Staged => DiffScope::Staged,
            CliDiffScope::Commit => DiffScope::Commit,
        }
    }
}

#[derive(Subcommand)]
pub enum ReviewAction {
    /// List review notes in a workspace.
    Ls {
        #[arg(short, long)]
        all: bool,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Add a line-level review note (`<line>` or `<start>-<end>`).
    Add {
        path: String,
        lines: String,
        body: String,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Send open (or selected) review notes to a running agent session.
    Send {
        session: String,
        #[arg(long, value_delimiter = ',')]
        notes: Vec<String>,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long = "in", value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Mark a review note as resolved.
    Resolve { note_id: String },
    /// Delete a review note.
    Rm { note_id: String },
}

async fn resolve_ws(client: &Client, query: Option<&str>) -> Result<Workspace> {
    let wss: Vec<Workspace> = client
        .call(
            m1::WORKSPACE_LIST,
            WorkspaceListParams {
                project_id: None,
                include_archived: false,
            },
        )
        .await?;
    Ok(pick::workspace(&wss, query)?.clone())
}

pub async fn run_git(client: &Client, action: GitAction) -> Result<()> {
    match action {
        GitAction::Status { workspace } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let st: GitStatus = client
                .call(methods::GIT_STATUS, WorkspaceIdParams { workspace_id: ws.id })
                .await?;
            if !st.is_git {
                println!("{} is not a git repository", ws.name);
                return Ok(());
            }
            println!(
                "branch {} (ahead {}, behind {})",
                st.branch.as_deref().unwrap_or("(detached)"),
                st.ahead,
                st.behind
            );
            for f in &st.staged {
                println!("  staged    {:?}  {}", f.kind, f.path);
            }
            for f in &st.unstaged {
                println!("  unstaged  {:?}  {}", f.kind, f.path);
            }
            for f in &st.untracked {
                println!("  untracked       {}", f.path);
            }
            if !st.dirty {
                println!("  working tree clean");
            }
        }
        GitAction::Diff {
            scope,
            commit,
            path,
            patch,
            workspace,
        } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let diff: GitDiffResult = client
                .call(
                    methods::GIT_DIFF,
                    GitDiffParams {
                        workspace_id: ws.id,
                        scope: scope.into(),
                        base_ref: None,
                        commit,
                        path,
                    },
                )
                .await?;
            println!(
                "{} file(s), +{} -{}",
                diff.files.len(),
                diff.total_additions,
                diff.total_deletions
            );
            for f in &diff.files {
                println!("  {} (+{} -{})", f.path, f.additions, f.deletions);
                if patch {
                    for h in &f.hunks {
                        println!("    {}", h.header);
                        for l in &h.lines {
                            let mark = match l.kind {
                                DiffLineKind::Add => '+',
                                DiffLineKind::Del => '-',
                                DiffLineKind::Context => ' ',
                            };
                            println!("    {mark}{}", l.content);
                        }
                    }
                }
            }
        }
        GitAction::Commit {
            message,
            auto,
            all,
            workspace,
        } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let msg = match (message, auto) {
                (Some(m), _) => m,
                (None, true) => {
                    let draft: CommitDraftResult = client
                        .call(
                            methods::GIT_COMMIT_DRAFT,
                            GitCommitDraftParams {
                                workspace_id: ws.id.clone(),
                                include_unstaged: all,
                            },
                        )
                        .await?;
                    eprintln!("drafted ({}): {}", draft.generated_by, draft.message);
                    draft.message
                }
                (None, false) => bail!("pass `-m <message>` or `--auto`"),
            };
            let res: GitCommitResult = client
                .call(
                    methods::GIT_COMMIT,
                    GitCommitParams {
                        workspace_id: ws.id,
                        message: msg,
                        stage_all: all,
                    },
                )
                .await?;
            println!("committed {} {}", res.short_hash, res.subject);
        }
        GitAction::Push { remote, workspace } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let res: GitPushResult = client
                .call(
                    methods::GIT_PUSH,
                    GitPushParams {
                        workspace_id: ws.id,
                        remote,
                        set_upstream: true,
                    },
                )
                .await?;
            println!("pushed {} -> {}", res.branch, res.remote);
        }
        GitAction::Pr {
            title,
            body,
            base,
            draft,
            dry_run,
            workspace,
        } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let pr_draft: PrDraftResult = client
                .call(
                    methods::GIT_PR_DRAFT,
                    GitPrDraftParams {
                        workspace_id: ws.id.clone(),
                        base_branch: base.clone(),
                    },
                )
                .await?;
            let final_title = title.unwrap_or(pr_draft.title);
            let final_body = body.unwrap_or(pr_draft.body);
            if dry_run {
                println!("Base:  {}", pr_draft.base_branch);
                println!("Head:  {}", pr_draft.head_branch);
                println!("Title: {final_title}");
                println!("\n{final_body}");
                return Ok(());
            }
            let created: PrCreateResult = client
                .call(
                    methods::GIT_PR_CREATE,
                    GitPrCreateParams {
                        workspace_id: ws.id,
                        title: final_title,
                        body: final_body,
                        base_branch: Some(pr_draft.base_branch),
                        draft,
                    },
                )
                .await?;
            println!("created PR: {}", created.url);
        }
    }
    Ok(())
}

pub async fn run_review(client: &Client, action: ReviewAction) -> Result<()> {
    match action {
        ReviewAction::Ls { all, workspace } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let notes: Vec<ReviewNote> = client
                .call(
                    methods::REVIEW_LIST,
                    ReviewListParams {
                        workspace_id: ws.id,
                        include_resolved: all,
                    },
                )
                .await?;
            if notes.is_empty() {
                println!("No review notes in {}.", ws.name);
                return Ok(());
            }
            for n in notes {
                let loc = if n.line_start == n.line_end {
                    format!("{}:{}", n.path, n.line_start)
                } else {
                    format!("{}:{}-{}", n.path, n.line_start, n.line_end)
                };
                println!(
                    "{}  {:<10} {:<32} {}",
                    pick::short(&n.id),
                    n.state.as_str(),
                    loc,
                    n.body
                );
            }
        }
        ReviewAction::Add {
            path,
            lines,
            body,
            workspace,
        } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let (start, end) = parse_line_range(&lines)?;
            let note: ReviewNote = client
                .call(
                    methods::REVIEW_ADD,
                    ReviewAddParams {
                        workspace_id: ws.id,
                        path,
                        line_start: start,
                        line_end: end,
                        body,
                    },
                )
                .await?;
            println!(
                "added note {} on {}:{}",
                pick::short(&note.id),
                note.path,
                note.line_start
            );
        }
        ReviewAction::Send {
            session,
            notes,
            prompt,
            workspace,
        } => {
            let ws = resolve_ws(client, workspace.as_deref()).await?;
            let sessions: Vec<Session> = client
                .call(
                    m1::SESSION_LIST,
                    SessionListParams {
                        workspace_id: Some(ws.id.clone()),
                    },
                )
                .await?;
            let sess = pick::session(&sessions, &session)?;
            let note_ids = if notes.is_empty() {
                Vec::new()
            } else {
                let all: Vec<ReviewNote> = client
                    .call(
                        methods::REVIEW_LIST,
                        ReviewListParams {
                            workspace_id: ws.id.clone(),
                            include_resolved: true,
                        },
                    )
                    .await?;
                let mut resolved = Vec::new();
                for q in notes {
                    resolved.push(pick_note(&all, &q)?.id.clone());
                }
                resolved
            };
            let res: ReviewSendResult = client
                .call(
                    methods::REVIEW_SEND_TO_AGENT,
                    ReviewSendParams {
                        workspace_id: ws.id,
                        session_id: sess.id.clone(),
                        note_ids,
                        extra_prompt: prompt,
                    },
                )
                .await?;
            println!("sent {} note(s) to {}", res.sent_note_ids.len(), sess.title);
        }
        ReviewAction::Resolve { note_id } => {
            let id = resolve_note_id_any_ws(client, &note_id).await?;
            let _: ReviewNote = client
                .call(
                    methods::REVIEW_UPDATE,
                    ReviewUpdateParams {
                        id: id.clone(),
                        body: None,
                        state: Some(ReviewNoteState::Resolved),
                    },
                )
                .await?;
            println!("resolved note {}", pick::short(&id));
        }
        ReviewAction::Rm { note_id } => {
            let id = resolve_note_id_any_ws(client, &note_id).await?;
            let _: Value = client.call(methods::REVIEW_DELETE, IdParams { id: id.clone() }).await?;
            println!("removed note {}", pick::short(&id));
        }
    }
    Ok(())
}

fn parse_line_range(s: &str) -> Result<(u32, u32)> {
    match s.split_once('-') {
        Some((a, b)) => {
            let start: u32 = a.trim().parse()?;
            let end: u32 = b.trim().parse()?;
            Ok((start.max(1), end.max(start.max(1))))
        }
        None => {
            let n: u32 = s.trim().parse()?;
            Ok((n.max(1), n.max(1)))
        }
    }
}

fn pick_note<'a>(list: &'a [ReviewNote], query: &str) -> Result<&'a ReviewNote> {
    let ql = query.trim().to_ascii_lowercase();
    let matches: Vec<_> = list
        .iter()
        .filter(|n| {
            let id = n.id.to_ascii_lowercase();
            id == ql || id.ends_with(&ql)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("no review note matches `{query}`"),
        _ => bail!("`{query}` matches multiple review notes"),
    }
}

async fn resolve_note_id_any_ws(client: &Client, query: &str) -> Result<String> {
    let wss: Vec<Workspace> = client
        .call(
            m1::WORKSPACE_LIST,
            WorkspaceListParams {
                project_id: None,
                include_archived: true,
            },
        )
        .await?;
    let mut all = Vec::new();
    for w in wss {
        if let Ok(mut notes) = client
            .call::<Vec<ReviewNote>>(
                methods::REVIEW_LIST,
                ReviewListParams {
                    workspace_id: w.id,
                    include_resolved: true,
                },
            )
            .await
        {
            all.append(&mut notes);
        }
    }
    Ok(pick_note(&all, query)?.id.clone())
}
