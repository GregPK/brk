//! Platform backend abstraction.
//!
//! `brk` needs three things from the windowing system: read how long the
//! user has been idle, present a fullscreen blocking break overlay, and
//! block input for the break's duration. On X11 these are the XScreenSaver
//! extension plus an X keyboard/pointer grab behind a fullscreen `xterm`
//! (see [`x11`]). A future Wayland backend would use `ext-idle-notify-v1`
//! and a layer-shell (or evdev) overlay.
//!
//! The monitor loop talks only to [`Backend`] and [`BreakSpec`], so it stays
//! free of any windowing-system specifics. `select` picks the right
//! implementation for the current session.

use std::env;
use std::error::Error;
use std::time::Duration;

use crate::config::Webhook;
use crate::settings::Settings;

mod wayland;
mod x11;

/// Platform-neutral parameters for a single break. The backend supplies
/// everything else (the escape key, the input block, the surface) from its
/// own state.
pub struct BreakSpec<'a> {
    pub duration: Duration,
    /// Whether the configured duration is visible and ends the break. A
    /// condition-only break may still fall back to it if its listener fails.
    pub show_timer: bool,
    /// Shell command for the suggested activity; empty string means "none".
    pub message_cmd: &'a str,
    pub reduced_motion: bool,
    /// The webhook selected for this break, if any.
    pub webhook: Option<&'a Webhook>,
    pub webhook_port: u16,
    pub webhook_bind: &'a str,
    /// Publish the effective break mode after listener setup has succeeded or
    /// fallen back. Arguments are `(timer_active, webhook_active)`.
    pub on_started: &'a dyn Fn(bool, bool) -> Result<(), Box<dyn Error>>,
    /// Publish a partial-completion update from the active webhook.
    pub on_progress: &'a dyn Fn(u8) -> Result<(), Box<dyn Error>>,
}

/// One windowing-system backend: idle sensing plus break presentation and
/// input blocking.
pub trait Backend {
    /// Milliseconds since the last user input (keyboard or pointer).
    fn idle_ms(&mut self) -> Result<u32, Box<dyn Error>>;

    /// Present one break: show the fullscreen countdown, block input, and
    /// return when the timer expires or the user escapes / a webhook fires.
    fn run_break(&mut self, spec: &BreakSpec) -> Result<(), Box<dyn Error>>;

    /// Human-readable description of the escape key as resolved on this
    /// backend, for the startup log line (e.g. `"F9"`, `"disabled"`, or
    /// `"F9 (not on this keymap — disabled)"`).
    fn escape_label(&self) -> &str;
}

/// Which backend implementation to run.
enum BackendKind {
    X11,
    Wayland,
}

/// Resolve the backend for this session. An explicit `BRK_BACKEND=x11|wayland`
/// always wins; otherwise we auto-detect.
///
/// Auto-detect deliberately stays on X11 even when `WAYLAND_DISPLAY` is set,
/// because the Wayland backend is still a stub and X11 works under XWayland.
/// Flip the `WAYLAND_DISPLAY` branch below to [`BackendKind::Wayland`] once
/// the Wayland backend can actually present a break.
fn desired_kind() -> BackendKind {
    match env::var("BRK_BACKEND").ok().as_deref() {
        Some("wayland") => return BackendKind::Wayland,
        Some("x11") => return BackendKind::X11,
        Some(other) if !other.trim().is_empty() => {
            eprintln!("brk: ignoring unknown BRK_BACKEND={other:?} (expected 'x11' or 'wayland')");
        }
        _ => {}
    }
    let _on_wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    BackendKind::X11
}

/// Construct the backend for the current session. See [`desired_kind`] for
/// the selection policy.
pub fn select(settings: &Settings) -> Result<Box<dyn Backend>, Box<dyn Error>> {
    match desired_kind() {
        BackendKind::Wayland => {
            eprintln!("brk: using the Wayland backend (experimental)");
            Ok(Box::new(wayland::WaylandBackend::new(settings)?))
        }
        BackendKind::X11 => Ok(Box::new(x11::X11Backend::new(settings)?)),
    }
}
