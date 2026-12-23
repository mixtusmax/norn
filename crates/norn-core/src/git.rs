//! Thin wrapper over the system `git` binary (design 8.2): same config,
//! hooks and credentials as the user's own git. Blocking; call from a
//! blocking context.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git is not installed or not on PATH")]
    NotInstalled,
    #[error("git {args} failed: {stderr}")]
    Failed { args: String, stderr: String },
    #[error("git {0} timed out")]
    Timeout(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Runs `git -C dir args...` and returns trimmed stdout.
pub fn run(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    run_with_timeout(dir, args, DEFAULT_TIMEOUT)
}

pub fn run_with_timeout(dir: &Path, args: &[&str], timeout: Duration) -> Result<String, GitError> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // Never prompt: a hidden prompt would hang the daemon.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Io(e),
        })?;

    // Drain pipes on threads so a chatty git cannot fill a pipe and block.
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError::Timeout(args.join(" ")));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    if status.success() {
        Ok(out.trim_end().to_owned())
    } else {
        Err(GitError::Failed {
            args: args.join(" "),
            stderr: err.trim().to_owned(),
        })
    }
}

/// Root of the repository containing `path`, or `None` if it is not in one.
pub fn toplevel(path: &Path) -> Option<PathBuf> {
    run(path, &["rev-parse", "--show-toplevel"]).ok().map(PathBuf::from)
}

/// The branch new work should start from: the remote's HEAD branch if known,
/// else the current branch, else `main`.
pub fn default_branch(repo: &Path) -> Option<String> {
    if let Ok(r) = run(
        repo,
        &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"],
    ) && let Some(b) = r.strip_prefix("origin/")
        && branch_exists(repo, b)
    {
        return Some(b.to_owned());
    }
    current_branch(repo)
}

pub fn current_branch(repo: &Path) -> Option<String> {
    run(repo, &["branch", "--show-current"]).ok().filter(|b| !b.is_empty())
}

pub fn branch_exists(repo: &Path, branch: &str) -> bool {
    run(
        repo,
        &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )
    .is_ok()
}

/// True if `rev` resolves to a commit.
pub fn rev_exists(repo: &Path, rev: &str) -> bool {
    run(
        repo,
        &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")],
    )
    .is_ok()
}

/// `git worktree add -b <branch> <path> <base>`.
pub fn worktree_add(repo: &Path, path: &Path, branch: &str, base: &str) -> Result<(), GitError> {
    let path = path.to_string_lossy();
    run_with_timeout(
        repo,
        &["worktree", "add", "-b", branch, &path, base],
        Duration::from_secs(120),
    )
    .map(|_| ())
}

/// `git worktree remove [--force] <path>`, then prunes stale entries.
pub fn worktree_remove(repo: &Path, path: &Path, force: bool) -> Result<(), GitError> {
    let path = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path);
    run(repo, &args)?;
    let _ = run(repo, &["worktree", "prune"]);
    Ok(())
}

/// True if the work tree has uncommitted changes (tracked or untracked).
pub fn is_dirty(dir: &Path) -> Result<bool, GitError> {
    Ok(!run(dir, &["status", "--porcelain"])?.is_empty())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A repo with one commit on `main`.
    pub(crate) fn init_repo(dir: &Path) {
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "test@example.invalid"],
            vec!["config", "user.name", "Test"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            run(dir, &args).unwrap();
        }
        std::fs::write(dir.join("README.md"), "hello\n").unwrap();
        run(dir, &["add", "."]).unwrap();
        run(dir, &["commit", "-q", "-m", "init"]).unwrap();
    }

    #[test]
    fn worktree_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);

        let top = toplevel(&repo).unwrap();
        assert_eq!(top.canonicalize().unwrap(), repo.canonicalize().unwrap());
        assert_eq!(default_branch(&repo).as_deref(), Some("main"));
        assert!(toplevel(tmp.path()).is_none());

        let wt = tmp.path().join("wt");
        worktree_add(&repo, &wt, "norn/task", "main").unwrap();
        assert!(wt.join("README.md").exists());
        assert!(branch_exists(&repo, "norn/task"));
        assert_eq!(current_branch(&wt).as_deref(), Some("norn/task"));

        std::fs::write(wt.join("new.txt"), "x").unwrap();
        assert!(is_dirty(&wt).unwrap());
        assert!(
            worktree_remove(&repo, &wt, false).is_err(),
            "dirty worktree needs force"
        );
        worktree_remove(&repo, &wt, true).unwrap();
        assert!(!wt.exists());
    }
}
