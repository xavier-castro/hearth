//! Talking to systemd and the running server: start, stop, status, health.

use crate::state::{self, RunState, Status};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

pub const UNIT: &str = "hearth.service";

pub fn systemctl(args: &[&str]) -> Result<Output, String> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run systemctl: {e}"))
}

pub fn systemctl_checked(args: &[&str]) -> Result<(), String> {
    let output = systemctl(args)?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let message = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("systemctl --user {} failed", args.join(" "))
    };
    Err(message)
}

/// The host to probe from a status URL: "http://127.0.0.1:47800" -> "127.0.0.1",
/// "http://[::1]:47800" -> "[::1]".
fn probe_host(url: &str) -> &str {
    let rest = url.strip_prefix("http://").unwrap_or(url);
    let host_port = rest.split('/').next().unwrap_or(rest);
    if let Some(end) = host_port.rfind(']') {
        return &host_port[..=end];
    }
    match host_port.rsplit_once(':') {
        Some((host, _)) => host,
        None => host_port,
    }
}

/// One GET /health against the host and port the status file names. True only
/// when the server says ok.
pub fn probe_health(host: &str, port: u16) -> bool {
    let Ok(mut addr) = format!("{host}:{port}").to_socket_addrs() else {
        return false;
    };
    let Some(addr) = addr.next() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    let request = format!(
        "GET /health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response = Vec::new();
    let mut buffer = [0u8; 2048];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                response.extend_from_slice(&buffer[..n]);
                if response.len() >= 4096 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&response);
    let status_ok = text.starts_with("HTTP/1.1 200");
    let body_ok = text.contains("\"status\":\"ok\"") || text.contains("\"status\": \"ok\"");
    status_ok && body_ok
}

fn current_status() -> Option<Status> {
    let path = state::status_path().ok()?;
    state::read(&path).map(state::reconcile)
}

/// The running server's reconciled status, if it is up and answering /health.
pub fn running_status() -> Option<Status> {
    let status = current_status()?;
    if status.state == RunState::Running && probe_health(probe_host(&status.url), status.port) {
        Some(status)
    } else {
        None
    }
}

/// Waits until the status file says running with a live pid and /health answers.
pub fn wait_until_running(timeout: Duration) -> Option<Status> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = running_status() {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Waits until the status file no longer names a live process.
pub fn wait_until_stopped(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let running = current_status()
            .map(|status| status.state == RunState::Running)
            .unwrap_or(false);
        if !running {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn notify(headline: &str, body: &str) {
    if std::env::var_os("HEARTH_NO_NOTIFY").is_some() {
        return;
    }
    // Best effort: on a machine without the Omarchy notification helper the
    // command still succeeds silently.
    let _ = Command::new("omarchy-notification-send")
        .args(["--app-name", "hearth", headline, body])
        .status();
}

fn report_running(verb: &str) -> Result<(), String> {
    match wait_until_running(Duration::from_secs(5)) {
        Some(status) => {
            println!("hearth {verb} at {}", status.url);
            Ok(())
        }
        None => Err("the service did not become healthy within 5 s; run 'hearth logs'".to_string()),
    }
}

/// What the desktop launcher entry runs: bring the service up and say so.
pub fn launch() -> Result<(), String> {
    if let Some(status) = running_status() {
        notify("Hearth", &format!("Already running at {}", status.url));
        println!("hearth is already running at {}", status.url);
        return Ok(());
    }
    if let Err(error) = systemctl_checked(&["start", UNIT]) {
        notify("Hearth", "Could not start the server");
        return Err(error);
    }
    match wait_until_running(Duration::from_secs(5)) {
        Some(status) => {
            notify("Hearth", &format!("Running at {}", status.url));
            println!("hearth is running at {}", status.url);
            Ok(())
        }
        None => {
            notify("Hearth", "Started but not answering yet");
            Err("the service started but did not answer within 5 s; run 'hearth logs'".to_string())
        }
    }
}

pub fn start() -> Result<(), String> {
    if let Some(status) = running_status() {
        println!("hearth is already running at {}", status.url);
        return Ok(());
    }
    systemctl_checked(&["start", UNIT])?;
    report_running("started")
}

pub fn stop() -> Result<(), String> {
    systemctl_checked(&["stop", UNIT])?;
    if wait_until_stopped(Duration::from_secs(5)) {
        println!("hearth stopped");
        Ok(())
    } else {
        Err("the service did not stop within 5 s".to_string())
    }
}

pub fn restart() -> Result<(), String> {
    systemctl_checked(&["restart", UNIT])?;
    report_running("restarted")
}

/// 'hearth status': exit 0 when running, 3 when stopped (LSB convention).
pub fn status(json: bool) -> i32 {
    let current = current_status();
    let running = current
        .as_ref()
        .map(|status| status.state == RunState::Running)
        .unwrap_or(false);
    let status = current.unwrap_or_else(|| {
        Status::stopped(state::env_port().unwrap_or(state::DEFAULT_PORT))
    });
    if json {
        match serde_json::to_string(&status) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("hearth: cannot encode status: {error}"),
        }
    } else if running {
        let uptime = status
            .started_at
            .map(|started| state::now_secs().saturating_sub(started))
            .unwrap_or(0);
        println!(
            "hearth is running (pid {}) at {} (up {uptime}s)",
            status.pid.unwrap_or(0),
            status.url
        );
    } else {
        println!("hearth is stopped");
    }
    if running {
        0
    } else {
        3
    }
}

pub fn logs(follow: bool) -> Result<(), String> {
    let mut command = Command::new("journalctl");
    command.args(["--user", "-u", UNIT, "-n", "50"]);
    if follow {
        command.arg("-f");
    }
    let status = command
        .status()
        .map_err(|e| format!("cannot run journalctl: {e}"))?;
    match status.code() {
        Some(0) | None => Ok(()),
        Some(code) => Err(format!("journalctl exited with status {code}")),
    }
}

pub fn mark_stopped() -> Result<(), String> {
    let path = state::status_path()?;
    state::mark_stopped(&path, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_health_is_false_for_a_closed_port() {
        // Bind, learn the port, drop the listener: nothing answers there.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert!(!probe_health("127.0.0.1", port));
    }

    #[test]
    fn probe_host_reads_ipv4_and_bracketed_ipv6_urls() {
        assert_eq!(probe_host("http://127.0.0.1:47800"), "127.0.0.1");
        assert_eq!(probe_host("http://[::1]:47800"), "[::1]");
        assert_eq!(probe_host("http://localhost:9000/"), "localhost");
    }
}
