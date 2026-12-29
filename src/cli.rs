//! Command-line parsing. Pure: no environment, no processes, just arguments.

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Serve { bind: Option<String>, port: Option<u16> },
    Launch,
    Start,
    Stop,
    Restart,
    Status { json: bool },
    Logs { follow: bool },
    Install,
    Uninstall,
    MarkStopped,
    Help,
    Version,
}

pub const USAGE: &str = "\
hearth — a background HTTP server for Omarchy

Usage:
  hearth serve [--port N] [--bind ADDR]   Run the server in the foreground (systemd runs this)
  hearth launch                           Start the background service now (the launcher entry runs this)
  hearth start                            Start the systemd user service
  hearth stop                             Stop the systemd user service
  hearth restart                          Restart the systemd user service
  hearth status [--json]                  Show whether the server is running (exit 0 running, 3 stopped)
  hearth logs [-f]                        Show the service journal (-f follows it)
  hearth install                          Install the binary, autostart service, launcher entry and bar widget
  hearth uninstall                        Remove everything install added
  hearth mark-stopped                     Write the stopped status file (the unit runs this on stop)
  hearth --version                        Print the version
  hearth --help                           Print this help

Environment:
  HEARTH_PORT   Port for serve (default 47800; 0 picks a free port)
  HEARTH_BIND   Address for serve (default 127.0.0.1)

Endpoints:
  GET /health   Liveness, version, uptime and request count
  GET /hello    Example endpoint: /hello?name=Ada
";

pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(first) = args.first() else {
        return Ok(Command::Help);
    };
    let rest = &args[1..];
    match first.as_str() {
        "-h" | "--help" | "help" => no_args(rest, Command::Help),
        "-V" | "--version" | "version" => no_args(rest, Command::Version),
        "serve" => parse_serve(rest),
        "launch" => no_args(rest, Command::Launch),
        "start" => no_args(rest, Command::Start),
        "stop" => no_args(rest, Command::Stop),
        "restart" => no_args(rest, Command::Restart),
        "status" => parse_status(rest),
        "logs" => parse_logs(rest),
        "install" => no_args(rest, Command::Install),
        "uninstall" => no_args(rest, Command::Uninstall),
        "mark-stopped" => no_args(rest, Command::MarkStopped),
        other => Err(format!("unknown command: {other}")),
    }
}

fn no_args(rest: &[String], command: Command) -> Result<Command, String> {
    if let Some(extra) = rest.first() {
        return Err(format!("unexpected argument: {extra}"));
    }
    Ok(command)
}

fn value_for(arg: &str, flag: &str, rest: &[String], i: &mut usize) -> Result<String, String> {
    if let Some(value) = arg.strip_prefix(&format!("{flag}=")) {
        return Ok(value.to_string());
    }
    *i += 1;
    rest.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn parse_serve(rest: &[String]) -> Result<Command, String> {
    let mut bind = None;
    let mut port = None;
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if arg == "--port" || arg.starts_with("--port=") {
            let value = value_for(arg, "--port", rest, &mut i)?;
            port = Some(value.parse::<u16>().map_err(|_| format!("invalid port: {value}"))?);
        } else if arg == "--bind" || arg.starts_with("--bind=") {
            bind = Some(value_for(arg, "--bind", rest, &mut i)?);
        } else {
            return Err(format!("unexpected argument for serve: {arg}"));
        }
        i += 1;
    }
    Ok(Command::Serve { bind, port })
}

fn parse_status(rest: &[String]) -> Result<Command, String> {
    let mut json = false;
    for arg in rest {
        match arg.as_str() {
            "--json" => json = true,
            other => return Err(format!("unexpected argument for status: {other}")),
        }
    }
    Ok(Command::Status { json })
}

fn parse_logs(rest: &[String]) -> Result<Command, String> {
    let mut follow = false;
    for arg in rest {
        match arg.as_str() {
            "-f" | "--follow" => follow = true,
            other => return Err(format!("unexpected argument for logs: {other}")),
        }
    }
    Ok(Command::Logs { follow })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_arguments_prints_help() {
        assert_eq!(parse(&[]), Ok(Command::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--version"])), Ok(Command::Version));
    }

    #[test]
    fn every_command_parses() {
        assert_eq!(parse(&args(&["launch"])), Ok(Command::Launch));
        assert_eq!(parse(&args(&["start"])), Ok(Command::Start));
        assert_eq!(parse(&args(&["stop"])), Ok(Command::Stop));
        assert_eq!(parse(&args(&["restart"])), Ok(Command::Restart));
        assert_eq!(parse(&args(&["status"])), Ok(Command::Status { json: false }));
        assert_eq!(parse(&args(&["status", "--json"])), Ok(Command::Status { json: true }));
        assert_eq!(parse(&args(&["logs"])), Ok(Command::Logs { follow: false }));
        assert_eq!(parse(&args(&["logs", "-f"])), Ok(Command::Logs { follow: true }));
        assert_eq!(parse(&args(&["install"])), Ok(Command::Install));
        assert_eq!(parse(&args(&["uninstall"])), Ok(Command::Uninstall));
        assert_eq!(parse(&args(&["mark-stopped"])), Ok(Command::MarkStopped));
    }

    #[test]
    fn serve_takes_port_and_bind_in_either_form() {
        assert_eq!(
            parse(&args(&["serve"])),
            Ok(Command::Serve { bind: None, port: None })
        );
        assert_eq!(
            parse(&args(&["serve", "--port", "9000", "--bind", "0.0.0.0"])),
            Ok(Command::Serve { bind: Some("0.0.0.0".into()), port: Some(9000) })
        );
        assert_eq!(
            parse(&args(&["serve", "--port=0"])),
            Ok(Command::Serve { bind: None, port: Some(0) })
        );
        assert_eq!(
            parse(&args(&["serve", "--bind=127.0.0.1"])),
            Ok(Command::Serve { bind: Some("127.0.0.1".into()), port: None })
        );
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert!(parse(&args(&["nope"])).is_err());
        assert!(parse(&args(&["serve", "--port"])).is_err());
        assert!(parse(&args(&["serve", "--port", "http"])).is_err());
        assert!(parse(&args(&["serve", "--wat"])).is_err());
        assert!(parse(&args(&["status", "--yaml"])).is_err());
        assert!(parse(&args(&["start", "extra"])).is_err());
    }
}
