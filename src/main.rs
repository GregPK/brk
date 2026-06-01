mod cmd;
mod config;
mod countdown;
mod grab;
mod ipc;
mod monitor;
mod settings;
mod webhook;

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
    eprintln!("  brk monitor [-c CONFIG] [--save-config NAME-OR-PATH]");
    eprintln!("               [--idle-reset-secs N] [--activity-secs N] [--break-secs N]");
    eprintln!("               [--message-cmd 'shell command'] [--escape-key KEY]");
    eprintln!("               [--blackout HH:MM-HH:MM,...] [--blackout-cmd 'shell command']");
    eprintln!("               [--webhook 'payload:message'] [--webhook-cmd 'shell command']");
    eprintln!("               [--webhook-port N]");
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
    eprintln!();
    eprintln!("--blackout-cmd runs a shell command at each break decision and suppresses");
    eprintln!("the break when it exits non-zero. The command answers \"is it OK to break\":");
    eprintln!("exit 0 = yes, non-zero = no. Example (suppress while mic is in use, i.e.");
    eprintln!("you're in a meeting — works for Zoom/Meet/Teams/Slack on Pulse/PipeWire):");
    eprintln!("  brk monitor --blackout-cmd '[ -z \"$(pactl list source-outputs short)\" ]'");
    eprintln!();
    eprintln!("Config: -c / --config-file loads TOML options from a file. CLI flags");
    eprintln!("override file values. A bare name resolves under $XDG_CONFIG_HOME/brk/,");
    eprintln!("e.g. '-c long-break' → ~/.config/brk/long-break.toml. The default config");
    eprintln!("path ($XDG_CONFIG_HOME/brk/config.toml) is loaded automatically when");
    eprintln!("present. --save-config writes the CLI-supplied options to a new file");
    eprintln!("(refuses to overwrite) and exits.");
    eprintln!();
    eprintln!("Webhooks let an external HTTP POST end a break early. Each webhook pairs");
    eprintln!("a plaintext payload with a message; at break time one is picked at random");
    eprintln!("and only its payload (POSTed to http://127.0.0.1:<port>/) ends THIS break.");
    eprintln!("--webhook-port defaults to 8765. --webhook-cmd produces the list");
    eprintln!("dynamically (one 'payload: message' per line on stdout). Example:");
    eprintln!("  brk monitor --webhook 'drink-water:Drink some water' \\");
    eprintln!("              --webhook 'stand-up:Stand up and stretch'");
}
