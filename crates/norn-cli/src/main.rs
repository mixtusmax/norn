//! `norn`: command-line client for nornd.

#[cfg(unix)]
mod attach;
#[cfg(unix)]
mod hook;
#[cfg(unix)]
mod pick;
#[cfg(unix)]
mod providers;
#[cfg(unix)]
mod review;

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
    use std::io::IsTerminal;
    use std::process::ExitCode;
    use std::time::Duration;

    use anyhow::{Context, Result, bail};
    use clap::{Parser, Subcommand, ValueEnum};
    use norn_client::{Client, DaemonStart, EventStream, ensure_daemon};
    use norn_protocol::api::{
        DaemonInfo, SettingsGetParams, SettingsSetParams, SubscribeParams, SubscribeResult, methods as base,
    };
    use norn_protocol::model::{
        AgentKind, IdParams, Project, ProjectAddParams, Session, SessionListParams, SessionStartParams, SessionStatus,
        Workspace, WorkspaceCreateParams, WorkspaceDeleteParams, WorkspaceKind, WorkspaceListParams, methods,
    };
    use norn_protocol::paths::NornPaths;
    use serde_json::{Value, json};

    use crate::{attach, hook, pick, providers, review};

    #[derive(Parser)]
    #[command(name = "norn", version, about = "Norn: run and manage AI coding agents")]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }

    #[derive(Subcommand)]
    enum Command {
        /// List projects, workspaces and sessions.
        Ls {
            /// Include archived workspaces and ended sessions.
            #[arg(short, long)]
            all: bool,
        },
        /// Start a session (in the workspace of the current directory) and attach to it.
        New {
            /// What to run.
            #[arg(short, long, value_enum, default_value_t = Agent::Claude)]
            agent: Agent,
            /// Workspace: id, name or path. Default: the one containing the current directory.
            #[arg(long = "in", value_name = "WORKSPACE")]
            workspace: Option<String>,
            #[arg(short, long)]
            title: Option<String>,
            /// Use a specific provider profile for this session only (does not edit global configs).
            #[arg(long)]
            profile: Option<String>,
            /// Do not attach after starting.
            #[arg(short, long)]
            detach: bool,
            /// Shell only: a command to run instead of an interactive shell.
            #[arg(last = true)]
            command: Vec<String>,
        },
        /// Show a session in this terminal. Detach with Ctrl+].
        Attach {
            /// Session id (or its last characters) or title.
            session: String,
        },
        /// Stop a running session.
        Stop { session: String },
        /// Remove an ended session from the list.
        Rm { session: String },
        /// Manage projects.
        Project {
            #[command(subcommand)]
            action: ProjectAction,
        },
        /// Manage workspaces (git worktrees).
        #[command(alias = "ws")]
        Workspace {
            #[command(subcommand)]
            action: WorkspaceAction,
        },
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
        /// Manage model API providers and relays.
        Provider {
            #[command(subcommand)]
            action: providers::ProviderAction,
        },
        /// Manage and switch provider profiles.
        Profile {
            #[command(subcommand)]
            action: providers::ProfileAction,
        },
        /// View and restore automatic CLI config backups.
        Backup {
            #[command(subcommand)]
            action: providers::BackupAction,
        },
        /// Show token usage and estimated cost from CLI transcripts.
        Usage {
            /// Number of days to summarize (default 7).
            #[arg(long, default_value_t = 7)]
            days: u32,
            /// Rescan transcripts now before summarizing.
            #[arg(short, long)]
            refresh: bool,
        },
        /// Inspect git status/diff, commit, push and create PRs.
        Git {
            #[command(subcommand)]
            action: review::GitAction,
        },
        /// Manage line-level code review notes and send them to an agent.
        Review {
            #[command(subcommand)]
            action: review::ReviewAction,
        },
        /// Print events as they happen (Ctrl+C to stop).
        Events {
            /// Topic patterns: `session.*`, `settings.changed`, or `*`.
            #[arg(default_value = "*")]
            topics: Vec<String>,
        },
        /// Check that the daemon answers.
        Ping,
        /// Called by agent CLIs inside Norn sessions to report their status.
        #[command(hide = true)]
        Hook { agent: String, payload: Option<String> },
    }

    #[derive(Clone, Copy, ValueEnum)]
    enum Agent {
        Claude,
        Codex,
        Shell,
    }

    impl From<Agent> for AgentKind {
        fn from(a: Agent) -> Self {
            match a {
                Agent::Claude => AgentKind::ClaudeCode,
                Agent::Codex => AgentKind::Codex,
                Agent::Shell => AgentKind::Shell,
            }
        }
    }

    #[derive(Subcommand)]
    enum ProjectAction {
        /// Add a directory (a git repository root is found automatically).
        Add {
            #[arg(default_value = ".")]
            path: String,
        },
        /// Forget a project. Files on disk are not touched.
        Rm { project: String },
    }

    #[derive(Subcommand)]
    enum WorkspaceAction {
        /// Create a git worktree for a task.
        New {
            name: String,
            /// Project: id, name or path. Default: the one containing the current directory.
            #[arg(short, long)]
            project: Option<String>,
            /// Branch or commit to start from (default: the project's default branch).
            #[arg(short, long)]
            base: Option<String>,
        },
        /// Hide a workspace without deleting it.
        Archive { workspace: String },
        /// Delete a worktree workspace (its branch is kept).
        Rm {
            workspace: String,
            /// Even with uncommitted changes.
            #[arg(short, long)]
            force: bool,
        },
    }

    #[derive(Subcommand)]
    enum DaemonAction {
        /// Start the daemon if it is not running.
        Start,
        /// Stop the daemon (and every running session).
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
            Command::Hook { agent, payload } => return Ok(hook::run(&agent, payload).await),
            Command::Ls { all } => {
                let client = start_and_connect(&paths).await?.0;
                list(&client, all).await?;
            }
            Command::New {
                agent,
                workspace,
                title,
                profile,
                detach,
                command,
            } => {
                let (client, mut events) = start_and_connect(&paths).await?;
                let workspaces = all_workspaces(&client).await?;
                let ws = pick::workspace(&workspaces, workspace.as_deref())?;
                let agent = AgentKind::from(agent);
                if !command.is_empty() && agent != AgentKind::Shell {
                    bail!("a command can only be given with --agent shell");
                }
                let profile_id = match profile {
                    Some(q) => {
                        let list: Vec<norn_protocol::providers::Profile> = client
                            .call(norn_protocol::providers::methods::PROFILE_LIST, json!({}))
                            .await?;
                        Some(providers::pick_profile(&list, &q)?.id.clone())
                    }
                    None => None,
                };
                let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
                let session: Session = client
                    .call(
                        methods::SESSION_START,
                        SessionStartParams {
                            workspace_id: ws.id.clone(),
                            agent,
                            title,
                            command: (!command.is_empty()).then(|| command.join(" ")),
                            resume_session_id: None,
                            profile_id,
                            cols,
                            rows,
                        },
                    )
                    .await?;
                if detach || !std::io::stdin().is_terminal() {
                    println!(
                        "started {} ({}) in {}",
                        session.title,
                        pick::short(&session.id),
                        ws.name
                    );
                } else {
                    return attach_and_report(&client, &mut events, &session).await;
                }
            }
            Command::Attach { session } => {
                let (client, mut events) = start_and_connect(&paths).await?;
                let sessions: Vec<Session> = client.call(methods::SESSION_LIST, SessionListParams::default()).await?;
                let s = pick::session(&sessions, &session)?.clone();
                return attach_and_report(&client, &mut events, &s).await;
            }
            Command::Stop { session } => {
                let client = start_and_connect(&paths).await?.0;
                let sessions: Vec<Session> = client.call(methods::SESSION_LIST, SessionListParams::default()).await?;
                let s = pick::session(&sessions, &session)?;
                let _: Value = client
                    .call(methods::SESSION_STOP, IdParams { id: s.id.clone() })
                    .await?;
                println!("stopped {}", s.title);
            }
            Command::Rm { session } => {
                let client = start_and_connect(&paths).await?.0;
                let sessions: Vec<Session> = client.call(methods::SESSION_LIST, SessionListParams::default()).await?;
                let s = pick::session(&sessions, &session)?;
                let _: Value = client
                    .call(methods::SESSION_REMOVE, IdParams { id: s.id.clone() })
                    .await?;
                println!("removed {}", s.title);
            }
            Command::Project { action } => {
                let client = start_and_connect(&paths).await?.0;
                match action {
                    ProjectAction::Add { path } => {
                        let abs = std::path::absolute(&path).unwrap_or_else(|_| path.clone().into());
                        let p: Project = client
                            .call(
                                methods::PROJECT_ADD,
                                ProjectAddParams {
                                    path: abs.display().to_string(),
                                },
                            )
                            .await?;
                        println!("project {} at {}", p.name, p.root_path);
                    }
                    ProjectAction::Rm { project } => {
                        let projects: Vec<Project> = client.call(methods::PROJECT_LIST, json!({})).await?;
                        let p = pick::project(&projects, &project)?;
                        let _: Value = client
                            .call(methods::PROJECT_REMOVE, IdParams { id: p.id.clone() })
                            .await?;
                        println!("removed project {} (files untouched)", p.name);
                    }
                }
            }
            Command::Workspace { action } => {
                let client = start_and_connect(&paths).await?.0;
                match action {
                    WorkspaceAction::New { name, project, base } => {
                        let project_id = match project {
                            Some(q) => {
                                let projects: Vec<Project> = client.call(methods::PROJECT_LIST, json!({})).await?;
                                pick::project(&projects, &q)?.id.clone()
                            }
                            None => pick::workspace(&all_workspaces(&client).await?, None)?
                                .project_id
                                .clone(),
                        };
                        let ws: Workspace = client
                            .call(
                                methods::WORKSPACE_CREATE,
                                WorkspaceCreateParams {
                                    project_id,
                                    name,
                                    worktree: true,
                                    base_ref: base,
                                },
                            )
                            .await?;
                        println!(
                            "workspace {} on branch {} at {}",
                            ws.name,
                            ws.branch.as_deref().unwrap_or("?"),
                            ws.path
                        );
                    }
                    WorkspaceAction::Archive { workspace } => {
                        let ws = pick::workspace(&all_workspaces(&client).await?, Some(&workspace))?.clone();
                        let _: Value = client.call(methods::WORKSPACE_ARCHIVE, IdParams { id: ws.id }).await?;
                        println!("archived {}", ws.name);
                    }
                    WorkspaceAction::Rm { workspace, force } => {
                        let ws = pick::workspace(&all_workspaces(&client).await?, Some(&workspace))?.clone();
                        let _: Value = client
                            .call(methods::WORKSPACE_DELETE, WorkspaceDeleteParams { id: ws.id, force })
                            .await?;
                        println!(
                            "deleted {} (branch {} kept)",
                            ws.name,
                            ws.branch.as_deref().unwrap_or("-")
                        );
                    }
                }
            }
            Command::Daemon {
                action: DaemonAction::Status,
            } => match connect(&paths).await {
                Ok((client, _)) => {
                    let info: DaemonInfo = client.call(base::DAEMON_INFO, json!({})).await?;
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
                let _: Value = client.call(base::DAEMON_SHUTDOWN, json!({})).await?;
                let _ = tokio::time::timeout(Duration::from_secs(5), client.closed()).await;
                println!("nornd stopped (pid {pid})");
            }
            Command::Settings { action } => {
                let client = start_and_connect(&paths).await?.0;
                match action {
                    SettingsAction::Get { key } => {
                        let v: Value = client.call(base::SETTINGS_GET, SettingsGetParams { key }).await?;
                        println!("{}", serde_json::to_string_pretty(&v)?);
                    }
                    SettingsAction::Set { key, value } => {
                        let value = serde_json::from_str(&value).unwrap_or(Value::String(value));
                        let _: Value = client
                            .call(base::SETTINGS_SET, SettingsSetParams { key, value })
                            .await?;
                    }
                    SettingsAction::Unset { key } => {
                        let p = SettingsSetParams {
                            key,
                            value: Value::Null,
                        };
                        let _: Value = client.call(base::SETTINGS_SET, p).await?;
                    }
                }
            }
            Command::Provider { action } => {
                let client = start_and_connect(&paths).await?.0;
                providers::run_provider(&client, action).await?;
            }
            Command::Profile { action } => {
                let client = start_and_connect(&paths).await?.0;
                providers::run_profile(&client, action).await?;
            }
            Command::Backup { action } => {
                let client = start_and_connect(&paths).await?.0;
                providers::run_backup(&client, action).await?;
            }
            Command::Usage { days, refresh } => {
                let client = start_and_connect(&paths).await?.0;
                providers::run_usage(&client, days, refresh).await?;
            }
            Command::Git { action } => {
                let client = start_and_connect(&paths).await?.0;
                review::run_git(&client, action).await?;
            }
            Command::Review { action } => {
                let client = start_and_connect(&paths).await?.0;
                review::run_review(&client, action).await?;
            }
            Command::Events { topics } => {
                let (client, mut events) = start_and_connect(&paths).await?;
                let sub: SubscribeResult = client
                    .call(
                        base::EVENTS_SUBSCRIBE,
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
                let reply: String = client.call(base::PING, json!({})).await?;
                println!("{reply} in {:.2} ms", started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        Ok(ExitCode::SUCCESS)
    }

    async fn attach_and_report(client: &Client, events: &mut EventStream, s: &Session) -> Result<ExitCode> {
        match attach::attach(client, events, s).await? {
            attach::Outcome::Detached => {
                eprintln!(
                    "detached from {} ({}); `norn attach {}` to return",
                    s.title,
                    pick::short(&s.id),
                    pick::short(&s.id)
                );
                Ok(ExitCode::SUCCESS)
            }
            attach::Outcome::Exited(code) => {
                eprintln!(
                    "{} exited{}",
                    s.title,
                    code.map(|c| format!(" with code {c}")).unwrap_or_default()
                );
                Ok(ExitCode::SUCCESS)
            }
        }
    }

    async fn all_workspaces(client: &Client) -> Result<Vec<Workspace>> {
        Ok(client
            .call(
                methods::WORKSPACE_LIST,
                WorkspaceListParams {
                    project_id: None,
                    include_archived: false,
                },
            )
            .await?)
    }

    async fn list(client: &Client, all: bool) -> Result<()> {
        let projects: Vec<Project> = client.call(methods::PROJECT_LIST, json!({})).await?;
        let workspaces: Vec<Workspace> = client
            .call(
                methods::WORKSPACE_LIST,
                WorkspaceListParams {
                    project_id: None,
                    include_archived: all,
                },
            )
            .await?;
        let sessions: Vec<Session> = client.call(methods::SESSION_LIST, SessionListParams::default()).await?;
        if projects.is_empty() {
            println!("No projects yet. Add one with `norn project add <path>`.");
            return Ok(());
        }
        let color = std::io::stdout().is_terminal();
        let paint = |code: &str, s: &str| {
            if color {
                format!("\x1b[{code}m{s}\x1b[0m")
            } else {
                s.to_owned()
            }
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let tidy = |p: &str| match p.strip_prefix(&home) {
            Some(rest) if !home.is_empty() => format!("~{rest}"),
            _ => p.to_owned(),
        };
        for p in &projects {
            println!("{}  {}", paint("1", &p.name), paint("2", &tidy(&p.root_path)));
            for w in workspaces.iter().filter(|w| w.project_id == p.id) {
                let label = if w.kind == WorkspaceKind::Main {
                    "main".to_owned()
                } else {
                    w.name.clone()
                };
                println!(
                    "  {} {:<20} {:<24} {}",
                    paint("2", &pick::short(&w.id)),
                    label,
                    w.branch.as_deref().unwrap_or("-"),
                    paint("2", &tidy(&w.path))
                );
                for s in sessions.iter().filter(|s| s.workspace_id == w.id) {
                    if !all && s.status == SessionStatus::Exited {
                        continue;
                    }
                    let (code, text) = match s.status {
                        SessionStatus::Working => ("34", "working"),
                        SessionStatus::WaitingInput => ("33;1", "needs input"),
                        SessionStatus::Idle => ("32", "idle"),
                        SessionStatus::Starting => ("36", "starting"),
                        SessionStatus::Exited => ("2", "exited"),
                    };
                    let detail = s.status_detail.as_deref().map(|d| format!("  {d}")).unwrap_or_default();
                    println!(
                        "      {} {:<18} {}{}",
                        paint("2", &pick::short(&s.id)),
                        s.title,
                        paint(code, text),
                        paint("2", &detail)
                    );
                }
            }
        }
        Ok(())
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
