//! X11 backend: XScreenSaver idle polling plus an X keyboard/pointer grab
//! behind a fullscreen `xterm` countdown. This is the original (and so far
//! only) implementation; everything X11-specific that the monitor loop used
//! to touch directly now lives behind this type.
//!
//! The break-overlay machinery still lives in [`crate::monitor::break_run`]
//! and the keymap helpers in [`crate::monitor::keymap`]; those are
//! X11-specific and will migrate under this module when a second backend
//! lands, but are left in place for now to keep this seam a pure refactor.

use std::error::Error;

use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as ScreensaverExt;
use x11rb::protocol::xproto::Window;
use x11rb::rust_connection::RustConnection;

use crate::monitor::break_run::{run_break, BreakContext};
use crate::monitor::keymap::{lookup_keycode, XK_SPACE};
use crate::settings::Settings;

use super::{Backend, BreakSpec};

pub struct X11Backend {
    conn: RustConnection,
    root: Window,
    space_keycode: Option<u8>,
    escape_keycode: Option<u8>,
    /// Key name handed to the countdown UI, present only when the escape key
    /// actually resolved on this keymap.
    escape_hint: Option<String>,
    /// Cached startup-log description; see [`Backend::escape_label`].
    escape_label: String,
}

impl X11Backend {
    pub fn new(settings: &Settings) -> Result<Self, Box<dyn Error>> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen_num].root;

        // Confirm the XScreenSaver extension is present before we rely on it.
        let _ = conn.screensaver_query_version(1, 0)?.reply()?;

        let space_keycode = lookup_keycode(&conn, XK_SPACE)?;
        let escape_keycode = match settings.escape.keysym {
            Some(sym) => lookup_keycode(&conn, sym)?,
            None => None,
        };

        let escape_label = if !settings.escape.is_enabled() {
            "disabled".to_string()
        } else if escape_keycode.is_some() {
            settings.escape.key_name.clone()
        } else {
            format!(
                "{} (not on this keymap — disabled)",
                settings.escape.key_name
            )
        };

        let escape_hint = escape_keycode
            .as_ref()
            .map(|_| settings.escape.key_name.clone());

        Ok(Self {
            conn,
            root,
            space_keycode,
            escape_keycode,
            escape_hint,
            escape_label,
        })
    }
}

impl Backend for X11Backend {
    fn idle_ms(&mut self) -> Result<u32, Box<dyn Error>> {
        let info = self.conn.screensaver_query_info(self.root)?.reply()?;
        Ok(info.ms_since_user_input)
    }

    fn run_break(&mut self, spec: &BreakSpec) -> Result<(), Box<dyn Error>> {
        run_break(BreakContext {
            conn: &self.conn,
            root: self.root,
            duration: spec.duration,
            show_timer: spec.show_timer,
            message_cmd: spec.message_cmd,
            reduced_motion: spec.reduced_motion,
            space_keycode: self.space_keycode,
            escape_keycode: self.escape_keycode,
            escape_hint: self.escape_hint.as_deref(),
            webhook: spec.webhook,
            webhook_port: spec.webhook_port,
            webhook_bind: spec.webhook_bind,
            on_started: spec.on_started,
            on_progress: spec.on_progress,
        })
    }

    fn escape_label(&self) -> &str {
        &self.escape_label
    }
}
