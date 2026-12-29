//! 'hearth install' and 'hearth uninstall': put the binary, the systemd user
//! unit, the launcher entry, the icon and the bar widget in the user's own
//! directories, and wire the unit into systemd.

use crate::service;
use crate::state;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const PLUGIN_ID: &str = "xavier.hearth";
pub const UNIT_NAME: &str = "hearth.service";
pub const DESKTOP_NAME: &str = "hearth.desktop";
pub const ICON_NAME: &str = "hearth.svg";

const UNIT_FILE: &str = include_str!("../assets/hearth.service");
const DESKTOP_FILE: &str = include_str!("../assets/hearth.desktop");
const ICON_FILE: &str = include_str!("../assets/hearth.svg");
const PLUGIN_MANIFEST: &str = include_str!("../plugin/manifest.json");
const PLUGIN_QML: &str = include_str!("../plugin/BarWidget.qml");
const PLUGIN_EN: &str = include_str!("../plugin/i18n/en.json");
const PLUGIN_DA: &str = include_str!("../plugin/i18n/da.json");

pub struct Paths {
    pub bin_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Paths, String> {
        let home = state::home_dir()?;
        let xdg = |name: &str, fallback: &str| -> PathBuf {
            env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(fallback))
        };
        Ok(Paths {
            // Not XDG_BIN_HOME: the unit's ExecStart names %h/.local/bin/hearth,
            // so the binary always goes there.
            bin_dir: home.join(".local/bin"),
            config_dir: xdg("XDG_CONFIG_HOME", ".config"),
            data_dir: xdg("XDG_DATA_HOME", ".local/share"),
            state_dir: xdg("XDG_STATE_HOME", ".local/state"),
        })
    }

    pub fn installed_binary(&self) -> PathBuf {
        self.bin_dir.join("hearth")
    }

    pub fn unit_path(&self) -> PathBuf {
        self.config_dir.join("systemd/user").join(UNIT_NAME)
    }

    pub fn desktop_path(&self) -> PathBuf {
        self.data_dir.join("applications").join(DESKTOP_NAME)
    }

    pub fn icon_path(&self) -> PathBuf {
        self.data_dir
            .join("icons/hicolor/scalable/apps")
            .join(ICON_NAME)
    }

    pub fn plugin_dir(&self) -> PathBuf {
        self.config_dir.join("omarchy/plugins").join(PLUGIN_ID)
    }

    pub fn status_path(&self) -> PathBuf {
        self.state_dir.join("hearth/status.json")
    }
}

fn write_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Copies this executable to ~/.local/bin/hearth through a temp file and a
/// rename, so reinstalling while the old copy is running never hits ETXTBSY.
fn install_binary(dest: &Path) -> Result<(), String> {
    let source = env::current_exe().map_err(|e| format!("cannot find own executable: {e}"))?;
    if let (Ok(from), Ok(to)) = (fs::canonicalize(&source), fs::canonicalize(dest)) {
        if from == to {
            return Ok(());
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let tmp = dest.with_file_name(format!(".hearth.tmp.{}", std::process::id()));
    let prepared = (|| -> Result<(), String> {
        fs::copy(&source, &tmp).map_err(|e| format!("cannot copy to {}: {e}", tmp.display()))?;
        let mut perms = fs::metadata(&tmp)
            .map_err(|e| format!("cannot read {}: {e}", tmp.display()))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&tmp, perms).map_err(|e| format!("cannot chmod {}: {e}", tmp.display()))?;
        fs::rename(&tmp, dest).map_err(|e| format!("cannot install {}: {e}", dest.display()))
    })();
    if prepared.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    prepared
}

fn write_plugin(dir: &Path) -> Result<(), String> {
    write_file(&dir.join("manifest.json"), PLUGIN_MANIFEST)?;
    write_file(&dir.join("BarWidget.qml"), PLUGIN_QML)?;
    write_file(&dir.join("i18n/en.json"), PLUGIN_EN)?;
    write_file(&dir.join("i18n/da.json"), PLUGIN_DA)?;
    Ok(())
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(if stdout.is_empty() { stderr } else { stdout })
    } else if !stderr.is_empty() {
        Err(stderr)
    } else if !stdout.is_empty() {
        Err(stdout)
    } else {
        Err(format!("{program} {} failed", args.join(" ")))
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

fn remove_dir(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

fn put_on_bar() -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..15 {
        match run("omarchy", &["bar", "put", PLUGIN_ID, "--section", "right"]) {
            Ok(output) => {
                // omarchy bar put exits 0 even when the shell never answered and
                // the widget was not placed; it says so in its output.
                if output.to_ascii_lowercase().contains("was not put on the bar") {
                    return Err(output);
                }
                return Ok(());
            }
            Err(error) => {
                last = error;
                // The shell scans the plugin folder asynchronously; wait for it.
                if !last.to_ascii_lowercase().contains("not ready") {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
    Err(last)
}

pub fn install() -> Result<(), String> {
    let paths = Paths::from_env()?;

    install_binary(&paths.installed_binary())?;
    write_file(&paths.unit_path(), UNIT_FILE)?;
    write_file(&paths.desktop_path(), DESKTOP_FILE)?;
    write_file(&paths.icon_path(), ICON_FILE)?;
    write_plugin(&paths.plugin_dir())?;
    // The bar widget follows this file from the first moment; make sure it exists.
    state::mark_stopped(&paths.status_path(), None)?;

    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", UNIT_NAME])?;
    run("systemctl", &["--user", "restart", UNIT_NAME])?;

    // Omarchy's shell picks the new plugin up on a rescan; putting the widget on
    // the bar is idempotent, so a second install leaves it where the user moved it.
    let _ = run("omarchy-shell", &["shell", "rescanPlugins"]);
    if let Err(error) = put_on_bar() {
        eprintln!("hearth: warning: the bar widget was installed but not put on the bar: {error}");
    }

    println!("installed binary:   {}", paths.installed_binary().display());
    println!(
        "installed service:  {} (autostart enabled)",
        paths.unit_path().display()
    );
    println!("installed launcher: {}", paths.desktop_path().display());
    println!("installed widget:   {}", paths.plugin_dir().display());

    match service::wait_until_running(Duration::from_secs(5)) {
        Some(status) => {
            println!("hearth is running at {}", status.url);
            Ok(())
        }
        None => Err(
            "everything was installed but the service did not answer /health within 5 s; run 'hearth logs'"
                .to_string(),
        ),
    }
}

pub fn uninstall() -> Result<(), String> {
    let paths = Paths::from_env()?;

    // Take the widget off the bar while the shell still knows the plugin.
    if let Err(error) = run("omarchy", &["plugin", "disable", PLUGIN_ID]) {
        eprintln!("hearth: warning: could not remove the bar widget: {error}");
    }
    if let Err(error) = run("systemctl", &["--user", "disable", "--now", UNIT_NAME]) {
        eprintln!("hearth: warning: could not stop and disable the service: {error}");
    }

    remove_file(&paths.unit_path())?;
    remove_file(&paths.desktop_path())?;
    remove_file(&paths.icon_path())?;
    remove_dir(&paths.plugin_dir())?;
    remove_dir(&paths.state_dir.join("hearth"))?;

    let _ = run("systemctl", &["--user", "daemon-reload"]);
    let _ = run("omarchy-shell", &["shell", "rescanPlugins"]);

    // The installed copy goes last, so this command finishes from wherever it runs.
    remove_file(&paths.installed_binary())?;
    println!("hearth uninstalled");
    Ok(())
}
