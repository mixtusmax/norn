//! The environment agents run with (design 6.4).
//!
//! A daemon started from a desktop launcher lacks what the user's shell
//! profile adds (PATH entries for nvm, cargo, ~/.local/bin, ...). So once per
//! daemon run we ask the user's login shell for its environment.
//!
//! The shell starts from a clean environment holding only desktop-session
//! basics ([`SEED`]), not whatever the daemon inherited: when Norn is started
//! from inside another tool (an IDE, an agent), that tool's session markers
//! and tokens must not leak into the agents Norn runs.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BEGIN: &str = "__NORN_ENV_BEGIN__";
const END: &str = "__NORN_ENV_END__";
const TIMEOUT: Duration = Duration::from_secs(5);

/// Inherited variables the login shell starts from (exact names).
const SEED: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TZ",
    "TMPDIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "SSH_AUTH_SOCK",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
];
/// Inherited variables the login shell starts from (prefixes).
const SEED_PREFIXES: &[&str] = &["LC_", "XDG_"];
/// PATH the login shell starts from; its profile extends it.
const SEED_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Never passed on to agents: shell bookkeeping, and markers that make a CLI
/// think it runs nested inside another agent, terminal multiplexer or IDE.
const DROP: &[&str] = &[
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "CLAUDECODE",
    "CLAUDE_PID",
    "TMUX",
    "TMUX_PANE",
    "STY",
];
const DROP_PREFIXES: &[&str] = &[
    "NORN_",
    "CLAUDE_CODE_SESSION",
    "CLAUDE_CODE_CHILD",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_MESSAGING",
    "CLAUDE_CODE_SSE",
    "CLAUDE_AGENT_SDK",
    "CODEX_SANDBOX",
    "ORCA_",
];

fn dropped(key: &str) -> bool {
    DROP.contains(&key) || DROP_PREFIXES.iter().any(|p| key.starts_with(p))
}

/// The clean starting environment, from what this process inherited.
fn seed() -> BTreeMap<String, String> {
    let mut vars: BTreeMap<String, String> = std::env::vars()
        .filter(|(k, _)| SEED.contains(&k.as_str()) || SEED_PREFIXES.iter().any(|p| k.starts_with(p)))
        .collect();
    vars.insert("PATH".to_owned(), SEED_PATH.to_owned());
    vars
}

#[derive(Debug, Clone)]
pub struct BaseEnv {
    pub vars: BTreeMap<String, String>,
    /// The user's shell, used for shell sessions and `command` runs.
    pub shell: PathBuf,
}

impl BaseEnv {
    pub fn capture() -> Self {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.exists())
            .unwrap_or_else(|| PathBuf::from("/bin/sh"));
        let started = Instant::now();
        let (mut vars, from_login_shell) = match from_login_shell(&shell) {
            Some(v) => (v, true),
            // Fallback: the seed plus our own PATH, so agents are still found.
            None => {
                let mut v = seed();
                if let Ok(path) = std::env::var("PATH") {
                    v.insert("PATH".to_owned(), path);
                }
                (v, false)
            }
        };
        vars.retain(|k, _| !dropped(k));
        tracing::info!(
            shell = %shell.display(),
            from_login_shell,
            vars = vars.len(),
            ms = started.elapsed().as_millis() as u64,
            "captured agent environment"
        );
        Self { vars, shell }
    }

    /// Finds an executable on this environment's PATH.
    pub fn which(&self, name: &str) -> Option<PathBuf> {
        if name.contains('/') {
            let p = PathBuf::from(name);
            return is_executable(&p).then_some(p);
        }
        let path = self.vars.get("PATH")?;
        std::env::split_paths(path)
            .map(|d| d.join(name))
            .find(|p| is_executable(p))
    }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn from_login_shell(shell: &Path) -> Option<BTreeMap<String, String>> {
    let script = format!("printf '\\n{BEGIN}\\n'; env -0; printf '\\n{END}\\n'");
    // -i so rc files that only run interactively (nvm, pyenv, ...) are loaded.
    let mut child = Command::new(shell)
        .env_clear()
        .envs(seed())
        .args(["-l", "-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                tracing::warn!(shell = %shell.display(), "login shell did not answer in time; using daemon environment");
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    parse(&reader.join().ok()?)
}

/// Extracts `env -0` output between the markers; rc files may print noise
/// around it.
fn parse(out: &[u8]) -> Option<BTreeMap<String, String>> {
    let text = String::from_utf8_lossy(out);
    let start = text.find(&format!("{BEGIN}\n"))? + BEGIN.len() + 1;
    let end = text[start..].rfind(&format!("\n{END}"))? + start;
    let vars: BTreeMap<_, _> = text[start..end]
        .split('\0')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, _)| !k.is_empty() && !k.contains('\n'))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    vars.contains_key("PATH").then_some(vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_between_markers_ignoring_noise() {
        let out = format!("motd banner\n\n{BEGIN}\nPATH=/a:/b\0HOME=/h\0MULTI=x\ny\0\n{END}\nbye\n");
        let vars = parse(out.as_bytes()).unwrap();
        assert_eq!(vars["PATH"], "/a:/b");
        assert_eq!(vars["HOME"], "/h");
        assert_eq!(vars["MULTI"], "x\ny");
        assert!(parse(b"no markers").is_none());
    }

    #[test]
    fn drops_foreign_session_markers() {
        for k in [
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "ORCA_PAIRING_CODE",
            "NORN_SESSION_ID",
        ] {
            assert!(dropped(k), "{k}");
        }
        for k in ["PATH", "CLAUDE_CODE_USE_BEDROCK", "ANTHROPIC_BASE_URL", "HOME"] {
            assert!(!dropped(k), "{k}");
        }
        assert!(!seed().contains_key("CLAUDE_CODE_SESSION_ID"));
    }

    #[test]
    fn captures_from_this_machine() {
        let env = BaseEnv::capture();
        assert!(env.vars.contains_key("PATH"));
        assert!(env.which("sh").is_some());
        assert!(!env.vars.contains_key("CLAUDECODE"));
    }
}
