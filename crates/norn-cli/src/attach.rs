//! `norn attach`: shows a session's terminal in the current terminal.
//!
//! Runs on the alternate screen so the user's own scrollback survives, puts
//! the terminal in raw mode, and detaches on Ctrl+].

use std::io::Write;

use anyhow::{Context, Result};
use norn_client::Client;
use norn_protocol::api::{SubscribeParams, SubscribeResult, methods as base};
use norn_protocol::model::{Session, SessionStatus, TerminalResizeParams, methods, topics};
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::signal::unix::{SignalKind, signal};

/// Ctrl+] (as in telnet).
const DETACH_KEY: u8 = 0x1d;
/// Daemon snapshots start with a full reset, which would also leave the
/// alternate screen; a plain clear is enough here.
const SNAPSHOT_RESET: &[u8] = b"\x1bc\x1b[3J";
const CLEAR: &[u8] = b"\x1b[H\x1b[2J";
/// Turn off modes an app may have left on: cursor keys, bracketed paste,
/// mouse reporting; show the cursor; reset colors.
const RESTORE_MODES: &[u8] = b"\x1b[?1l\x1b[?2004l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?25h\x1b[m";

pub enum Outcome {
    Detached,
    Exited(Option<i32>),
}

struct RawGuard;
impl Drop for RawGuard {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(RESTORE_MODES);
        let _ = out.write_all(b"\x1b[?1049l");
        let _ = out.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

pub async fn attach(client: &Client, events: &mut norn_client::EventStream, session: &Session) -> Result<Outcome> {
    let tid = session
        .terminal_id
        .context("this session ended before the daemon last restarted; its screen is gone")?;
    let _: SubscribeResult = client
        .call(
            base::EVENTS_SUBSCRIBE,
            SubscribeParams {
                topics: vec![topics::SESSION_CHANGED.into()],
                since_seq: None,
            },
        )
        .await?;
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let (info, mut output) = client.attach_terminal(tid, cols, rows).await?;

    crossterm::terminal::enable_raw_mode().context("switching the terminal to raw mode")?;
    let _guard = RawGuard;
    let mut stdout = std::io::stdout();
    stdout.write_all(b"\x1b[?1049h")?;
    stdout.flush()?;

    if info.exited {
        // Show the final screen, then leave.
        if let Ok(Some(first)) = tokio::time::timeout(std::time::Duration::from_secs(2), output.recv()).await {
            write_output(&mut stdout, &first)?;
        }
        return Ok(Outcome::Exited(session.exit_code));
    }

    let mut stdin = tokio::io::stdin();
    let mut buf = vec![0u8; 8192];
    let mut winch = signal(SignalKind::window_change())?;
    let outcome = loop {
        tokio::select! {
            data = output.recv() => match data {
                Some(data) => write_output(&mut stdout, &data)?,
                None => break Outcome::Detached,
            },
            n = stdin.read(&mut buf) => {
                let n = n?;
                if n == 0 {
                    break Outcome::Detached;
                }
                let input = &buf[..n];
                if let Some(pos) = input.iter().position(|&b| b == DETACH_KEY) {
                    if pos > 0 {
                        client.write_terminal(tid, input[..pos].to_vec()).await?;
                    }
                    break Outcome::Detached;
                }
                client.write_terminal(tid, input.to_vec()).await?;
            }
            _ = winch.recv() => {
                if let Ok((cols, rows)) = crossterm::terminal::size() {
                    let _: Value = client
                        .call(methods::TERMINAL_RESIZE, TerminalResizeParams { terminal_id: tid, cols, rows })
                        .await?;
                }
            }
            event = events.recv() => match event {
                Some(e) => {
                    if let Ok(s) = serde_json::from_value::<Session>(e.data)
                        && s.id == session.id
                        && s.status == SessionStatus::Exited
                    {
                        // Let the last output arrive.
                        while let Ok(Some(data)) =
                            tokio::time::timeout(std::time::Duration::from_millis(200), output.recv()).await
                        {
                            write_output(&mut stdout, &data)?;
                        }
                        break Outcome::Exited(s.exit_code);
                    }
                }
                None => break Outcome::Detached,
            },
        }
    };
    let _ = client.detach_terminal(tid).await;
    Ok(outcome)
}

fn write_output(out: &mut std::io::Stdout, data: &[u8]) -> std::io::Result<()> {
    match data.strip_prefix(SNAPSHOT_RESET) {
        Some(rest) => {
            out.write_all(CLEAR)?;
            out.write_all(rest)?;
        }
        None => out.write_all(data)?,
    }
    out.flush()
}
