//! Resolving what the user names on the command line: an id, the last few
//! characters of an id, a name, or a path; with defaults from the current
//! directory.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use norn_protocol::model::{Project, Session, Workspace};

/// Short form of an id shown in listings (ULIDs share their time prefix, so
/// the random tail is what tells them apart).
pub fn short(id: &str) -> String {
    id[id.len().saturating_sub(6)..].to_lowercase()
}

fn id_matches(id: &str, query: &str) -> bool {
    let q = query.to_uppercase();
    id == q || (q.len() >= 4 && id.ends_with(&q))
}

fn unique<'a, T>(items: Vec<&'a T>, what: &str, query: &str) -> Result<&'a T> {
    match items.len() {
        1 => Ok(items[0]),
        0 => bail!("no {what} matches {query:?} (see `norn ls`)"),
        n => bail!("{n} {what}s match {query:?}; use its id from `norn ls`"),
    }
}

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_owned())
}

fn cwd() -> PathBuf {
    std::env::current_dir().map(|d| canon(&d)).unwrap_or_default()
}

pub fn project<'a>(projects: &'a [Project], query: &str) -> Result<&'a Project> {
    let path = canon(Path::new(query));
    let hits = projects
        .iter()
        .filter(|p| id_matches(&p.id, query) || p.name == query || Path::new(&p.root_path) == path)
        .collect();
    unique(hits, "project", query)
}

/// The workspace whose directory contains `dir` (deepest match).
pub fn workspace_at<'a>(workspaces: &'a [Workspace], dir: &Path) -> Option<&'a Workspace> {
    workspaces
        .iter()
        .filter(|w| dir.starts_with(&w.path))
        .max_by_key(|w| w.path.len())
}

/// Named workspace, or the one containing the current directory.
pub fn workspace<'a>(workspaces: &'a [Workspace], query: Option<&str>) -> Result<&'a Workspace> {
    match query {
        Some(q) => {
            let path = canon(Path::new(q));
            let hits = workspaces
                .iter()
                .filter(|w| id_matches(&w.id, q) || w.name == q || Path::new(&w.path) == path)
                .collect();
            unique(hits, "workspace", q)
        }
        None => workspace_at(workspaces, &cwd()).ok_or_else(|| {
            anyhow::anyhow!(
                "the current directory is not in a Norn workspace; add it with `norn project add .` or pass --in"
            )
        }),
    }
}

pub fn session<'a>(sessions: &'a [Session], query: &str) -> Result<&'a Session> {
    let hits = sessions
        .iter()
        .filter(|s| id_matches(&s.id, query) || s.title == query)
        .collect();
    unique(hits, "session", query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_suffix_matching() {
        let id = "01JABCDEFGHJKMNPQRSTVWXYZ0";
        assert!(id_matches(id, id));
        assert!(id_matches(id, "xyz0"));
        assert!(!id_matches(id, "z0"), "too short to be safe");
        assert_eq!(short(id), "vwxyz0");
    }
}
