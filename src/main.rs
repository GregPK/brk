mod countdown;
mod grab;
mod monitor;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let sub = args.get(1).map(String::as_str).unwrap_or("");
    let rest: Vec<String> = args.iter().skip(2).cloned().collect();

    let result = match sub {
        "monitor" => monitor::run(&rest),
        "countdown" => countdown::run(&rest),
        "--help" | "-h" | "help" | "" => {
            print_help();
            return ExitCode::SUCCESS;
        }
        other => {
            eprintln!("dash: unknown subcommand: {other}\n");
            print_help();
            return ExitCode::FAILURE;
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dash: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    eprintln!("dash — forced-break activity monitor");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  dash monitor [--idle-reset-secs N] [--activity-secs N] [--break-secs N]");
    eprintln!("  dash countdown --fifo PATH --seconds N");
    eprintln!();
    eprintln!("Defaults: idle-reset=300s, activity=1800s, break=300s.");
}
