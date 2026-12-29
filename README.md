# Hearth

A reusable Omarchy starter app in Rust: a small HTTP server that runs in the background as a
systemd user service, appears in the app launcher, and shows its state in the Omarchy bar where it
can be started and stopped.

Hearth is the pattern for the next server: axum on loopback, one binary that installs everything
itself, one status file shared with a QML bar widget, and tests that drive the real binary and the
installed service.

## What it does

- **Server** — `hearth serve` runs an axum 0.8 server on tokio, bound to `127.0.0.1:47800` by
  default (loopback only). `GET /health` is liveness plus uptime and request count; `GET /hello`
  is the one example endpoint to copy for new routes.
- **Background service** — `hearth.service` (systemd user unit) starts the server at login
  (`WantedBy=default.target`, enabled by `hearth install`), restarts it on failure, and writes the
  stopped state file through `ExecStopPost` when it goes down, even after a crash.
- **App launcher** — a "Hearth" entry runs `hearth launch`: it starts the service if it is not
  already up and sends an Omarchy notification with the address. Launching it again is harmless.
- **Bar widget** — `xavier.hearth` shows the server glyph in the accent colour while running and
  dimmed while stopped. Left click opens a card with the state, address, uptime and a
  Start/Stop button; right click toggles the service directly. It follows the status file with a
  file watcher, so nothing polls while the server sits still.
- **One status file** — `~/.local/state/hearth/status.json` is the contract between the Rust
  binary and the QML widget (see below).

## Install, test, uninstall

```sh
./bin/test            # cargo unit + integration tests, plugin manifest validation, i18n catalog check
./bin/install         # release build, then 'hearth install': binary, unit, launcher, icon, widget; starts it
hearth status         # running/stopped (exit 0 running, 3 stopped); --json for the status record
hearth uninstall      # disables the service, removes everything install added (binary included)
```

`hearth install` installs, for the current user:

| Path | What |
| --- | --- |
| `~/.local/bin/hearth` | the binary (copied through a temp file + rename, so reinstalling while it runs is safe) |
| `~/.config/systemd/user/hearth.service` | the user unit; `systemctl --user enable` links it into `default.target.wants` for login autostart |
| `~/.local/share/applications/hearth.desktop` | the "Hearth" launcher entry (`Exec=hearth launch`) |
| `~/.local/share/icons/hicolor/scalable/apps/hearth.svg` | the launcher icon |
| `~/.config/omarchy/plugins/xavier.hearth/` | the bar widget (manifest, QML, `i18n/en.json`, `i18n/da.json`) |
| `~/.local/state/hearth/status.json` | the status file the server writes and the widget watches |

Then it runs `systemctl --user daemon-reload`, `enable`, `restart hearth.service`, rescans the
Omarchy shell plugins and puts the widget on the right of the bar with `omarchy bar put` (idempotent:
a second install leaves it where you moved it). The installer uses the Omarchy CLI for anything
that touches `shell.json`; it never edits that file itself.

## Commands

| Command | What it does |
| --- | --- |
| `hearth serve [--port N] [--bind ADDR]` | Run the server in the foreground (what systemd runs). `--port 0` picks a free port. |
| `hearth launch` | Start the service now, notify the address (what the launcher entry runs). |
| `hearth start` / `stop` / `restart` | Control `hearth.service` through `systemctl --user`; wait until it is healthy (or stopped). |
| `hearth status [--json]` | Print running/stopped and the address. Exit 0 running, 3 stopped. |
| `hearth logs [-f]` | Show (or follow) the service journal. |
| `hearth install` / `uninstall` | Install or remove everything above. |
| `hearth mark-stopped` | Write the stopped status file (the unit's `ExecStopPost` runs this). |

Environment for `serve`: `HEARTH_PORT` (default 47800), `HEARTH_BIND` (default 127.0.0.1).
To change them for the service, uncomment the `Environment=` lines in
`~/.config/systemd/user/hearth.service` and run `systemctl --user daemon-reload && systemctl --user
restart hearth.service`. `HEARTH_NO_NOTIFY=1` silences `hearth launch`'s notification.

## Endpoints

All responses are JSON. The server listens on loopback only unless `HEARTH_BIND` says otherwise.
Each call to `/`, `/health` and `/hello` increments the `requests` counter that `/health`
reports.

| Method | Path | Query | Response |
| --- | --- | --- | --- |
| `GET` | `/` | — | `200` service name, version and the endpoint list |
| `GET` | `/health` | — | `200` liveness: `status`, `service`, `version`, `uptimeSeconds`, `requests` |
| `GET` | `/hello` | `name` (optional) | `200` `{"message":"Hello, <name>!"}` — missing or blank `name` greets `World`, the name is trimmed and cut at 80 characters |
| any | anything else | — | `404` `{"error":"not_found"}` |

```sh
curl -s http://127.0.0.1:47800/
# {"service":"hearth","version":"0.1.0","endpoints":["/health","/hello"]}

curl -s http://127.0.0.1:47800/health
# {"status":"ok","service":"hearth","version":"0.1.0","uptimeSeconds":5,"requests":2}

curl -s http://127.0.0.1:47800/hello
# {"message":"Hello, World!"}

curl -s 'http://127.0.0.1:47800/hello?name=Xavier'
# {"message":"Hello, Xavier!"}

curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:47800/nope
# 404
curl -s http://127.0.0.1:47800/nope
# {"error":"not_found"}
```

A new route is one handler in `src/server.rs` plus one `.route(...)` line in `router()`; see the
"Reusing this as a starter" section below.

## Bar widget

The widget is the Omarchy shell plugin `xavier.hearth`, installed to
`~/.config/omarchy/plugins/xavier.hearth/` and placed in the bar's `right` section by
`hearth install` (`omarchy bar put xavier.hearth --section right`).

![Hearth bar widget: running on top, stopped below](docs/bar-widget.png)

*Top: running, the server glyph in the theme accent. Bottom: stopped, the same glyph dimmed.*

### States

| Server state | Bar | Card |
| --- | --- | --- |
| running | server glyph in the accent colour | "Running", address, uptime, **Stop server** |
| stopped | glyph dimmed | "Stopped", last address, **Start server** |
| starting / stopping | glyph in the normal foreground colour while a click settles | "Starting…" / "Stopping…", button disabled |
| action failed | returns to the real state | error line: last line of systemctl's stderr, or "The service did not change state" |

### Interaction

| Action | What happens |
| --- | --- |
| Left click | Opens the card (`PopupCard`): state dot and label, address, uptime while running, error line if the last action failed, and one Start/Stop button. Clicking anywhere else closes it. |
| Right click | Starts or stops the service directly, without opening the card. |
| Start / Stop button | Runs `systemctl --user start hearth.service` or `... stop hearth.service`, shows Starting…/Stopping…, and settles as soon as the status file reports the new state. It re-reads the file every 150 ms for up to 3 s after a click, then shows the error line if nothing changed. |

### How it follows the server

- It watches `~/.local/state/hearth/status.json` with a `FileView` (`watchChanges: true`), so
  the bar follows start/stop/restart from any source (the widget, `hearth start`/`stop`/`restart`,
  `systemctl --user`, or a crash handled by the unit's `ExecStopPost`) without polling.
- It reads `state`, `port`, `url` and `startedAt` from the file. `startedAt` drives the uptime,
  refreshed by a 1 s timer that runs only while the card is open.
- Icons are Nerd Font Material glyphs: `md-server` (`\u{F048B}`), `md-play` (`\u{F040A}`),
  `md-stop` (`\u{F04DB}`).
- Every `Text` uses `Text.PlainText`; the address and systemctl's error line are external text.
- Visible strings live in `plugin/i18n/en.json` and `plugin/i18n/da.json` and follow the Omarchy
  language live through `Commons.Translations`.

### Moving, previewing, removing

```sh
omarchy bar move xavier.hearth --section centerEnd   # or drag it on the bar
omarchy plugin disable xavier.hearth                 # take it off the bar
omarchy plugin enable xavier.hearth --section right  # put it back

omarchy agent look plugin plugin                        # render on a bar strip (current state)
omarchy agent look plugin plugin --set fileState=running
omarchy agent look plugin plugin --set fileState=stopped
```

If the widget shows stopped while `hearth status` says running, the shell and the server disagree
on `XDG_STATE_HOME` (the widget reads `$XDG_STATE_HOME/hearth/status.json`, else
`~/.local/state/hearth/status.json`). If a Start click ends in the error line, `hearth logs` and
`systemctl --user status hearth.service` show why.

## Status file

`~/.local/state/hearth/status.json`, written atomically (temp file + rename) by the server:

```json
{
  "service": "hearth",
  "state": "running",
  "pid": 167243,
  "port": 47800,
  "url": "http://127.0.0.1:47800",
  "version": "0.1.0",
  "startedAt": 1798571726,
  "updatedAt": 1798571726
}
```

- `hearth serve` writes `running` with its pid and start time once it is bound, and `stopped`
  (pid and startedAt null) when it exits on SIGTERM/SIGINT.
- `hearth mark-stopped` turns a running file into stopped and does nothing when it is already
  stopped, so the server's shutdown handler and the unit's `ExecStopPost` cause a single write.
  The unit runs it after a crash too, before systemd restarts the server. A shutdown only flips
  a record it owns: the server passes its own pid and flips only a file naming it, while
  `hearth mark-stopped` flips only a file whose pid is gone, so a newer server's state is never
  overwritten.
- `hearth status` and `hearth start` check the pid in the file against `/proc`, so a stale
  `running` left by a hard kill reads as stopped.
- The widget reads `state`, `port`, `url` and `startedAt` from it; an edit to the JSON shape
  means touching `src/state.rs` and `plugin/BarWidget.qml` together.

## Tests

`./bin/test` runs:

- `cargo test` — unit tests for the CLI parser, the status file, greeting and health probe;
  `tests/http.rs` drives the real binary (`serve --port 0`, every route, status file, SIGTERM
  cleanup, `status` exit codes, port-in-use error); `tests/install.rs` runs `install`,
  `status`, `stop`, `launch` and `uninstall` against temp directories with fake
  `systemctl`/`omarchy` on PATH, where the fake systemctl really starts the installed binary so
  the test proves the installed service answers `/health`.
- `omarchy plugin validate plugin` — manifest against the shell's plugin schema.
- `scripts/check-catalogs.py plugin` — every `strings.t()` key in the QML is in `en.json`, no
  unused keys, `da.json` has the same keys and placeholders, English plurals use `one`/`other`.

## Reusing this as a starter for the next server

1. Copy `~/Projects/hearth` to the new name and `grep -ril hearth .` — the name appears in
   `Cargo.toml`, `src/state.rs` (`SERVICE_NAME`, `DEFAULT_PORT`), `src/service.rs` and
   `src/install.rs` (`UNIT`, `UNIT_NAME`, `DESKTOP_NAME`, `ICON_NAME`, `PLUGIN_ID`),
   `assets/` file names and contents, `plugin/manifest.json` (`id`, `name`),
   `plugin/BarWidget.qml` (`moduleName`, glyphs, `data.service` check), `plugin/i18n/*.json`
   and the launcher/unit descriptions.
2. Add routes in `src/server.rs`: one handler per route, register it in `router()`, share
   `AppState` (clone + `Arc`) for anything the handlers need.
3. Add fields to `Status` in `src/state.rs` when the widget needs more than state/port/url/start
   time, and read them in `applyStatus()` in `plugin/BarWidget.qml`.
4. Keep the unit's `ExecStart` as `%h/.local/bin/<name> serve` and `ExecStopPost` as
   `%h/.local/bin/<name> mark-stopped`; `install` puts the binary in `~/.local/bin` to match.
5. Run `./bin/test` and `./bin/install`; the work is done when the widget on the real bar
   follows the file and the launcher entry brings the service up.

## Layout

```text
Cargo.toml            axum, tokio, serde, serde_json
src/main.rs           CLI dispatch
src/cli.rs            argument parsing and help (pure, tested)
src/server.rs         router, handlers, graceful shutdown, status file on start/stop
src/state.rs          Status struct, path resolution, atomic write, reconcile with /proc
src/service.rs        systemctl wrapper, health probe/wait, launch notifications, status/logs
src/install.rs        embedded assets -> user dirs; systemd + Omarchy CLI calls; uninstall
assets/               hearth.service, hearth.desktop, hearth.svg (embedded into the binary)
plugin/               Omarchy bar widget: manifest.json, BarWidget.qml, i18n/{en,da}.json
docs/                 bar-widget.png (the two widget states, from omarchy agent look plugin)
tests/                http.rs, install.rs (drive the real binary)
bin/                  build, test, install
scripts/              check-catalogs.py (run by bin/test)
```
