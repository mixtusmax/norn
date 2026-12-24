//! Structured Git operations for M3 code review: porcelain-v2 status, unified
//! diff parsing (with untracked files), log, stage/unstage, commit, push and
//! `gh pr create`. Always delegates to the system `git` and `gh` binaries.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use norn_protocol::review::{
    DiffFile, DiffHunk, DiffLine, DiffLineKind, DiffScope, FileChangeKind, GitCommitInfo, GitCommitResult,
    GitDiffResult, GitFileChange, GitPushResult, GitStatus, PrCreateResult,
};

use crate::git::{self, GitError};

/// Max bytes read from an untracked file when synthesizing its diff.
const MAX_UNTRACKED_DIFF_BYTES: usize = 256 * 1024;
const PUSH_TIMEOUT: Duration = Duration::from_secs(60);

/// Runs `git -C dir args...` and returns raw stdout bytes (preserving NULs and
/// trailing newlines).
fn run_bytes(dir: &Path, args: &[&str], timeout: Duration) -> Result<Vec<u8>, GitError> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Io(e),
        })?;

    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let out_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError::Timeout(args.join(" ")));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        Err(GitError::Failed {
            args: args.join(" "),
            stderr: err.trim().to_owned(),
        })
    }
}

// ----------------------------------------------------------------- status

pub fn status(workspace_id: &str, dir: &Path) -> Result<GitStatus, GitError> {
    if git::toplevel(dir).is_none() {
        return Ok(GitStatus {
            workspace_id: workspace_id.to_owned(),
            is_git: false,
            branch: None,
            upstream: None,
            ahead: 0,
            behind: 0,
            staged: vec![],
            unstaged: vec![],
            untracked: vec![],
            conflicted: vec![],
            dirty: false,
        });
    }

    let raw = run_bytes(
        dir,
        &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"],
        Duration::from_secs(30),
    )?;
    let mut st = parse_porcelain_v2_z(workspace_id, &raw);
    st.dirty =
        !st.staged.is_empty() || !st.unstaged.is_empty() || !st.untracked.is_empty() || !st.conflicted.is_empty();
    Ok(st)
}

fn parse_porcelain_v2_z(workspace_id: &str, raw: &[u8]) -> GitStatus {
    let mut st = GitStatus {
        workspace_id: workspace_id.to_owned(),
        is_git: true,
        branch: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        untracked: Vec::new(),
        conflicted: Vec::new(),
        dirty: false,
    };

    let entries: Vec<&[u8]> = raw.split(|b| *b == 0).filter(|s| !s.is_empty()).collect();
    let mut i = 0;
    while i < entries.len() {
        let line = String::from_utf8_lossy(entries[i]);
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            if rest != "(detached)" {
                st.branch = Some(rest.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            st.upstream = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for part in rest.split_whitespace() {
                if let Some(a) = part.strip_prefix('+') {
                    st.ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = part.strip_prefix('-') {
                    st.behind = b.parse().unwrap_or(0);
                }
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            st.untracked.push(GitFileChange {
                path: path.to_owned(),
                old_path: None,
                kind: FileChangeKind::Untracked,
            });
        } else if line.starts_with("1 ") {
            // `1 XY sub mH mI mW hH hI path` -> 8 space-separated fields before path.
            if let Some((xy, path)) = parse_ordinary_entry(&line) {
                push_xy(&mut st, xy, path, None);
            }
        } else if line.starts_with("2 ") {
            // `2 XY sub mH mI mW hH hI Xscore path\0origPath\0`
            let orig = entries.get(i + 1).map(|b| String::from_utf8_lossy(b).into_owned());
            if let Some((xy, path)) = parse_rename_entry(&line) {
                push_xy(&mut st, xy, path, orig);
            }
            i += 1;
        } else if line.starts_with("u ") {
            // `u XY sub m1 m2 m3 mW h1 h2 h3 path` -> 10 fields before path.
            if let Some(path) = nth_rest(&line, 10) {
                st.conflicted.push(GitFileChange {
                    path: path.to_owned(),
                    old_path: None,
                    kind: FileChangeKind::Conflicted,
                });
            }
        }
        i += 1;
    }
    st
}

fn nth_rest(line: &str, skip_fields: usize) -> Option<&str> {
    let mut rest = line;
    for _ in 0..skip_fields {
        let idx = rest.find(' ')?;
        rest = &rest[idx + 1..];
    }
    Some(rest)
}

fn parse_ordinary_entry(line: &str) -> Option<(&str, &str)> {
    let xy = line.get(2..4)?;
    let path = nth_rest(line, 8)?;
    Some((xy, path))
}

fn parse_rename_entry(line: &str) -> Option<(&str, &str)> {
    let xy = line.get(2..4)?;
    let path = nth_rest(line, 9)?;
    Some((xy, path))
}

fn code_to_kind(c: u8) -> Option<FileChangeKind> {
    match c {
        b'M' | b'T' => Some(FileChangeKind::Modified),
        b'A' => Some(FileChangeKind::Added),
        b'D' => Some(FileChangeKind::Deleted),
        b'R' => Some(FileChangeKind::Renamed),
        b'C' => Some(FileChangeKind::Copied),
        _ => None,
    }
}

fn push_xy(st: &mut GitStatus, xy: &str, path: &str, old_path: Option<String>) {
    let b = xy.as_bytes();
    if b.len() < 2 {
        return;
    }
    if let Some(k) = code_to_kind(b[0]) {
        st.staged.push(GitFileChange {
            path: path.to_owned(),
            old_path: old_path.clone(),
            kind: k,
        });
    }
    if let Some(k) = code_to_kind(b[1]) {
        st.unstaged.push(GitFileChange {
            path: path.to_owned(),
            old_path,
            kind: k,
        });
    }
}

// ------------------------------------------------------------------- diff

pub fn diff(
    workspace_id: &str,
    dir: &Path,
    scope: DiffScope,
    base_ref: Option<&str>,
    commit: Option<&str>,
    path_filter: Option<&str>,
) -> Result<GitDiffResult, GitError> {
    let mut resolved_base = None;
    let mut resolved_commit = None;

    let raw = match scope {
        DiffScope::Unstaged => {
            let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3", "-M"];
            if let Some(p) = path_filter {
                args.push("--");
                args.push(p);
            }
            run_bytes(dir, &args, Duration::from_secs(30))?
        }
        DiffScope::Staged => {
            let mut args = vec!["diff", "--cached", "--no-color", "--no-ext-diff", "-U3", "-M"];
            if let Some(p) = path_filter {
                args.push("--");
                args.push(p);
            }
            run_bytes(dir, &args, Duration::from_secs(30))?
        }
        DiffScope::Base => {
            let target = base_ref
                .map(str::to_owned)
                .or_else(|| git::default_branch(dir))
                .unwrap_or_else(|| "HEAD".to_owned());
            let base = git::run(dir, &["merge-base", &target, "HEAD"]).unwrap_or_else(|_| target.clone());
            resolved_base = Some(target);
            let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3", "-M", &base];
            if let Some(p) = path_filter {
                args.push("--");
                args.push(p);
            }
            run_bytes(dir, &args, Duration::from_secs(30))?
        }
        DiffScope::Commit => {
            let sha = commit.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("HEAD");
            resolved_commit = Some(sha.to_owned());
            let mut args = vec!["show", "--format=", "--no-color", "--no-ext-diff", "-U3", "-M", sha];
            if let Some(p) = path_filter {
                args.push("--");
                args.push(p);
            }
            run_bytes(dir, &args, Duration::from_secs(30))?
        }
    };

    let text = String::from_utf8_lossy(&raw);
    let mut files = parse_unified_diff(&text);

    // Include untracked files in Unstaged and Base views so newly created files
    // are reviewable and annotatable before staging.
    if matches!(scope, DiffScope::Unstaged | DiffScope::Base)
        && let Ok(st) = status(workspace_id, dir)
    {
        for u in st.untracked {
            if path_filter.is_some_and(|f| f != u.path) {
                continue;
            }
            if files.iter().any(|f| f.path == u.path) {
                continue;
            }
            if let Some(df) = synthesize_untracked_diff(dir, &u.path) {
                files.push(df);
            }
        }
    }

    let total_additions = files.iter().map(|f| f.additions).sum();
    let total_deletions = files.iter().map(|f| f.deletions).sum();

    Ok(GitDiffResult {
        workspace_id: workspace_id.to_owned(),
        scope,
        base_ref: resolved_base,
        commit: resolved_commit,
        files,
        total_additions,
        total_deletions,
    })
}

fn synthesize_untracked_diff(dir: &Path, rel_path: &str) -> Option<DiffFile> {
    let full = dir.join(rel_path);
    let meta = std::fs::metadata(&full).ok()?;
    if !meta.is_file() {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    let is_binary = bytes.len() > MAX_UNTRACKED_DIFF_BYTES || bytes.iter().take(8192).any(|&b| b == 0);
    if is_binary {
        return Some(DiffFile {
            path: rel_path.to_owned(),
            old_path: None,
            status: FileChangeKind::Untracked,
            binary: true,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
        });
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        lines.push(DiffLine {
            kind: DiffLineKind::Add,
            old_line: None,
            new_line: Some((idx + 1) as u32),
            content: line.to_owned(),
        });
    }
    let count = lines.len() as u32;
    let hunks = if count == 0 {
        Vec::new()
    } else {
        vec![DiffHunk {
            header: format!("@@ -0,0 +1,{count} @@"),
            old_start: 0,
            old_lines: 0,
            new_start: 1,
            new_lines: count,
            lines,
        }]
    };
    Some(DiffFile {
        path: rel_path.to_owned(),
        old_path: None,
        status: FileChangeKind::Untracked,
        binary: false,
        additions: count,
        deletions: 0,
        hunks,
    })
}

/// Parses standard `git diff --no-color -U3` output into structured files/hunks.
pub fn parse_unified_diff(input: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut cur_file: Option<DiffFile> = None;
    let mut cur_hunk: Option<DiffHunk> = None;
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;

    let flush_hunk = |file: &mut Option<DiffFile>, hunk: &mut Option<DiffHunk>| {
        if let (Some(f), Some(h)) = (file.as_mut(), hunk.take()) {
            f.hunks.push(h);
        }
    };
    let flush_file = |files: &mut Vec<DiffFile>, file: &mut Option<DiffFile>, hunk: &mut Option<DiffHunk>| {
        flush_hunk(file, hunk);
        if let Some(f) = file.take() {
            files.push(f);
        }
    };

    for line in input.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_file(&mut files, &mut cur_file, &mut cur_hunk);
            let (a_path, b_path) = parse_diff_git_paths(rest);
            cur_file = Some(DiffFile {
                path: b_path,
                old_path: None,
                status: FileChangeKind::Modified,
                binary: false,
                additions: 0,
                deletions: 0,
                hunks: Vec::new(),
            });
            if let Some(f) = cur_file.as_mut()
                && a_path != f.path
            {
                f.old_path = Some(a_path);
            }
            continue;
        }

        let Some(f) = cur_file.as_mut() else {
            continue;
        };

        if cur_hunk.is_none() {
            if line.starts_with("new file mode ") {
                f.status = FileChangeKind::Added;
                continue;
            }
            if line.starts_with("deleted file mode ") {
                f.status = FileChangeKind::Deleted;
                continue;
            }
            if let Some(from) = line.strip_prefix("rename from ") {
                f.status = FileChangeKind::Renamed;
                f.old_path = Some(unquote_git_path(from));
                continue;
            }
            if let Some(to) = line.strip_prefix("rename to ") {
                f.status = FileChangeKind::Renamed;
                f.path = unquote_git_path(to);
                continue;
            }
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                f.binary = true;
                continue;
            }
            if let Some(b_path) = line.strip_prefix("+++ b/") {
                f.path = unquote_git_path(b_path);
                continue;
            }
            if line.starts_with("--- ")
                || line.starts_with("+++ ")
                || line.starts_with("index ")
                || line.starts_with("old mode ")
                || line.starts_with("new mode ")
                || line.starts_with("similarity index ")
                || line.starts_with("dissimilarity index ")
            {
                continue;
            }
        }

        if line.starts_with("@@ ") {
            flush_hunk(&mut cur_file, &mut cur_hunk);
            if let Some((os, ol, ns, nl)) = parse_hunk_header(line) {
                old_ln = os;
                new_ln = ns;
                cur_hunk = Some(DiffHunk {
                    header: line.to_owned(),
                    old_start: os,
                    old_lines: ol,
                    new_start: ns,
                    new_lines: nl,
                    lines: Vec::new(),
                });
            }
            continue;
        }

        if let Some(h) = cur_hunk.as_mut() {
            if let Some(content) = line.strip_prefix('+') {
                let f = cur_file.as_mut().expect("file open");
                f.additions += 1;
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Add,
                    old_line: None,
                    new_line: Some(new_ln),
                    content: content.to_owned(),
                });
                new_ln += 1;
            } else if let Some(content) = line.strip_prefix('-') {
                let f = cur_file.as_mut().expect("file open");
                f.deletions += 1;
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Del,
                    old_line: Some(old_ln),
                    new_line: None,
                    content: content.to_owned(),
                });
                old_ln += 1;
            } else if let Some(content) = line.strip_prefix(' ') {
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(old_ln),
                    new_line: Some(new_ln),
                    content: content.to_owned(),
                });
                old_ln += 1;
                new_ln += 1;
            } else if line == "\\ No newline at end of file" {
                // Informational marker; keep line numbers untouched.
            }
        }
    }

    flush_file(&mut files, &mut cur_file, &mut cur_hunk);
    files
}

fn parse_diff_git_paths(rest: &str) -> (String, String) {
    // Common case: `a/foo/bar b/foo/bar`
    if let Some((left, right)) = rest.split_once(" b/") {
        let a = left.strip_prefix("a/").unwrap_or(left);
        return (unquote_git_path(a), unquote_git_path(right));
    }
    let trimmed = unquote_git_path(rest);
    (trimmed.clone(), trimmed)
}

fn unquote_git_path(s: &str) -> String {
    let s = s.trim();
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        serde_json::from_str::<String>(s).unwrap_or_else(|_| s[1..s.len() - 1].to_owned())
    } else {
        s.to_owned()
    }
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    // `@@ -10,7 +10,9 @@ optional context`
    let after = line.strip_prefix("@@ ")?;
    let end = after.find(" @@")?;
    let ranges = &after[..end];
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (os, ol) = parse_range(old_part)?;
    let (ns, nl) = parse_range(new_part)?;
    Some((os, ol, ns, nl))
}

fn parse_range(s: &str) -> Option<(u32, u32)> {
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

// -------------------------------------------------- log, stage, commit, push

pub fn log(dir: &Path, limit: u32) -> Result<Vec<GitCommitInfo>, GitError> {
    let n = limit.clamp(1, 200).to_string();
    let out = git::run(dir, &["log", "-n", &n, "--format=%H\x1f%h\x1f%s\x1f%an\x1f%at\x1e"])?;
    Ok(parse_log(&out))
}

pub fn commits_since(dir: &Path, base_ref: &str) -> Result<Vec<GitCommitInfo>, GitError> {
    let range = format!("{base_ref}..HEAD");
    let out = git::run(
        dir,
        &["log", &range, "-n", "50", "--format=%H\x1f%h\x1f%s\x1f%an\x1f%at\x1e"],
    )?;
    Ok(parse_log(&out))
}

fn parse_log(out: &str) -> Vec<GitCommitInfo> {
    out.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim();
            if rec.is_empty() {
                return None;
            }
            let mut f = rec.split('\x1f');
            let hash = f.next()?.to_owned();
            let short_hash = f.next()?.to_owned();
            let subject = f.next()?.to_owned();
            let author = f.next()?.to_owned();
            let secs: i64 = f.next()?.trim().parse().ok()?;
            Some(GitCommitInfo {
                hash,
                short_hash,
                subject,
                author,
                timestamp_ms: secs * 1000,
            })
        })
        .collect()
}

pub fn stage(dir: &Path, paths: &[String]) -> Result<(), GitError> {
    if paths.is_empty() {
        git::run(dir, &["add", "-A"])?;
    } else {
        let mut args = vec!["add", "--"];
        args.extend(paths.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

pub fn unstage(dir: &Path, paths: &[String]) -> Result<(), GitError> {
    if paths.is_empty() {
        git::run(dir, &["reset", "HEAD", "--"])?;
    } else {
        let mut args = vec!["reset", "HEAD", "--"];
        args.extend(paths.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

pub fn commit(dir: &Path, message: &str, stage_all: bool) -> Result<GitCommitResult, GitError> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(GitError::Failed {
            args: "commit".into(),
            stderr: "commit message cannot be empty".into(),
        });
    }
    if stage_all {
        stage(dir, &[])?;
    }
    git::run(dir, &["commit", "-m", msg])?;
    let hash = git::run(dir, &["rev-parse", "HEAD"])?;
    let short_hash = git::run(dir, &["rev-parse", "--short", "HEAD"])?;
    let subject = msg.lines().next().unwrap_or(msg).to_owned();
    Ok(GitCommitResult {
        hash,
        short_hash,
        subject,
    })
}

pub fn push(dir: &Path, remote: Option<&str>, set_upstream: bool) -> Result<GitPushResult, GitError> {
    let remote_name = remote.filter(|s| !s.trim().is_empty()).unwrap_or("origin");
    let branch = git::current_branch(dir).ok_or_else(|| GitError::Failed {
        args: "push".into(),
        stderr: "cannot push from detached HEAD".into(),
    })?;
    let mut args = vec!["push"];
    if set_upstream {
        args.push("-u");
    }
    args.push(remote_name);
    args.push(&branch);
    let output = git::run_with_timeout(dir, &args, PUSH_TIMEOUT)?;
    Ok(GitPushResult {
        remote: remote_name.to_owned(),
        branch,
        output,
    })
}

// ----------------------------------------------------------------- gh PR

pub fn gh_binary(env: &BTreeMap<String, String>, override_path: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(p) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        let pb = std::path::PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let path = env.get("PATH")?;
    std::env::split_paths(path).map(|d| d.join("gh")).find(|p| p.is_file())
}

pub fn gh_create_pr(
    dir: &Path,
    env: &BTreeMap<String, String>,
    gh_override: Option<&str>,
    title: &str,
    body: &str,
    base_branch: Option<&str>,
    draft: bool,
) -> Result<PrCreateResult, GitError> {
    let gh = gh_binary(env, gh_override).ok_or_else(|| GitError::Failed {
        args: "gh pr create".into(),
        stderr: "GitHub CLI (`gh`) is not installed or not on PATH".into(),
    })?;
    let mut cmd = Command::new(gh);
    cmd.current_dir(dir)
        .env_clear()
        .envs(env)
        .args(["pr", "create", "--title", title, "--body", body]);
    if let Some(base) = base_branch.filter(|s| !s.trim().is_empty()) {
        cmd.args(["--base", base]);
    }
    if draft {
        cmd.arg("--draft");
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let out = cmd.output()?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if !out.status.success() {
        return Err(GitError::Failed {
            args: "gh pr create".into(),
            stderr: if stderr.is_empty() { stdout } else { stderr },
        });
    }
    let url = stdout
        .lines()
        .rev()
        .find(|l| l.starts_with("http://") || l.starts_with("https://"))
        .unwrap_or(&stdout)
        .to_owned();
    Ok(PrCreateResult { url, output: stdout })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_diff_stage_commit_and_push_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        std::fs::create_dir(&remote).unwrap();
        git::run(&remote, &["init", "--bare", "-q"]).unwrap();

        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        crate::git::tests::init_repo(&repo);
        git::run(&repo, &["remote", "add", "origin", &remote.display().to_string()]).unwrap();
        git::run(&repo, &["push", "-q", "-u", "origin", "main"]).unwrap();

        // Create a feature branch and modify + add files.
        git::run(&repo, &["checkout", "-q", "-b", "norn/review-test"]).unwrap();
        std::fs::write(repo.join("README.md"), "hello\nworld\n").unwrap();
        std::fs::write(repo.join("new.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();

        let st = status("w1", &repo).unwrap();
        assert!(st.is_git);
        assert!(st.dirty);
        assert_eq!(st.branch.as_deref(), Some("norn/review-test"));
        assert_eq!(st.unstaged.len(), 1);
        assert_eq!(st.untracked.len(), 1);

        let d = diff("w1", &repo, DiffScope::Base, Some("main"), None, None).unwrap();
        assert_eq!(d.files.len(), 2);
        assert_eq!(d.total_additions, 4); // 1 in README.md + 3 in new.rs
        let readme = d.files.iter().find(|f| f.path == "README.md").unwrap();
        assert_eq!(readme.hunks[0].lines.last().unwrap().kind, DiffLineKind::Add);
        assert_eq!(readme.hunks[0].lines.last().unwrap().new_line, Some(2));

        stage(&repo, &["README.md".into()]).unwrap();
        let st2 = status("w1", &repo).unwrap();
        assert_eq!(st2.staged.len(), 1);
        assert!(st2.unstaged.is_empty());

        let c = commit(&repo, "feat: add greeting", true).unwrap();
        assert_eq!(c.subject, "feat: add greeting");
        assert!(!status("w1", &repo).unwrap().dirty);

        let commits = commits_since(&repo, "main").unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, c.hash);

        let pushed = push(&repo, None, true).unwrap();
        assert_eq!(pushed.branch, "norn/review-test");
        assert_eq!(pushed.remote, "origin");
    }
}
