//! The status file the server writes under ~/.local/state/hearth/status.json.
//!
//! It is the one shared source of truth between the Rust binary and the
//! Omarchy bar widget: the server writes it on start and on stop, and the
//! widget follows it with a file watcher (no polling).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SERVICE_NAME: &str = "hearth";
pub const DEFAULT_BIND: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 47800;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub service: String,
    pub state: RunState,
    pub pid: Option<u32>,
    pub port: u16,
    pub url: String,
    pub version: String,
    pub started_at: Option<u64>,
    pub updated_at: u64,
}

/// Port from HEARTH_PORT when it is set to a number, so a unit's Environment=
/// line or a one-off `HEARTH_PORT=0 hearth serve` is honoured everywhere.
pub fn env_port() -> Option<u16> {
    std::env::var("HEARTH_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_string())
}

pub fn state_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join(SERVICE_NAME));
    }
    Ok(home_dir()?.join(".local/state").join(SERVICE_NAME))
}

pub fn status_path() -> Result<PathBuf, String> {
    Ok(state_dir()?.join("status.json"))
}

/// The address a person can click, even when the server listens on every interface.
/// IPv6 literals are bracketed so the URL and the probe address stay parseable.
pub fn url_for(bind: &str, port: u16) -> String {
    let host = match bind {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" | "[::]" => "[::1]".to_string(),
        other if other.contains(':') && !other.starts_with('[') => format!("[{other}]"),
        other => other.to_string(),
    };
    format!("http://{host}:{port}")
}

impl Status {
    pub fn running(bind: &str, port: u16, pid: u32, started_at: u64) -> Status {
        Status {
            service: SERVICE_NAME.to_string(),
            state: RunState::Running,
            pid: Some(pid),
            port,
            url: url_for(bind, port),
            version: VERSION.to_string(),
            started_at: Some(started_at),
            updated_at: started_at,
        }
    }

    pub fn stopped(port: u16) -> Status {
        Status {
            service: SERVICE_NAME.to_string(),
            state: RunState::Stopped,
            pid: None,
            port,
            url: url_for(DEFAULT_BIND, port),
            version: VERSION.to_string(),
            started_at: None,
            updated_at: now_secs(),
        }
    }
}

/// Writes the status file in one piece: temp file in the same directory, then rename.
pub fn write_atomic(path: &Path, status: &Status) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut json = serde_json::to_string_pretty(status).map_err(|e| e.to_string())?;
    json.push('\n');
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp, json).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot replace {}: {e}", path.display()));
    }
    Ok(())
}

pub fn read(path: &Path) -> Option<Status> {
    let raw = fs::read_to_string(path).ok()?;
    let status: Status = serde_json::from_str(&raw).ok()?;
    if status.service == SERVICE_NAME {
        Some(status)
    } else {
        None
    }
}

/// Records that the server is down. Keeps the last address for the widget, and
/// does nothing when the file already says stopped, so repeated stops (the
/// server's own shutdown handler and the unit's ExecStopPost) cause one write.
///
/// A caller that knows which process it is (the server itself, passing its
/// own pid) only flips a file that still names it; a caller that does not (the
/// unit's ExecStopPost, or `hearth mark-stopped`) only flips a file whose pid
/// is gone. Either way a live, newer server's record is never overwritten.
pub fn mark_stopped(path: &Path, caller_pid: Option<u32>) -> Result<(), String> {
    let next = match read(path) {
        Some(current) if current.state == RunState::Running => {
            let owns_it = match caller_pid {
                Some(pid) => current.pid == Some(pid),
                None => !current.pid.map(is_pid_alive).unwrap_or(false),
            };
            if !owns_it {
                return Ok(());
            }
            let mut next = current;
            next.state = RunState::Stopped;
            next.pid = None;
            next.started_at = None;
            next.version = VERSION.to_string();
            next.updated_at = now_secs();
            next
        }
        Some(_) => return Ok(()),
        None => Status::stopped(env_port().unwrap_or(DEFAULT_PORT)),
    };
    write_atomic(path, &next)
}

pub fn write_running(path: &Path, bind: &str, port: u16) -> Result<Status, String> {
    let status = Status::running(bind, port, std::process::id(), now_secs());
    write_atomic(path, &status)?;
    Ok(status)
}

/// Whether the process the status file names is still there.
pub fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        true
    }
}

/// A status file left behind by a crash still says running; the pid tells the truth.
pub fn reconcile(mut status: Status) -> Status {
    if status.state == RunState::Running && !status.pid.map(is_pid_alive).unwrap_or(false) {
        status.state = RunState::Stopped;
        status.pid = None;
        status.started_at = None;
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hearth-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("status.json")
    }

    #[test]
    fn url_for_shows_loopback_for_wildcard_binds() {
        assert_eq!(url_for("127.0.0.1", 47800), "http://127.0.0.1:47800");
        assert_eq!(url_for("0.0.0.0", 47800), "http://127.0.0.1:47800");
        assert_eq!(url_for("::", 47800), "http://[::1]:47800");
        assert_eq!(url_for("::1", 47800), "http://[::1]:47800");
        assert_eq!(url_for("[::1]", 47800), "http://[::1]:47800");
        assert_eq!(url_for("100.64.0.5", 9000), "http://100.64.0.5:9000");
    }

    #[test]
    fn running_status_round_trips_through_the_file() {
        let path = temp_path("roundtrip");
        let status = Status::running("127.0.0.1", 47801, 4242, 1000);
        write_atomic(&path, &status).unwrap();
        assert_eq!(read(&path), Some(status));
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"state\": \"running\""));
        assert!(raw.contains("\"startedAt\": 1000"));
    }

    #[test]
    fn mark_stopped_keeps_the_address_and_clears_the_pid() {
        let path = temp_path("markstopped");
        write_atomic(&path, &Status::running("127.0.0.1", 47802, 4242, 1000)).unwrap();
        // The server that wrote the file (pid 4242) shuts down.
        mark_stopped(&path, Some(4242)).unwrap();
        let stopped = read(&path).unwrap();
        assert_eq!(stopped.state, RunState::Stopped);
        assert_eq!(stopped.pid, None);
        assert_eq!(stopped.started_at, None);
        assert_eq!(stopped.url, "http://127.0.0.1:47802");
        // Second call leaves the file alone.
        let before = fs::read_to_string(&path).unwrap();
        mark_stopped(&path, Some(4242)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn mark_stopped_never_overwrites_a_newer_server() {
        let path = temp_path("newer");
        let mine = std::process::id();
        write_atomic(&path, &Status::running("127.0.0.1", 47800, mine, 1000)).unwrap();
        // Another process (no pid) must leave a live server's record alone.
        mark_stopped(&path, None).unwrap();
        assert_eq!(read(&path).unwrap().state, RunState::Running);
        // An older server shutting down must leave a newer one's record alone.
        mark_stopped(&path, Some(mine.wrapping_add(1))).unwrap();
        assert_eq!(read(&path).unwrap().state, RunState::Running);
    }

    #[test]
    fn mark_stopped_without_a_pid_flips_a_record_whose_process_is_gone() {
        let path = temp_path("deadpid");
        write_atomic(&path, &Status::running("127.0.0.1", 47800, 0, 1000)).unwrap();
        mark_stopped(&path, None).unwrap();
        assert_eq!(read(&path).unwrap().state, RunState::Stopped);
    }

    #[test]
    fn mark_stopped_creates_the_file_when_missing() {
        let path = temp_path("missing");
        mark_stopped(&path, None).unwrap();
        let stopped = read(&path).unwrap();
        assert_eq!(stopped.state, RunState::Stopped);
        assert!(stopped.port == DEFAULT_PORT || stopped.port == env_port().unwrap_or(DEFAULT_PORT));
    }

    #[test]
    fn reconcile_treats_a_dead_pid_as_stopped() {
        let alive = Status::running("127.0.0.1", 47800, std::process::id(), 1000);
        assert_eq!(reconcile(alive.clone()).state, RunState::Running);
        let dead = Status::running("127.0.0.1", 47800, 0, 1000);
        let fixed = reconcile(dead);
        assert_eq!(fixed.state, RunState::Stopped);
        assert_eq!(fixed.pid, None);
    }

    #[test]
    fn a_foreign_json_file_is_not_mistaken_for_a_status() {
        let path = temp_path("foreign");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\"service\":\"other\"}").unwrap();
        assert_eq!(read(&path), None);
        fs::write(&path, "not json").unwrap();
        assert_eq!(read(&path), None);
    }
}
