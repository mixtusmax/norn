//! Request handlers for authenticated clients.

use norn_core::DbError;
use norn_protocol::RpcError;
use norn_protocol::api::{DaemonInfo, SettingsChanged, SettingsGetParams, SettingsSetParams, methods, topics};
use norn_protocol::message::codes;
use norn_protocol::model::{
    self, AgentInfo, AgentKind, IdParams, ProjectAddParams, SessionHookParams, SessionListParams, SessionRenameParams,
    SessionStartParams, TerminalResizeParams, WorkspaceCreateParams, WorkspaceDeleteParams, WorkspaceListParams,
};
use norn_protocol::providers::{
    self as prov, BackupListParams, PricingSaveParams, ProfileSaveParams, ProviderLoginParams, ProviderSaveParams,
    ProviderTestParams, UsageSummaryParams,
};
use norn_protocol::review::{
    self as rev, GitCommitDraftParams, GitCommitParams, GitDiffParams, GitLogParams, GitPrCreateParams,
    GitPrDraftParams, GitPushParams, GitStageParams, ReviewAddParams, ReviewListParams, ReviewSendParams,
    ReviewUpdateParams, WorkspaceIdParams,
};
use serde_json::Value;

use crate::agents;
use crate::server::{Daemon, parse};

pub async fn dispatch(daemon: &Daemon, method: &str, params: Value) -> Result<Value, RpcError> {
    match method {
        methods::PING => Ok(Value::String("pong".into())),
        methods::DAEMON_INFO => to_value(daemon_info(daemon)),
        methods::SETTINGS_GET => {
            let p: SettingsGetParams = parse(params)?;
            match p.key {
                Some(key) => Ok(daemon.db.setting(&key).map_err(db_error)?.unwrap_or(Value::Null)),
                None => Ok(Value::Object(daemon.db.settings().map_err(db_error)?)),
            }
        }
        methods::SETTINGS_SET => {
            let p: SettingsSetParams = parse(params)?;
            if daemon.db.set_setting(&p.key, &p.value).map_err(db_error)? {
                let changed = SettingsChanged {
                    key: p.key,
                    value: p.value,
                };
                daemon.bus.publish(topics::SETTINGS_CHANGED, to_value(changed)?);
            }
            Ok(Value::Null)
        }
        model::methods::AGENT_LIST => to_value(agent_list(daemon).await),

        model::methods::PROJECT_LIST => to_value(daemon.db.projects().map_err(db_error)?),
        model::methods::PROJECT_ADD => {
            let p: ProjectAddParams = parse(params)?;
            to_value(daemon.add_project(&p.path).await?)
        }
        model::methods::PROJECT_REMOVE => {
            let p: IdParams = parse(params)?;
            daemon.remove_project(&p.id).map(|_| Value::Null)
        }

        model::methods::WORKSPACE_LIST => {
            let p: WorkspaceListParams = parse(params)?;
            to_value(
                daemon
                    .db
                    .workspaces(p.project_id.as_deref(), p.include_archived)
                    .map_err(db_error)?,
            )
        }
        model::methods::WORKSPACE_CREATE => {
            let p: WorkspaceCreateParams = parse(params)?;
            to_value(daemon.create_workspace(p).await?)
        }
        model::methods::WORKSPACE_ARCHIVE => {
            let p: IdParams = parse(params)?;
            to_value(daemon.archive_workspace(&p.id)?)
        }
        model::methods::WORKSPACE_DELETE => {
            let p: WorkspaceDeleteParams = parse(params)?;
            daemon.delete_workspace(&p.id, p.force).await.map(|_| Value::Null)
        }

        model::methods::SESSION_LIST => {
            let p: SessionListParams = parse(params)?;
            let sessions = daemon.db.sessions(p.workspace_id.as_deref()).map_err(db_error)?;
            to_value(sessions.into_iter().map(|s| daemon.view(s)).collect::<Vec<_>>())
        }
        model::methods::SESSION_START => {
            let p: SessionStartParams = parse(params)?;
            to_value(daemon.start_session(p).await?)
        }
        model::methods::SESSION_STOP => {
            let p: IdParams = parse(params)?;
            daemon.stop_session(&p.id).map(|_| Value::Null)
        }
        model::methods::SESSION_RENAME => {
            let p: SessionRenameParams = parse(params)?;
            let title = p.title.trim();
            if title.is_empty() {
                return Err(RpcError::invalid_params("title is empty"));
            }
            let mut s = daemon
                .db
                .session(&p.id)
                .map_err(db_error)?
                .ok_or_else(|| RpcError::failed("no such session"))?;
            s.title = title.to_owned();
            daemon.db.update_session(&s).map_err(db_error)?;
            daemon.publish_session(&s);
            Ok(Value::Null)
        }
        model::methods::SESSION_REMOVE => {
            let p: IdParams = parse(params)?;
            daemon.remove_session(&p.id).map(|_| Value::Null)
        }
        model::methods::SESSION_HOOK => {
            let p: SessionHookParams = parse(params)?;
            daemon.apply_hook(p).map(|_| Value::Null)
        }

        model::methods::TERMINAL_RESIZE => {
            let p: TerminalResizeParams = parse(params)?;
            let t = daemon
                .terminals
                .get(p.terminal_id)
                .ok_or_else(|| RpcError::failed("no such terminal"))?;
            t.resize(p.cols, p.rows);
            Ok(Value::Null)
        }

        prov::methods::PROVIDER_PRESETS => to_value(daemon.provider_presets()),
        prov::methods::PROVIDER_LIST => to_value(daemon.provider_list()?),
        prov::methods::PROVIDER_SAVE => {
            let p: ProviderSaveParams = parse(params)?;
            to_value(daemon.provider_save(p).await?)
        }
        prov::methods::PROVIDER_DELETE => {
            let p: IdParams = parse(params)?;
            daemon.provider_delete(&p.id).map(|_| Value::Null)
        }
        prov::methods::PROVIDER_TEST => {
            let p: ProviderTestParams = parse(params)?;
            to_value(daemon.provider_test(p).await?)
        }
        prov::methods::PROVIDER_BALANCE => {
            let p: IdParams = parse(params)?;
            to_value(daemon.provider_balance(&p.id).await?)
        }
        prov::methods::PROVIDER_LOGIN => {
            let p: ProviderLoginParams = parse(params)?;
            to_value(daemon.provider_login(p).await?)
        }
        prov::methods::PROVIDER_IMPORT_ACCOUNT => {
            let p: IdParams = parse(params)?;
            to_value(daemon.provider_import_account(&p.id).await?)
        }
        prov::methods::PROVIDER_LOGOUT => {
            let p: IdParams = parse(params)?;
            to_value(daemon.provider_logout(&p.id)?)
        }

        prov::methods::PROFILE_LIST => to_value(daemon.profile_list()?),
        prov::methods::PROFILE_SAVE => {
            let p: ProfileSaveParams = parse(params)?;
            to_value(daemon.profile_save(p)?)
        }
        prov::methods::PROFILE_DELETE => {
            let p: IdParams = parse(params)?;
            daemon.profile_delete(&p.id).map(|_| Value::Null)
        }
        prov::methods::PROFILE_APPLY => {
            let p: IdParams = parse(params)?;
            to_value(daemon.profile_apply(&p.id).await?)
        }

        prov::methods::BACKUP_LIST => {
            let p: BackupListParams = parse(params)?;
            to_value(daemon.backup_list(p)?)
        }
        prov::methods::BACKUP_RESTORE => {
            let p: IdParams = parse(params)?;
            to_value(daemon.backup_restore(&p.id)?)
        }

        prov::methods::USAGE_SUMMARY => {
            let p: UsageSummaryParams = parse(params)?;
            to_value(daemon.usage_summary(p.days)?)
        }
        prov::methods::USAGE_REFRESH => to_value(daemon.refresh_usage(true).await?),

        prov::methods::PRICING_LIST => to_value(daemon.pricing_list()),
        prov::methods::PRICING_SAVE => {
            let p: PricingSaveParams = parse(params)?;
            to_value(daemon.pricing_save(p.prices)?)
        }

        rev::methods::GIT_STATUS => {
            let p: WorkspaceIdParams = parse(params)?;
            to_value(daemon.git_status(&p.workspace_id).await?)
        }
        rev::methods::GIT_DIFF => {
            let p: GitDiffParams = parse(params)?;
            to_value(daemon.git_diff(p).await?)
        }
        rev::methods::GIT_LOG => {
            let p: GitLogParams = parse(params)?;
            to_value(daemon.git_log(p).await?)
        }
        rev::methods::GIT_STAGE => {
            let p: GitStageParams = parse(params)?;
            to_value(daemon.git_stage(p).await?)
        }
        rev::methods::GIT_UNSTAGE => {
            let p: GitStageParams = parse(params)?;
            to_value(daemon.git_unstage(p).await?)
        }
        rev::methods::GIT_COMMIT_DRAFT => {
            let p: GitCommitDraftParams = parse(params)?;
            to_value(daemon.git_commit_draft(&p.workspace_id, p.include_unstaged).await?)
        }
        rev::methods::GIT_COMMIT => {
            let p: GitCommitParams = parse(params)?;
            to_value(daemon.git_commit(p).await?)
        }
        rev::methods::GIT_PUSH => {
            let p: GitPushParams = parse(params)?;
            to_value(daemon.git_push(p).await?)
        }
        rev::methods::GIT_PR_DRAFT => {
            let p: GitPrDraftParams = parse(params)?;
            to_value(daemon.git_pr_draft(p).await?)
        }
        rev::methods::GIT_PR_CREATE => {
            let p: GitPrCreateParams = parse(params)?;
            to_value(daemon.git_pr_create(p).await?)
        }

        rev::methods::REVIEW_LIST => {
            let p: ReviewListParams = parse(params)?;
            to_value(daemon.review_list(p)?)
        }
        rev::methods::REVIEW_ADD => {
            let p: ReviewAddParams = parse(params)?;
            to_value(daemon.review_add(p)?)
        }
        rev::methods::REVIEW_UPDATE => {
            let p: ReviewUpdateParams = parse(params)?;
            to_value(daemon.review_update(p)?)
        }
        rev::methods::REVIEW_DELETE => {
            let p: IdParams = parse(params)?;
            daemon.review_delete(&p.id).map(|_| Value::Null)
        }
        rev::methods::REVIEW_SEND_TO_AGENT => {
            let p: ReviewSendParams = parse(params)?;
            to_value(daemon.review_send_to_agent(p).await?)
        }

        _ => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method {method:?}"),
        )),
    }
}

fn daemon_info(d: &Daemon) -> DaemonInfo {
    DaemonInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: norn_protocol::PROTOCOL_VERSION,
        pid: std::process::id(),
        started_at_ms: d.started_at_ms,
        uptime_ms: d.uptime_ms(),
        clients: d.clients(),
        data_dir: d.paths.data_dir.display().to_string(),
        socket_path: d.paths.socket().display().to_string(),
    }
}

async fn agent_list(daemon: &Daemon) -> Vec<AgentInfo> {
    let env = daemon.base_env().await.clone();
    let overrides: Vec<Option<String>> = AgentKind::ALL
        .iter()
        .map(|k| {
            let key = format!("agents.{}.path", k.as_str());
            daemon
                .db
                .setting(&key)
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_owned))
        })
        .collect();
    let hooks = daemon.norn_bin.is_some();
    tokio::task::spawn_blocking(move || {
        AgentKind::ALL
            .iter()
            .zip(overrides)
            .map(|(&kind, over)| {
                let path = agents::locate(kind, &env, over.as_deref());
                let version = match (kind, &path) {
                    (AgentKind::Shell, _) | (_, None) => None,
                    (_, Some(p)) => version_of(p),
                };
                AgentInfo {
                    kind,
                    display_name: kind.display_name().to_owned(),
                    installed: path.is_some(),
                    path: path.map(|p| p.display().to_string()),
                    version,
                    status_hooks: hooks && kind != AgentKind::Shell,
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// First line of `<bin> --version`, if it answers within 5 seconds.
fn version_of(bin: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut child = std::process::Command::new(bin)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while child.try_wait().ok()?.is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    out.lines()
        .next()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
}

pub fn to_value<T: serde::Serialize>(v: T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::internal(e.to_string()))
}

pub fn db_error(e: DbError) -> RpcError {
    match e {
        DbError::Invalid(msg) => RpcError::invalid_params(msg),
        other => {
            tracing::error!(error = %other, "database error");
            RpcError::internal("database error")
        }
    }
}
