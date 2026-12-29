//! End-to-end checks against the real hearth binary: serve, HTTP routes,
//! status file, SIGTERM, and the status command.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_hearth");

fn temp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hearth-it-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn http_get(port: u16, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (status, body)
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("not JSON ({e}): {body}"))
}

struct Server {
    child: Child,
    root: PathBuf,
    port: u16,
}

impl Server {
    fn start(name: &str) -> Server {
        let root = temp_root(name);
        let state_home = root.join("state");
        let child = Command::new(BIN)
            .args(["serve", "--port", "0"])
            .env("XDG_STATE_HOME", &state_home)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let status_path = state_home.join("hearth/status.json");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(raw) = fs::read_to_string(&status_path) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if value["state"] == "running" {
                        let port = value["port"].as_u64().expect("port") as u16;
                        return Server { child, root, port };
                    }
                }
            }
            assert!(
                Instant::now() < deadline,
                "server did not write its status file in time"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn status_path(&self) -> PathBuf {
        self.root.join("state/hearth/status.json")
    }

    fn status(&self) -> serde_json::Value {
        let raw = fs::read_to_string(self.status_path()).unwrap();
        json(&raw)
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .args(args)
            .env("XDG_STATE_HOME", self.root.join("state"))
            .output()
            .unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn cli_in(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .args(args)
        .env("XDG_STATE_HOME", root.join("state"))
        .output()
        .unwrap()
}

#[test]
fn health_reports_ok_and_counts_requests() {
    let server = Server::start("health");
    let (status, body) = http_get(server.port, "/health");
    assert_eq!(status, 200);
    let value = json(&body);
    assert_eq!(value["status"], "ok");
    assert_eq!(value["service"], "hearth");
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    assert!(value["uptimeSeconds"].is_u64());
    let first = value["requests"].as_u64().unwrap();
    let (_, body) = http_get(server.port, "/health");
    let second = json(&body)["requests"].as_u64().unwrap();
    assert!(second > first, "request counter did not grow: {first} then {second}");
}

#[test]
fn index_lists_the_endpoints() {
    let server = Server::start("index");
    let (status, body) = http_get(server.port, "/");
    assert_eq!(status, 200);
    let value = json(&body);
    assert_eq!(value["service"], "hearth");
    let endpoints = value["endpoints"].as_array().unwrap();
    assert!(endpoints.iter().any(|e| e == "/health"));
    assert!(endpoints.iter().any(|e| e == "/hello"));
}

#[test]
fn hello_defaults_and_echoes_the_name() {
    let server = Server::start("hello");
    let (status, body) = http_get(server.port, "/hello");
    assert_eq!(status, 200);
    assert_eq!(json(&body)["message"], "Hello, World!");
    let (_, body) = http_get(server.port, "/hello?name=Ada%20Lovelace");
    assert_eq!(json(&body)["message"], "Hello, Ada Lovelace!");
    let (_, body) = http_get(server.port, "/hello?name=%20%20");
    assert_eq!(json(&body)["message"], "Hello, World!");
}

#[test]
fn unknown_paths_return_json_404() {
    let server = Server::start("notfound");
    let (status, body) = http_get(server.port, "/nope");
    assert_eq!(status, 404);
    assert_eq!(json(&body)["error"], "not_found");
}

#[test]
fn status_file_names_the_live_process() {
    let server = Server::start("statusfile");
    let value = server.status();
    assert_eq!(value["service"], "hearth");
    assert_eq!(value["state"], "running");
    assert_eq!(value["pid"].as_u64().unwrap() as u32, server.child.id());
    assert_eq!(value["port"].as_u64().unwrap() as u16, server.port);
    assert_eq!(value["url"], format!("http://127.0.0.1:{}", server.port));
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    assert!(value["startedAt"].is_u64());
}

#[test]
fn status_command_reports_the_running_server() {
    let server = Server::start("statuscli");
    let output = server.cli(&["status", "--json"]);
    assert!(output.status.success(), "status exit code: {:?}", output.status.code());
    let value = json(String::from_utf8_lossy(&output.stdout).trim());
    assert_eq!(value["state"], "running");
    assert_eq!(value["port"].as_u64().unwrap() as u16, server.port);

    let output = server.cli(&["status"]);
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("hearth is running"), "status said: {text}");
    assert!(text.contains(&server.port.to_string()), "status said: {text}");
}

#[test]
fn sigterm_stops_cleanly_and_marks_stopped() {
    let mut server = Server::start("sigterm");
    let pid = server.child.id();
    let kill = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap();
    assert!(kill.success(), "could not send SIGTERM");

    let deadline = Instant::now() + Duration::from_secs(5);
    let exit = loop {
        if let Some(status) = server.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "server did not exit after SIGTERM");
        std::thread::sleep(Duration::from_millis(30));
    };
    assert!(exit.success(), "server exited with {exit:?}");

    let value = server.status();
    assert_eq!(value["state"], "stopped");
    assert!(value["pid"].is_null());
    assert!(value["startedAt"].is_null());
    let text = fs::read_to_string(server.status_path()).unwrap();
    assert!(text.contains("\"state\": \"stopped\""), "status file: {text}");
    assert!(TcpStream::connect(("127.0.0.1", server.port)).is_err());

    let output = server.cli(&["status", "--json"]);
    assert_eq!(output.status.code(), Some(3));
    let value = json(String::from_utf8_lossy(&output.stdout).trim());
    assert_eq!(value["state"], "stopped");
}

#[test]
fn status_without_a_server_is_stopped() {
    let root = temp_root("nostatus");
    let output = cli_in(&root, &["status"]);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stdout).contains("hearth is stopped"));
    let output = cli_in(&root, &["status", "--json"]);
    assert_eq!(output.status.code(), Some(3));
    let value = json(String::from_utf8_lossy(&output.stdout).trim());
    assert_eq!(value["state"], "stopped");
    assert!(value["pid"].is_null());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mark_stopped_command_writes_a_stopped_file() {
    let root = temp_root("markstopped");
    let output = cli_in(&root, &["mark-stopped"]);
    assert!(output.status.success());
    let raw = fs::read_to_string(root.join("state/hearth/status.json")).unwrap();
    let value = json(&raw);
    assert_eq!(value["state"], "stopped");
    assert_eq!(value["port"], 47800);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn serve_fails_clearly_when_the_port_is_taken() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let root = temp_root("porttaken");
    let output = Command::new(BIN)
        .args(["serve", "--port", &port.to_string()])
        .env("XDG_STATE_HOME", root.join("state"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot listen"), "stderr said: {stderr}");
    assert!(!root.join("state/hearth/status.json").exists());
    drop(listener);
    let _ = fs::remove_dir_all(&root);
}
