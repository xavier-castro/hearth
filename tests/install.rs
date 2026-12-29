//! 'hearth install', 'hearth launch' and 'hearth uninstall' against temp
//! directories, with fake systemctl / omarchy / notification helpers on PATH.
//! The fake systemctl really starts the installed binary, so the test proves
//! the installed service answers /health.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_hearth");

fn write_script(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

const FAKE_SYSTEMCTL: &str = r#"#!/usr/bin/env bash
echo "systemctl $*" >> "$FAKE_LOG"
verb="$2"
case "$verb" in
  restart|start)
    if [ -f "$FAKE_PID_FILE" ] && kill -0 "$(cat "$FAKE_PID_FILE")" 2>/dev/null; then exit 0; fi
    "$HOME/.local/bin/hearth" serve >/dev/null 2>&1 &
    echo $! > "$FAKE_PID_FILE"
    ;;
  stop|disable)
    if [ -f "$FAKE_PID_FILE" ]; then
      kill "$(cat "$FAKE_PID_FILE")" 2>/dev/null || true
      rm -f "$FAKE_PID_FILE"
    fi
    ;;
esac
exit 0
"#;

const FAKE_LOGGER: &str = r#"#!/usr/bin/env bash
echo "$(basename "$0") $*" >> "$FAKE_LOG"
exit 0
"#;

struct Sandbox {
    root: PathBuf,
    home: PathBuf,
    log: PathBuf,
    pid_file: PathBuf,
    path_env: String,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("hearth-install-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let fakebin = root.join("fakebin");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&fakebin).unwrap();
        write_script(&fakebin.join("systemctl"), FAKE_SYSTEMCTL);
        for helper in ["omarchy", "omarchy-shell", "omarchy-notification-send", "journalctl"] {
            write_script(&fakebin.join(helper), FAKE_LOGGER);
        }
        let sandbox = Sandbox {
            log: root.join("calls.log"),
            pid_file: root.join("server.pid"),
            path_env: format!("{}:/usr/bin:/bin", fakebin.display()),
            home,
            root,
        };
        // A clean log per test, even before the first command.
        fs::write(&sandbox.log, "").unwrap();
        sandbox
    }

    fn command(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_DATA_HOME", self.root.join("share"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("PATH", &self.path_env)
            .env("HEARTH_PORT", "0")
            .env("FAKE_LOG", &self.log)
            .env("FAKE_PID_FILE", &self.pid_file);
        command
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command(Path::new(BIN), args).output().unwrap()
    }

    fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn installed(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn status(&self) -> serde_json::Value {
        let raw = fs::read_to_string(self.root.join("state/hearth/status.json")).unwrap();
        serde_json::from_str(&raw).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Ok(pid) = fs::read_to_string(&self.pid_file) {
            if let Ok(pid) = pid.trim().parse::<u32>() {
                let _ = Command::new("kill").arg(pid.to_string()).status();
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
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
    (status, response)
}

#[test]
fn install_installs_everything_and_the_installed_service_answers() {
    let sandbox = Sandbox::new("install");
    let output = sandbox.run(&["install"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "install failed.\nstdout: {stdout}\nstderr: {stderr}");

    for rel in [
        "home/.local/bin/hearth",
        "config/systemd/user/hearth.service",
        "share/applications/hearth.desktop",
        "share/icons/hicolor/scalable/apps/hearth.svg",
        "config/omarchy/plugins/xavier.hearth/manifest.json",
        "config/omarchy/plugins/xavier.hearth/BarWidget.qml",
        "config/omarchy/plugins/xavier.hearth/i18n/en.json",
        "config/omarchy/plugins/xavier.hearth/i18n/da.json",
        "state/hearth/status.json",
    ] {
        assert!(sandbox.installed(rel).exists(), "missing after install: {rel}");
    }

    let unit = fs::read_to_string(sandbox.installed("config/systemd/user/hearth.service")).unwrap();
    assert!(unit.contains("ExecStart=%h/.local/bin/hearth serve"), "unit: {unit}");
    assert!(unit.contains("ExecStopPost=%h/.local/bin/hearth mark-stopped"), "unit: {unit}");
    assert!(unit.contains("WantedBy=default.target"), "unit: {unit}");

    let desktop = fs::read_to_string(sandbox.installed("share/applications/hearth.desktop")).unwrap();
    assert!(desktop.contains("Exec=hearth launch"), "desktop: {desktop}");
    assert!(desktop.contains("Icon=hearth"), "desktop: {desktop}");

    let calls = sandbox.calls();
    for expected in [
        "systemctl --user daemon-reload",
        "systemctl --user enable hearth.service",
        "systemctl --user restart hearth.service",
        "omarchy bar put xavier.hearth --section right",
        "omarchy-shell shell rescanPlugins",
    ] {
        assert!(calls.contains(expected), "calls missing {expected:?}:\n{calls}");
    }

    let status = sandbox.status();
    assert_eq!(status["state"], "running", "status: {status}");
    let port = status["port"].as_u64().expect("port") as u16;
    let (code, response) = http_get(port, "/health");
    assert_eq!(code, 200, "response: {response}");
    assert!(response.contains("\"status\":\"ok\""), "response: {response}");

    // The CLI reads the same file the install left behind.
    let status_output = sandbox.run(&["status", "--json"]);
    assert_eq!(status_output.status.code(), Some(0));
    let value: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&status_output.stdout).trim()).unwrap();
    assert_eq!(value["state"], "running");
    assert_eq!(value["port"].as_u64().unwrap() as u16, port);

    // Uninstall removes what install wrote and stops the service.
    let output = sandbox.run(&["uninstall"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "uninstall failed.\nstdout: {stdout}\nstderr: {stderr}");
    for rel in [
        "home/.local/bin/hearth",
        "config/systemd/user/hearth.service",
        "share/applications/hearth.desktop",
        "share/icons/hicolor/scalable/apps/hearth.svg",
        "config/omarchy/plugins/xavier.hearth",
        "state/hearth",
    ] {
        assert!(!sandbox.installed(rel).exists(), "still present after uninstall: {rel}");
    }
    let calls = sandbox.calls();
    assert!(calls.contains("omarchy plugin disable xavier.hearth"), "calls:\n{calls}");
    assert!(calls.contains("systemctl --user disable --now hearth.service"), "calls:\n{calls}");
}

#[test]
fn launch_starts_a_stopped_service_and_notifies() {
    let sandbox = Sandbox::new("launch");
    let output = sandbox.run(&["install"]);
    assert!(
        output.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Stop it: the fake systemctl kills the server, which writes "stopped".
    let output = sandbox.run(&["stop"]);
    assert!(
        output.status.success(),
        "stop failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(sandbox.status()["state"], "stopped");

    // Launching from the desktop entry brings it back up and says so.
    let output = sandbox.run(&["launch"]);
    assert!(
        output.status.success(),
        "launch failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(sandbox.status()["state"], "running");
    let calls = sandbox.calls();
    assert!(calls.contains("omarchy-notification-send --app-name hearth Hearth Running at http://127.0.0.1:"), "calls:\n{calls}");

    // Launching again is idempotent and says it is already running.
    let output = sandbox.run(&["launch"]);
    assert!(output.status.success());
    let calls = sandbox.calls();
    assert!(calls.contains("Already running at"), "calls:\n{calls}");
}
