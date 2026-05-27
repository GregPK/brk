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
            eprintln!("brk: unknown subcommand: {other}\n");
            print_help();
            return ExitCode::FAILURE;
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("brk: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    eprintln!("brk — forced-break activity monitor");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  brk monitor [--idle-reset-secs N] [--activity-secs N] [--break-secs N]");
    eprintln!("               [--message-cmd 'shell command'] [--escape-key KEY]");
    eprintln!("               [--blackout HH:MM-HH:MM,...]");
    eprintln!("  brk countdown --fifo PATH --seconds N [--message-cmd 'shell command']");
    eprintln!();
    eprintln!("Defaults: idle-reset=break-secs, activity=1800s, break=300s, escape-key=F9.");
    eprintln!("--message-cmd is optional; when set, its stdout is shown in big letters");
    eprintln!("below the timer (only the first non-empty line). Example:");
    eprintln!("  brk monitor --message-cmd ',ni text 2> /dev/null'");
    eprintln!();
    eprintln!("During a break, pressing SPACE re-runs --message-cmd and updates the");
    eprintln!("displayed text. Other keys/clicks still flash the input-blocked message.");
    eprintln!();
    eprintln!("--escape-key (default F9) ends any break immediately — a fallback/dev");
    eprintln!("hatch. Accepts F1-F12, Escape, Pause, etc. Use 'none' to disable. When");
    eprintln!("enabled it is shown in the input-blocked message.");
    eprintln!();
    eprintln!("--blackout suppresses breaks during local-time windows (repeatable, or");
    eprintln!("comma-separated). Useful for recurring meetings. Example:");
    eprintln!("  brk monitor --blackout 09:30-10:00,16:00-16:15");
}
