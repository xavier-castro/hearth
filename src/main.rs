mod cli;
mod install;
mod server;
mod service;
mod state;

use cli::Command;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match cli::parse(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("hearth: {message}");
            eprintln!();
            eprintln!("{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };

    match command {
        Command::Help => {
            println!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("hearth {}", state::VERSION);
            ExitCode::SUCCESS
        }
        Command::Serve { bind, port } => {
            let bind = bind
                .or_else(|| {
                    std::env::var("HEARTH_BIND")
                        .ok()
                        .map(|value| value.trim().to_string())
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| state::DEFAULT_BIND.to_string());
            let port = port.or_else(service::env_port).unwrap_or(state::DEFAULT_PORT);
            let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("hearth: cannot start the runtime: {error}");
                    return ExitCode::FAILURE;
                }
            };
            finish(runtime.block_on(server::serve(&bind, port)))
        }
        Command::Launch => finish(service::launch()),
        Command::Start => finish(service::start()),
        Command::Stop => finish(service::stop()),
        Command::Restart => finish(service::restart()),
        Command::Status { json } => ExitCode::from(service::status(json) as u8),
        Command::Logs { follow } => finish(service::logs(follow)),
        Command::Install => finish(install::install()),
        Command::Uninstall => finish(install::uninstall()),
        Command::MarkStopped => finish(service::mark_stopped()),
    }
}

fn finish(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("hearth: {message}");
            ExitCode::FAILURE
        }
    }
}
