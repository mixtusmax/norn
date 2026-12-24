//! Terminals: a PTY per process, a headless VT screen per terminal (design
//! D7), and fan-out of output to attached clients.
//!
//! Threads per terminal: one blocking reader (PTY -> screen -> clients) and
//! one waiter (child exit). Client queues are bounded; a client that falls
//! behind is marked for resync and gets a fresh snapshot instead of the bytes
//! it missed, so a slow client never slows the PTY.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use bytes::Bytes;
use norn_protocol::Frame;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc;

/// Lines of scrollback kept per terminal.
const SCROLLBACK: usize = 10_000;
const READ_CHUNK: usize = 64 * 1024;

pub struct SpawnSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Complete environment of the child (nothing is inherited).
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermEvent {
    Exited { terminal_id: u64, code: Option<i32> },
}

pub struct TerminalManager {
    next_id: AtomicU64,
    terminals: Mutex<HashMap<u64, Arc<Terminal>>>,
    events: mpsc::UnboundedSender<TermEvent>,
}

impl TerminalManager {
    pub fn new(events: mpsc::UnboundedSender<TermEvent>) -> Self {
        Self {
            next_id: AtomicU64::new(1),
            terminals: Mutex::default(),
            events,
        }
    }

    fn map(&self) -> MutexGuard<'_, HashMap<u64, Arc<Terminal>>> {
        self.terminals.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn spawn(&self, spec: SpawnSpec) -> anyhow::Result<Arc<Terminal>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let size = pty_size(spec.cols, spec.rows);
        let pair = native_pty_system().openpty(size)?;

        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        cmd.env_clear();
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd)?;
        // Drop our copy of the slave so the reader sees EOF when the child exits.
        drop(pair.slave);

        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let (rows, cols) = (nz(size.rows), nz(size.cols));
        let terminal = Arc::new(Terminal {
            id,
            pid: child.process_id(),
            state: Mutex::new(State {
                parser: vt100::Parser::new(rows, cols, SCROLLBACK),
                subs: Vec::new(),
                exit: None,
                last_output: Instant::now(),
            }),
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            killer: Mutex::new(child.clone_killer()),
        });

        let t = terminal.clone();
        std::thread::Builder::new()
            .name(format!("term-{id}-read"))
            .spawn(move || t.read_loop(reader))?;

        let t = terminal.clone();
        let events = self.events.clone();
        std::thread::Builder::new()
            .name(format!("term-{id}-wait"))
            .spawn(move || {
                let code = child.wait().ok().map(|s| s.exit_code() as i32);
                t.lock().exit = Some(code);
                let _ = events.send(TermEvent::Exited { terminal_id: id, code });
            })?;

        self.map().insert(id, terminal.clone());
        tracing::info!(terminal = id, pid = ?terminal.pid, program = %spec.program.display(), "terminal started");
        Ok(terminal)
    }

    pub fn get(&self, id: u64) -> Option<Arc<Terminal>> {
        self.map().get(&id).cloned()
    }

    /// Kills the process if it still runs and forgets the terminal.
    pub fn remove(&self, id: u64) {
        if let Some(t) = self.map().remove(&id) {
            t.kill();
        }
    }

    /// Drops every subscription of a disconnected client.
    pub fn detach_connection(&self, conn: u64) {
        let terminals: Vec<_> = self.map().values().cloned().collect();
        for t in terminals {
            t.detach(conn);
        }
    }

    /// Hangs up every running process (daemon shutdown).
    pub fn kill_all(&self) {
        for t in self.map().values() {
            t.kill();
        }
    }
}

pub struct Terminal {
    pub id: u64,
    pub pid: Option<u32>,
    state: Mutex<State>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

struct State {
    parser: vt100::Parser,
    subs: Vec<Subscriber>,
    /// `Some(code)` once the process exited (`code` is `None` if unknown).
    exit: Option<Option<i32>>,
    last_output: Instant,
}

struct Subscriber {
    conn: u64,
    out: mpsc::Sender<Frame>,
    /// Missed output; send a full snapshot next.
    resync: bool,
}

pub struct AttachInfo {
    pub cols: u16,
    pub rows: u16,
    pub exited: bool,
}

impl Terminal {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read_loop(self: Arc<Self>, mut reader: Box<dyn Read + Send>) {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                // EIO once the child side closes.
                Err(_) => break,
            };
            let chunk = Bytes::copy_from_slice(&buf[..n]);
            let mut state = self.lock();
            state.parser.process(&chunk);
            state.last_output = Instant::now();
            let State { parser, subs, .. } = &mut *state;
            subs.retain_mut(|sub| deliver(self.id, parser, sub, &chunk));
        }
        tracing::debug!(terminal = self.id, "terminal output closed");
    }

    /// Subscribes `conn`, resizing the terminal to the client's size first.
    /// Queues a snapshot of the screen; live output follows with no gap.
    pub fn attach(&self, conn: u64, out: mpsc::Sender<Frame>, cols: u16, rows: u16) -> AttachInfo {
        if self.lock().exit.is_none() {
            self.resize(cols, rows);
        }
        let mut state = self.lock();
        state.subs.retain(|s| s.conn != conn);
        let mut sub = Subscriber {
            conn,
            out,
            resync: true,
        };
        let State { parser, .. } = &mut *state;
        let alive = deliver(self.id, parser, &mut sub, &[]);
        if alive {
            state.subs.push(sub);
        }
        let (r, c) = state.parser.screen().size();
        AttachInfo {
            cols: c.get(),
            rows: r.get(),
            exited: state.exit.is_some(),
        }
    }

    pub fn detach(&self, conn: u64) {
        self.lock().subs.retain(|s| s.conn != conn);
    }

    pub fn write(&self, data: &[u8]) -> std::io::Result<()> {
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(data)?;
        w.flush()
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let size = pty_size(cols, rows);
        let mut state = self.lock();
        let (cur_rows, cur_cols) = state.parser.screen().size();
        if cur_rows.get() == size.rows && cur_cols.get() == size.cols {
            return;
        }
        state.parser.set_size(nz(size.rows), nz(size.cols));
        drop(state);
        if let Err(e) = self.master.lock().unwrap_or_else(|e| e.into_inner()).resize(size) {
            tracing::debug!(terminal = self.id, error = %e, "resize failed");
        }
    }

    /// Hangs up the process (SIGHUP to its session).
    pub fn kill(&self) {
        if self.lock().exit.is_none() {
            let _ = self.killer.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }

    pub fn exited(&self) -> bool {
        self.lock().exit.is_some()
    }

    /// True if the program inside this terminal has enabled bracketed paste mode.
    pub fn bracketed_paste(&self) -> bool {
        self.lock().parser.screen().bracketed_paste()
    }

    pub fn idle_for(&self) -> std::time::Duration {
        self.lock().last_output.elapsed()
    }

    /// Plain text of the visible screen.
    #[cfg(test)]
    pub fn screen_text(&self) -> String {
        self.lock().parser.screen().contents()
    }
}

/// Sends `chunk` (or a snapshot if the subscriber needs one). Returns false
/// when the client is gone.
fn deliver(id: u64, parser: &mut vt100::Parser, sub: &mut Subscriber, chunk: &[u8]) -> bool {
    let frame = if sub.resync {
        Frame::Terminal {
            terminal_id: id,
            data: snapshot(parser).into(),
        }
    } else if chunk.is_empty() {
        return true;
    } else {
        Frame::Terminal {
            terminal_id: id,
            data: Bytes::copy_from_slice(chunk),
        }
    };
    match sub.out.try_send(frame) {
        Ok(()) => {
            sub.resync = false;
            true
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            sub.resync = true;
            true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

/// Bytes that rebuild the terminal from scratch in a fresh emulator of the
/// same size: scrollback, screen, cursor and input modes.
pub fn snapshot(parser: &mut vt100::Parser) -> Vec<u8> {
    // Full reset, then clear any scrollback the client had.
    let mut out = String::from("\x1bc\x1b[3J");
    let screen = parser.screen_mut();
    let (rows, cols) = screen.size();
    let rows = rows.get() as usize;
    if screen.alternate_screen() {
        out.push_str("\x1b[?1049h");
    } else {
        // Scrollback, oldest first. With scroll offset k the top k visible
        // rows are the newest k scrollback rows.
        screen.set_scrollback(usize::MAX);
        let total = screen.scrollback();
        let mut k = total;
        while k > 0 {
            screen.set_scrollback(k);
            let n = rows.min(k);
            for row in screen.rows_formatted(0, cols.get()).take(n) {
                out.push_str(&row);
                out.push_str("\x1b[m\r\n");
            }
            k -= n;
        }
        screen.set_scrollback(0);
        if total > 0 {
            // History rows still on screen: the last min(total, rows - 1)
            // (the cursor sits on a blank row below them). From the bottom
            // row, each line feed scrolls one of them into scrollback.
            out.push_str(&format!("\x1b[{rows};1H"));
            out.push_str(&"\n".repeat(total.min(rows - 1)));
        }
    }
    out.push_str(&screen.contents_formatted());
    out.push_str(&screen.input_mode_formatted());
    out.into_bytes()
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(2, 1000),
        cols: cols.clamp(10, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn parser(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK)
    }

    #[test]
    fn snapshot_rebuilds_screen_and_scrollback() {
        let mut src = parser(5, 20);
        for i in 0..12 {
            src.process(format!("\x1b[1;3{}mline {i}\x1b[m\r\n", i % 7).as_bytes());
        }
        src.process(b"prompt> ab\x1b[2D");
        let snap = snapshot(&mut src);

        let mut dst = parser(5, 20);
        dst.process(b"garbage that the reset must remove");
        dst.process(&snap);
        assert_eq!(dst.screen().contents(), src.screen().contents());
        assert_eq!(dst.screen().cursor_position(), src.screen().cursor_position());
        assert_eq!(
            dst.screen().cell(4, 0).unwrap().fgcolor(),
            src.screen().cell(4, 0).unwrap().fgcolor()
        );

        // History survives too.
        src.screen_mut().set_scrollback(usize::MAX);
        dst.screen_mut().set_scrollback(usize::MAX);
        assert_eq!(dst.screen().scrollback(), src.screen().scrollback());
        assert_eq!(dst.screen().contents(), src.screen().contents());
    }

    #[test]
    fn snapshot_with_short_history() {
        for lines in [1, 3, 4, 5, 6] {
            let mut src = parser(5, 20);
            for i in 0..lines {
                src.process(format!("l{i}\r\n").as_bytes());
            }
            src.process(b"$ ");
            let mut dst = parser(5, 20);
            dst.process(&snapshot(&mut src));
            assert_eq!(dst.screen().contents(), src.screen().contents(), "{lines} lines");
            src.screen_mut().set_scrollback(usize::MAX);
            dst.screen_mut().set_scrollback(usize::MAX);
            assert_eq!(dst.screen().scrollback(), src.screen().scrollback(), "{lines} lines");
            assert_eq!(dst.screen().contents(), src.screen().contents(), "{lines} lines");
        }
    }

    #[test]
    fn snapshot_keeps_alternate_screen_and_modes() {
        let mut src = parser(4, 20);
        src.process(b"shell history\r\n\x1b[?1049h\x1b[?1h\x1b[?2004h\x1b[2;3Hfull-screen app");
        let mut dst = parser(4, 20);
        dst.process(&snapshot(&mut src));
        assert!(dst.screen().alternate_screen());
        assert!(dst.screen().application_cursor());
        assert!(dst.screen().bracketed_paste());
        assert_eq!(dst.screen().contents(), src.screen().contents());
    }

    fn wait_for(t: &Terminal, needle: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if t.screen_text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[tokio::test]
    async fn runs_a_process_and_streams_to_clients() {
        let (tx, mut events) = mpsc::unbounded_channel();
        let mgr = TerminalManager::new(tx);
        let env = vec![
            ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
            ("TERM".into(), "xterm-256color".into()),
        ];
        let t = mgr
            .spawn(SpawnSpec {
                program: "/bin/sh".into(),
                args: vec![],
                cwd: std::env::temp_dir(),
                env,
                cols: 80,
                rows: 24,
            })
            .unwrap();

        let (out_tx, mut out_rx) = mpsc::channel(64);
        let info = t.attach(7, out_tx, 100, 30);
        assert_eq!((info.cols, info.rows, info.exited), (100, 30, false));
        // First frame is the snapshot.
        assert!(matches!(out_rx.recv().await, Some(Frame::Terminal { terminal_id, .. }) if terminal_id == t.id));

        t.write(b"echo norn-$((40+2))\r").unwrap();
        assert!(wait_for(&t, "norn-42"), "screen: {}", t.screen_text());
        let mut seen = Vec::new();
        while let Ok(Some(Frame::Terminal { data, .. })) =
            tokio::time::timeout(Duration::from_millis(500), out_rx.recv()).await
        {
            seen.extend_from_slice(&data);
        }
        assert!(String::from_utf8_lossy(&seen).contains("norn-42"));

        t.write(b"exit 3\r").unwrap();
        let ev = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ev,
            TermEvent::Exited {
                terminal_id: t.id,
                code: Some(3)
            }
        );
        assert!(t.exited());
    }

    #[tokio::test]
    async fn slow_client_gets_a_snapshot_instead_of_blocking() {
        let (tx, _events) = mpsc::unbounded_channel();
        let mgr = TerminalManager::new(tx);
        let t = mgr
            .spawn(SpawnSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "i=0; while [ $i -lt 3000 ]; do echo line-$i; i=$((i+1)); done; echo done-marker; sleep 5".into(),
                ],
                cwd: std::env::temp_dir(),
                env: vec![("PATH".into(), "/usr/bin:/bin".into())],
                cols: 80,
                rows: 24,
            })
            .unwrap();
        // A queue of 1 that nobody reads while output floods in.
        let (out_tx, mut out_rx) = mpsc::channel(1);
        t.attach(1, out_tx, 80, 24);
        assert!(wait_for(&t, "done-marker"));
        // Drain: the stale frame, then the next delivery must be a snapshot
        // (starts with a full reset) carrying the final screen.
        let _ = out_rx.recv().await;
        t.write(b"x").unwrap(); // any output triggers delivery
        let mut last = Vec::new();
        while let Ok(Some(Frame::Terminal { data, .. })) =
            tokio::time::timeout(Duration::from_millis(300), out_rx.recv()).await
        {
            last = data.to_vec();
        }
        let text = String::from_utf8_lossy(&last);
        assert!(text.starts_with("\x1bc") && text.contains("done-marker"), "{text:.200}");
        mgr.remove(t.id);
    }
}
