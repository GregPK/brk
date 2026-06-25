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

use std::error::Error;
use std::time::Duration;

use crate::config::Webhook;
use crate::settings::Settings;

mod x11;

/// Platform-neutral parameters for a single break. The backend supplies
/// everything else (the escape key, the input block, the surface) from its
/// own state.
pub struct BreakSpec<'a> {
    pub duration: Duration,
    /// Shell command for the message line; empty string means "none".
    pub message_cmd: &'a str,
    /// The webhook selected for this break, if any.
    pub webhook: Option<&'a Webhook>,
    pub webhook_port: u16,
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

/// Construct the backend for the current session. Today this is always the
/// X11 backend; a Wayland backend will slot in here behind a
/// `WAYLAND_DISPLAY` check.
pub fn select(settings: &Settings) -> Result<Box<dyn Backend>, Box<dyn Error>> {
    Ok(Box::new(x11::X11Backend::new(settings)?))
}
