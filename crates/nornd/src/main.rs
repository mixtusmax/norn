//! nornd: the Norn daemon (code name Urd).
//!
//! One instance per user, guarded by a lock file. Listens on a Unix socket
//! that only the owner can open; clients must also present the token stored
//! in the data directory.

#[cfg(unix)]
mod events;
#[cfg(unix)]
mod handlers;
#[cfg(unix)]
mod server;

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
        match runtime.block_on(serve(paths)) {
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

        let daemon = Arc::new(Daemon::new(paths, db, token));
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
        let _ = std::fs::remove_file(&socket);
        tracing::info!("nornd stopped");
        Ok(())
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
