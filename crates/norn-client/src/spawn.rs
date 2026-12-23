//! Starting nornd on demand.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use norn_protocol::paths::NornPaths;
use tokio::net::UnixStream;

use crate::ClientError;

const START_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// How long to wait for a lock-holding daemon's socket before retrying.
const RETRY_AFTER: Duration = Duration::from_millis(300);
/// nornd's exit code when another instance holds the lock.
const EXIT_ALREADY_RUNNING: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonStart {
    /// A daemon was already listening.
    AlreadyRunning,
    /// We started one.
    Started,
}

/// Makes sure a daemon is listening on the socket, starting one if needed.
///
/// `binary` overrides where nornd is looked up (see [`find_daemon_binary`]).
pub async fn ensure_daemon(paths: &NornPaths, binary: Option<&Path>) -> Result<DaemonStart, ClientError> {
    if is_listening(paths).await {
        return Ok(DaemonStart::AlreadyRunning);
    }
    let binary = match binary {
        Some(b) => b.to_owned(),
        None => find_daemon_binary()
            .ok_or_else(|| ClientError::Spawn("nornd not found (set NORN_DAEMON_BIN or put nornd on PATH)".into()))?,
    };
    tracing::info!(binary = %binary.display(), "starting nornd");

    let mut child = spawn_daemon(&binary, paths)?;
    let deadline = Instant::now() + START_TIMEOUT;
    // When nornd says another instance holds the lock, that instance is
    // either starting (its socket appears soon) or shutting down (its socket
    // is already gone and the lock is released in a moment). After a short
    // grace period without a socket, assume the latter and try again.
    let mut lock_busy_since: Option<Instant> = None;
    loop {
        if is_listening(paths).await {
            // Reap the child whenever it exits so it never lingers as a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(DaemonStart::Started);
        }
        if let Ok(Some(status)) = child.try_wait() {
            if status.code() != Some(EXIT_ALREADY_RUNNING) {
                return Err(ClientError::Spawn(format!(
                    "nornd exited with {status}; see logs in {}",
                    paths.log_dir.display()
                )));
            }
            let since = *lock_busy_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= RETRY_AFTER {
                child = spawn_daemon(&binary, paths)?;
                lock_busy_since = None;
            }
        }
        if Instant::now() >= deadline {
            return Err(ClientError::Spawn(format!(
                "nornd did not open {} within {}s",
                paths.socket().display(),
                START_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

fn spawn_daemon(binary: &Path, paths: &NornPaths) -> Result<std::process::Child, ClientError> {
    let mut cmd = Command::new(binary);
    // Pass our paths explicitly so the daemon listens exactly where we look.
    cmd.arg("--data-dir")
        .arg(&paths.data_dir)
        .arg("--runtime-dir")
        .arg(&paths.runtime_dir)
        .arg("--log-dir")
        .arg(&paths.log_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no parent state. It
    // detaches nornd from our session so closing the terminal or app that
    // started it does not send it SIGHUP.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| ClientError::Spawn(format!("{}: {e}", binary.display())))
}

async fn is_listening(paths: &NornPaths) -> bool {
    UnixStream::connect(paths.socket()).await.is_ok()
}

/// Looks for nornd in `NORN_DAEMON_BIN`, next to the current executable,
/// then on `PATH`.
pub fn find_daemon_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NORN_DAEMON_BIN").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    if let Some(sibling) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("nornd")))
        .filter(|p| p.is_file())
    {
        return Some(sibling);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("nornd"))
            .find(|p| p.is_file())
    })
}
