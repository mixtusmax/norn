//! Where Norn keeps its files. Shared so every client finds the same socket.
//!
//! Set `NORN_HOME` to put everything under one directory (tests, dev runs,
//! a second isolated instance).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NornPaths {
    /// Database, token, persistent state.
    pub data_dir: PathBuf,
    /// Socket and lock file.
    pub runtime_dir: PathBuf,
    pub log_dir: PathBuf,
}

impl NornPaths {
    pub fn resolve() -> Self {
        if let Some(home) = std::env::var_os("NORN_HOME").filter(|v| !v.is_empty()) {
            return Self::under(Path::new(&home));
        }
        Self::platform_default()
    }

    /// Everything under one root directory.
    pub fn under(root: &Path) -> Self {
        Self {
            data_dir: root.join("data"),
            runtime_dir: root.join("run"),
            log_dir: root.join("logs"),
        }
    }

    #[cfg(target_os = "macos")]
    fn platform_default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let data_dir = home.join("Library/Application Support/Norn");
        Self {
            runtime_dir: data_dir.join("run"),
            log_dir: home.join("Library/Logs/Norn"),
            data_dir,
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn platform_default() -> Self {
        let data_dir = dirs::data_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("norn-data"))
            .join("norn");
        let runtime_dir = dirs::runtime_dir()
            .map(|d| d.join("norn"))
            .unwrap_or_else(|| data_dir.join("run"));
        let log_dir = dirs::state_dir()
            .map(|d| d.join("norn").join("logs"))
            .unwrap_or_else(|| data_dir.join("logs"));
        Self {
            data_dir,
            runtime_dir,
            log_dir,
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime_dir.join("nornd.sock")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.runtime_dir.join("nornd.lock")
    }
    pub fn token_file(&self) -> PathBuf {
        self.data_dir.join("nornd.token")
    }
    pub fn database(&self) -> PathBuf {
        self.data_dir.join("norn.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_root_layout() {
        let p = NornPaths::under(Path::new("/x"));
        assert_eq!(p.socket(), Path::new("/x/run/nornd.sock"));
        assert_eq!(p.token_file(), Path::new("/x/data/nornd.token"));
        assert_eq!(p.database(), Path::new("/x/data/norn.db"));
    }
}
