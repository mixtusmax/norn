//! nornd: the Norn daemon (code name Urd).
//!
//! One instance per user, guarded by a lock file. Listens on a Unix socket
//! that only the owner can open; clients must also present the token stored
//! in the data directory.

#[cfg(unix)]
mod agents;
#[cfg(unix)]
mod env;
#[cfg(unix)]
mod events;
#[cfg(unix)]
mod handlers;
#[cfg(unix)]
mod providers;
#[cfg(unix)]
mod review;
#[cfg(unix)]
mod server;
#[cfg(unix)]
mod sessions;
#[cfg(unix)]
mod terminal;
#[cfg(unix)]
mod watcher;
#[cfg(unix)]
mod workspaces;

#[cfg(not(unix))]
fn main() {
    eprintln!("nornd currently supports Linux and macOS only");
    std::process::exit(1);
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    unix_main::run()
}

#[cfg(unix)]
mod unix_main {
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::Path;
    use std::process::ExitCode;
    use std::sync::Arc;

    use anyhow::{Context, Result};
    use clap::Parser;
    use norn_core::Db;
    use norn_protocol::paths::NornPaths;
    use tokio::net::UnixListener;

    use crate::server::{self, Daemon};

    /// Exit code when another nornd already holds the lock.
    const EXIT_ALREADY_RUNNING: u8 = 3;

    #[derive(Parser)]
    #[command(name = "nornd", version, about = "Norn daemon")]
    struct Args {
        /// Also log to stderr (always on when stderr is a terminal).
        #[arg(long)]
        log_stderr: bool,
        /// Override the data directory (database, token).
        #[arg(long, value_name = "DIR")]
        data_dir: Option<std::path::PathBuf>,
        /// Override the runtime directory (socket, lock).
        #[arg(long, value_name = "DIR")]
        runtime_dir: Option<std::path::PathBuf>,
        /// Override the log directory.
        #[arg(long, value_name = "DIR")]
        log_dir: Option<std::path::PathBuf>,
    }

    pub fn run() -> ExitCode {
        let args = Args::parse();
        let mut paths = NornPaths::resolve();
        if let Some(d) = args.data_dir {
            paths.data_dir = d;
        }
        if let Some(d) = args.runtime_dir {
            paths.runtime_dir = d;
        }
        if let Some(d) = args.log_dir {
            paths.log_dir = d;
        }
        if let Err(e) = prepare_dirs(&paths) {
            eprintln!("nornd: {e:#}");
            return ExitCode::FAILURE;
        }
        let _lock = match acquire_lock(&paths.lock_file()) {
            Ok(Some(f)) => f,
            Ok(None) => {
                eprintln!("nornd: already running ({})", paths.socket().display());
                return ExitCode::from(EXIT_ALREADY_RUNNING);
            }
            Err(e) => {
                eprintln!("nornd: {e:#}");
                return ExitCode::FAILURE;
            }
        };
        let _log_guard = init_logging(&paths, args.log_stderr);

        let runtime = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                tracing::error!(error = %e, "cannot start runtime");
                return ExitCode::FAILURE;
            }
        };
        let result = runtime.block_on(serve(paths));
        // Do not wait for stray blocking work (a slow login shell, a git
        // call): the lock must be released promptly so a new daemon can start.
        runtime.shutdown_timeout(std::time::Duration::from_millis(500));
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                tracing::error!(error = format!("{e:#}"), "nornd stopped with an error");
                eprintln!("nornd: {e:#}");
                ExitCode::FAILURE
            }
        }
    }

    async fn serve(paths: NornPaths) -> Result<()> {
        let token = load_or_create_token(&paths.token_file())?;
        let db = Db::open(&paths.database()).context("opening database")?;
        let socket = paths.socket();
        // We hold the lock, so any socket file left behind is stale.
        match std::fs::remove_file(&socket) {
            Ok(()) => tracing::info!("removed stale socket"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("removing stale socket"),
        }
        let listener = UnixListener::bind(&socket).with_context(|| format!("binding {}", socket.display()))?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;

        let ended = db.end_orphaned_sessions(norn_core::now_ms())?;
        if ended > 0 {
            tracing::info!(ended, "marked sessions from the previous run as exited");
        }
        let norn_bin = find_norn_binary();
        if norn_bin.is_none() {
            tracing::warn!("norn binary not found next to nornd or on PATH; agent status hooks are off");
        }
        let (daemon, mut term_events, mut fs_events) = Daemon::new(paths, db, token, norn_bin);
        let daemon = Arc::new(daemon);
        daemon.sync_watchers();
        {
            let daemon = daemon.clone();
            tokio::spawn(async move {
                while let Some(ws_id) = fs_events.recv().await {
                    daemon.bus.publish(
                        norn_protocol::review::topics::GIT_STATUS,
                        serde_json::json!({ "workspaceId": ws_id }),
                    );
                }
            });
        }

        // Capture the agent environment now so the first session starts fast,
        // then run periodic transcript usage scans (stopping cleanly on shutdown).
        let usage_task = {
            let daemon = daemon.clone();
            tokio::spawn(async move {
                daemon.base_env().await;
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
                loop {
                    tokio::select! {
                        _ = daemon.wait_shutdown() => break,
                        _ = tick.tick() => {
                            if daemon.is_shutting_down() {
                                break;
                            }
                            let _ = daemon.refresh_usage(false).await;
                        }
                    }
                }
            })
        };
        {
            let daemon = daemon.clone();
            tokio::spawn(async move {
                while let Some(event) = term_events.recv().await {
                    match event {
                        crate::terminal::TermEvent::Exited { terminal_id, code } => {
                            daemon.on_terminal_exit(terminal_id, code)
                        }
                    }
                }
            });
        }
        {
            let daemon = daemon.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
                loop {
                    tick.tick().await;
                    daemon.decay_heuristics();
                }
            });
        }
        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            pid = std::process::id(),
            socket = %socket.display(),
            "nornd started"
        );

        let signals = {
            let daemon = daemon.clone();
            tokio::spawn(async move {
                wait_for_signal().await;
                tracing::info!("signal received, shutting down");
                daemon.request_shutdown();
            })
        };
        server::serve(daemon.clone(), listener).await;
        signals.abort();
        usage_task.abort();
        // Agents die with the daemon; their sessions become resumable history.
        daemon.terminals.kill_all();
        let _ = std::fs::remove_file(&socket);
        tracing::info!("nornd stopped");
        Ok(())
    }

    /// `norn` next to this binary, else on PATH.
    fn find_norn_binary() -> Option<std::path::PathBuf> {
        let sibling = std::env::current_exe().ok()?.parent()?.join("norn");
        if sibling.is_file() {
            return Some(sibling);
        }
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|d| d.join("norn"))
                .find(|p| p.is_file())
        })
    }

    async fn wait_for_signal() {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    }

    fn prepare_dirs(paths: &NornPaths) -> Result<()> {
        for dir in [&paths.data_dir, &paths.runtime_dir, &paths.log_dir] {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        // Socket and token live here; keep them private to the user.
        for dir in [&paths.data_dir, &paths.runtime_dir] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("securing {}", dir.display()))?;
        }
        Ok(())
    }

    /// Returns `Ok(None)` when another process holds the lock.
    fn acquire_lock(path: &Path) -> Result<Option<File>> {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e).context("locking"),
        }
        file.set_len(0)?;
        writeln!(file, "{}", std::process::id())?;
        Ok(Some(file))
    }

    fn load_or_create_token(path: &Path) -> Result<String> {
        if let Ok(existing) = std::fs::read_to_string(path) {
            let existing = existing.trim();
            if existing.len() == 64 && existing.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(existing.to_owned());
            }
            tracing::warn!("token file is malformed, generating a new one");
        }
        let mut raw = [0u8; 32];
        File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut raw))
            .context("reading /dev/urandom")?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let tmp = path.with_extension("token.tmp");
        {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(token.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(token)
    }

    fn init_logging(paths: &NornPaths, log_stderr: bool) -> tracing_appender::non_blocking::WorkerGuard {
        use std::io::IsTerminal;
        use tracing_subscriber::prelude::*;
        use tracing_subscriber::{EnvFilter, fmt};

        let appender = tracing_appender::rolling::daily(&paths.log_dir, "nornd.log");
        let (file_writer, guard) = tracing_appender::non_blocking(appender);
        let filter = EnvFilter::try_from_env("NORN_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
        let stderr_layer =
            (log_stderr || std::io::stderr().is_terminal()).then(|| fmt::layer().with_writer(std::io::stderr));
        tracing_subscriber::registry()
            .with(filter)
            .with(fmt::layer().with_ansi(false).with_writer(file_writer))
            .with(stderr_layer)
            .init();
        guard
    }
}
