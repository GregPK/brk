//! Wayland backend (skeleton).
//!
//! Not yet functional: [`idle_ms`](WaylandBackend::idle_ms) and
//! [`run_break`](WaylandBackend::run_break) return errors. This module exists
//! so the [`Backend`](super::Backend) seam has a second, selectable
//! implementation to grow into. Selection is gated (see [`super::select`]) so
//! X11 — which works under XWayland too — stays the default until this can
//! actually present a break.
//!
//! Intended implementation, niri first (Wayland has no portable input grab,
//! so the overlay/block tier is per-compositor; see README "Known limitations"):
//!   * idle    — `ext-idle-notify-v1` (event-driven idled/resumed), via
//!     `wayland-client` + `wayland-protocols`; replaces XScreenSaver polling.
//!   * overlay — a `wlr-layer-shell` surface on the overlay layer covering
//!     every output, rendering the existing [`crate::countdown::glyphs`] table
//!     to a `softbuffer` pixel buffer.
//!   * block   — layer-shell exclusive keyboard interactivity for the
//!     cooperative tier; an optional evdev `EVIOCGRAB` (`--hard-grab`) for a
//!     compositor-agnostic hard block.

use std::error::Error;

use crate::settings::Settings;

use super::{Backend, BreakSpec};

/// Uniform error for the not-yet-built operations, pointing at the escape
/// hatch so a user who lands here by accident knows what to do.
fn unimplemented(what: &str) -> Box<dyn Error> {
    format!(
        "the Wayland backend is not implemented yet ({what}); \
         run under X11/XWayland or set BRK_BACKEND=x11"
    )
    .into()
}

pub struct WaylandBackend {
    /// Escape-key description for the startup log. The Wayland keyboard (and
    /// thus whether the key resolves on the active layout) isn't open yet, so
    /// for now this is just the configured name.
    escape_label: String,
    // TODO: the wl_display connection, ext-idle-notify state, the layer-shell
    // surface, and optional evdev grab handles will live here.
}

impl WaylandBackend {
    pub fn new(settings: &Settings) -> Result<Self, Box<dyn Error>> {
        // TODO: connect to wl_display, bind ext-idle-notify + wlr-layer-shell
        // globals, and fail here with a clear message if the compositor is
        // missing either (e.g. GNOME has no layer-shell).
        let escape_label = if settings.escape.is_enabled() {
            settings.escape.key_name.clone()
        } else {
            "disabled".to_string()
        };
        Ok(Self { escape_label })
    }
}

impl Backend for WaylandBackend {
    fn idle_ms(&mut self) -> Result<u32, Box<dyn Error>> {
        // TODO: ext-idle-notify-v1. Either translate idled/resumed events into
        // a synthetic ms-since-input reading for ActivityCounter, or refactor
        // the counter to consume idle events directly.
        Err(unimplemented("idle sensing"))
    }

    fn run_break(&mut self, _spec: &BreakSpec) -> Result<(), Box<dyn Error>> {
        // TODO: present the layer-shell overlay, render the countdown, block
        // input for the duration, and return on timer/escape/webhook.
        Err(unimplemented("break overlay"))
    }

    fn escape_label(&self) -> &str {
        &self.escape_label
    }
}
