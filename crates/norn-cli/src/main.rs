//! `norn`: command-line client for nornd.

#[cfg(not(unix))]
fn main() {
    eprintln!("norn currently supports Linux and macOS only");
    std::process::exit(1);
}

#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    match cli::run().await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("norn: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
mod cli {
    use std::process::ExitCode;
    use std::time::Duration;

    use anyhow::{Context, Result};
    use clap::{Parser, Subcommand};
    use norn_client::{Client, DaemonStart, EventStream, ensure_daemon};
    use norn_protocol::api::{
        DaemonInfo, SettingsGetParams, SettingsSetParams, SubscribeParams, SubscribeResult, methods,
    };
    use norn_protocol::paths::NornPaths;
    use serde_json::{Value, json};

    #[derive(Parser)]
    #[command(name = "norn", version, about = "Norn command-line client")]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }

    #[derive(Subcommand)]
    enum Command {
        /// Manage the background daemon.
        Daemon {
            #[command(subcommand)]
            action: DaemonAction,
        },
        /// Read or change settings.
        Settings {
            #[command(subcommand)]
            action: SettingsAction,
        },
        /// Print events as they happen (Ctrl+C to stop).
        Events {
            /// Topic patterns: `settings.*`, `settings.changed`, or `*`.
            #[arg(default_value = "*")]
            topics: Vec<String>,
        },
        /// Check that the daemon answers.
        Ping,
    }

    #[derive(Subcommand)]
    enum DaemonAction {
        /// Start the daemon if it is not running.
        Start,
        /// Stop the daemon.
        Stop,
        /// Show whether the daemon runs, and its details.
        Status,
    }

    #[derive(Subcommand)]
    enum SettingsAction {
        /// Print one setting, or all of them.
        Get { key: Option<String> },
        /// Set a value. It is parsed as JSON, or stored as a string if it is not JSON.
        Set { key: String, value: String },
        /// Remove a setting.
        Unset { key: String },
    }

    const CLIENT_KIND: &str = "cli";

    pub async fn run() -> Result<ExitCode> {
        let cli = Cli::parse();
        let paths = NornPaths::resolve();
        match cli.command {
            Command::Daemon {
                action: DaemonAction::Status,
            } => match connect(&paths).await {
                Ok((client, _)) => {
                    let info: DaemonInfo = client.call(methods::DAEMON_INFO, json!({})).await?;
                    print_info(&info);
                }
                Err(_) => {
                    println!("nornd is not running");
                    return Ok(ExitCode::from(3));
                }
            },
            Command::Daemon {
                action: DaemonAction::Start,
            } => match ensure_daemon(&paths, None).await? {
                DaemonStart::AlreadyRunning => println!("nornd is already running"),
                DaemonStart::Started => println!("nornd started"),
            },
            Command::Daemon {
                action: DaemonAction::Stop,
            } => {
                let Ok((client, _)) = connect(&paths).await else {
                    println!("nornd is not running");
                    return Ok(ExitCode::SUCCESS);
                };
                let pid = client.hello().pid;
                let _: Value = client.call(methods::DAEMON_SHUTDOWN, json!({})).await?;
                let _ = tokio::time::timeout(Duration::from_secs(5), client.closed()).await;
                println!("nornd stopped (pid {pid})");
            }
            Command::Settings { action } => {
                let client = start_and_connect(&paths).await?.0;
                match action {
                    SettingsAction::Get { key } => {
                        let v: Value = client.call(methods::SETTINGS_GET, SettingsGetParams { key }).await?;
                        println!("{}", serde_json::to_string_pretty(&v)?);
                    }
                    SettingsAction::Set { key, value } => {
                        let value = serde_json::from_str(&value).unwrap_or(Value::String(value));
                        let _: Value = client
                            .call(methods::SETTINGS_SET, SettingsSetParams { key, value })
                            .await?;
                    }
                    SettingsAction::Unset { key } => {
                        let p = SettingsSetParams {
                            key,
                            value: Value::Null,
                        };
                        let _: Value = client.call(methods::SETTINGS_SET, p).await?;
                    }
                }
            }
            Command::Events { topics } => {
                let (client, mut events) = start_and_connect(&paths).await?;
                let sub: SubscribeResult = client
                    .call(
                        methods::EVENTS_SUBSCRIBE,
                        SubscribeParams {
                            topics,
                            since_seq: None,
                        },
                    )
                    .await?;
                eprintln!("listening from seq {} (Ctrl+C to stop)", sub.last_seq);
                while let Some(e) = events.recv().await {
                    println!("{} {} {}", e.seq, e.topic, e.data);
                }
                eprintln!("connection closed");
            }
            Command::Ping => {
                let client = start_and_connect(&paths).await?.0;
                let started = std::time::Instant::now();
                let reply: String = client.call(methods::PING, json!({})).await?;
                println!("{reply} in {:.2} ms", started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        Ok(ExitCode::SUCCESS)
    }

    async fn connect(paths: &NornPaths) -> Result<(Client, EventStream)> {
        Ok(Client::connect(paths, CLIENT_KIND, env!("CARGO_PKG_VERSION")).await?)
    }

    async fn start_and_connect(paths: &NornPaths) -> Result<(Client, EventStream)> {
        ensure_daemon(paths, None).await.context("starting nornd")?;
        connect(paths).await
    }

    fn print_info(info: &DaemonInfo) {
        let secs = info.uptime_ms / 1000;
        println!("nornd {} (protocol {})", info.version, info.protocol);
        println!("  pid      {}", info.pid);
        println!("  uptime   {}h {:02}m {:02}s", secs / 3600, secs / 60 % 60, secs % 60);
        println!("  clients  {}", info.clients);
        println!("  socket   {}", info.socket_path);
        println!("  data     {}", info.data_dir);
    }
}
