mod backend;
mod cmd;
mod config;
mod countdown;
mod grab;
mod ipc;
mod monitor;
mod settings;
mod status;
mod webhook;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Forced-break activity monitor for Linux/X11.
#[derive(Parser, Debug)]
#[command(name = "brk", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run the activity monitor (the long-running daemon).
    Monitor(monitor::MonitorCli),
    /// (internal) Draw the countdown UI inside xterm. Spawned by monitor.
    Countdown(countdown::CountdownCli),
    /// Show progress and state from the running monitor.
    Status,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Monitor(args) => monitor::run(args),
        Command::Countdown(args) => countdown::run(args),
        Command::Status => status::print(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("brk: {e}");
            ExitCode::FAILURE
        }
    }
}
