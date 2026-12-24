//! Debounced workspace filesystem watcher (design 8.2): uses `notify` to watch
//! active workspaces and emits `git.status` events after 300ms of quiet.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

const DEBOUNCE: Duration = Duration::from_millis(300);

pub struct WorkspaceWatcher {
    inner: Mutex<WatcherInner>,
}

struct WatcherInner {
    watcher: Option<RecommendedWatcher>,
    /// `workspace_id -> canonical/raw path` currently watched.
    watched: HashMap<String, PathBuf>,
    /// Shared map for the notify callback to map event paths back to workspace IDs.
    roots: Arc<Mutex<Vec<(String, PathBuf)>>>,
}

impl WorkspaceWatcher {
    pub fn start() -> (Self, mpsc::UnboundedReceiver<String>) {
        let roots: Arc<Mutex<Vec<(String, PathBuf)>>> = Arc::new(Mutex::new(Vec::new()));
        let (raw_tx, raw_rx) = mpsc::unbounded_channel::<String>();
        let (out_tx, out_rx) = mpsc::unbounded_channel::<String>();

        let cb_roots = roots.clone();
        let watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                let Ok(ev) = res else { return };
                if ev.paths.is_empty() {
                    return;
                }
                let list = cb_roots.lock().unwrap_or_else(|e| e.into_inner());
                let mut matched = HashSet::new();
                for path in &ev.paths {
                    if should_ignore(path) {
                        continue;
                    }
                    for (ws_id, root) in list.iter() {
                        if path.starts_with(root) {
                            matched.insert(ws_id.clone());
                        }
                    }
                }
                for ws_id in matched {
                    let _ = raw_tx.send(ws_id);
                }
            },
            Config::default(),
        )
        .map_err(|e| tracing::warn!(error = %e, "could not start filesystem watcher"))
        .ok();

        tokio::spawn(debounce_loop(raw_rx, out_tx));

        (
            Self {
                inner: Mutex::new(WatcherInner {
                    watcher,
                    watched: HashMap::new(),
                    roots,
                }),
            },
            out_rx,
        )
    }

    /// Synchronizes watched paths with the active workspace list.
    pub fn sync(&self, workspaces: &[(String, PathBuf)]) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let desired: HashMap<String, PathBuf> = workspaces
            .iter()
            .filter(|(_, p)| p.is_dir())
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();

        // Unwatch removed/archived workspaces.
        let to_remove: Vec<(String, PathBuf)> = inner
            .watched
            .iter()
            .filter(|(id, _)| !desired.contains_key(*id))
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        for (id, path) in to_remove {
            inner.watched.remove(&id);
            if let Some(w) = inner.watcher.as_mut() {
                let _ = w.unwatch(&path);
            }
        }

        // Watch newly added workspaces.
        for (id, path) in desired {
            if inner.watched.contains_key(&id) {
                continue;
            }
            if let Some(w) = inner.watcher.as_mut()
                && let Err(e) = w.watch(&path, RecursiveMode::Recursive)
            {
                tracing::debug!(path = %path.display(), error = %e, "could not watch workspace");
                continue;
            }
            inner.watched.insert(id, path);
        }

        let mut list = inner.roots.lock().unwrap_or_else(|e| e.into_inner());
        *list = inner.watched.iter().map(|(id, p)| (id.clone(), p.clone())).collect();
    }
}

async fn debounce_loop(mut rx: mpsc::UnboundedReceiver<String>, out: mpsc::UnboundedSender<String>) {
    let mut pending: HashMap<String, Instant> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(ws_id) => {
                    pending.insert(ws_id, Instant::now() + DEBOUNCE);
                }
                None => break,
            },
            _ = tick.tick() => {
                if pending.is_empty() {
                    continue;
                }
                let now = Instant::now();
                let ready: Vec<String> = pending
                    .iter()
                    .filter(|(_, due)| **due <= now)
                    .map(|(id, _)| id.clone())
                    .collect();
                for ws_id in ready {
                    pending.remove(&ws_id);
                    if out.send(ws_id).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

fn should_ignore(path: &Path) -> bool {
    let mut saw_git = false;
    for comp in path.components() {
        let Component::Normal(s) = comp else { continue };
        let Some(name) = s.to_str() else { continue };
        if saw_git {
            // Allow `.git/HEAD`, `.git/index`, `.git/refs` so commits/checkouts fire;
            // ignore high-churn object/lock files.
            return matches!(name, "objects" | "logs" | "COMMIT_EDITMSG") || name.ends_with(".lock");
        }
        if name == ".git" {
            saw_git = true;
            continue;
        }
        if matches!(
            name,
            "target" | "node_modules" | ".next" | "dist" | "__pycache__" | ".venv"
        ) {
            return true;
        }
    }
    false
}
