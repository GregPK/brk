# Repository Guidelines

## Project Structure & Module Organization

`brk` is a single Rust 2021 binary crate. `src/main.rs` defines the `monitor` and internal `countdown` subcommands. Core configuration lives in `src/config.rs` and `src/settings.rs`; command execution, IPC, input grabbing, and webhooks are isolated in their similarly named modules. `src/monitor/` contains the activity state machine, blackout rules, key mapping, and break orchestration. Terminal rendering is under `src/countdown/`. Platform-specific code belongs in `src/backend/`: X11 is the working default, while Wayland remains experimental. Unit tests are colocated with implementation files in `#[cfg(test)]` modules. There is currently no separate assets directory.

## Build, Test, and Development Commands

- `cargo build` compiles a debug binary for local iteration.
- `cargo run -- monitor --idle-reset-secs 10 --activity-secs 20 --break-secs 10` runs a short manual verification cycle.
- `cargo test` runs all colocated unit tests.
- `cargo fmt --check` verifies standard Rust formatting; run `cargo fmt` to apply it.
- `cargo clippy --all-targets --all-features -- -D warnings` catches lint issues and treats warnings as failures.
- `cargo build --release` produces the optimized, stripped binary at `target/release/brk`.

X11 runtime checks require an X server, `xterm`, and the XScreenSaver extension. Force the incomplete Wayland backend only for focused development with `BRK_BACKEND=wayland`.

## Coding Style & Naming Conventions

Use rustfmt defaults (four-space indentation) and keep code warning-free under Clippy. Follow Rust conventions: `snake_case` for modules, functions, and variables; `CamelCase` for structs, enums, and traits; `SCREAMING_SNAKE_CASE` for constants. Keep platform-independent logic behind the `Backend` trait and platform details inside the relevant backend module. Prefer small state-machine functions that can be tested without a display server.

## Testing Guidelines

Add focused `#[test]` cases beside changed logic, using descriptive snake-case names. Cover normal behavior, boundary values, malformed configuration, and overnight time windows where relevant. Run `cargo test`, formatting, and Clippy before submitting. For display or input-grab changes, also document the manual X11 verification performed.

## Commit & Pull Request Guidelines

Recent commits use concise, imperative subjects such as `Extract ActivityCounter state machine for unit testing`; follow that style and keep each commit scoped to one concern. Pull requests should explain the user-visible effect, note test commands run, and link related issues. Include terminal output or screenshots when countdown rendering changes, and clearly flag X11/Wayland behavior differences and configuration compatibility concerns.
