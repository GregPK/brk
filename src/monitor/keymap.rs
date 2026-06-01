//! X11 key name → keysym mapping + per-server keysym → keycode lookup.

use std::error::Error;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt;
use x11rb::rust_connection::RustConnection;

/// XK_space; X11 keysym value for the spacebar.
pub const XK_SPACE: u32 = 0x20;

/// Maps a human key name (e.g. "F9", "Escape") to its X11 keysym.
/// Covers function keys and a handful of common non-printing keys —
/// enough for a fallback/escape key. Returns None for unknown names.
pub fn keysym_for_key_name(name: &str) -> Option<u32> {
    let upper = name.trim().to_ascii_uppercase();
    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=35).contains(&n) {
                return Some(0xFFBE + (n - 1)); // XK_F1 = 0xFFBE
            }
        }
    }
    Some(match upper.as_str() {
        "ESCAPE" | "ESC" => 0xFF1B,
        "PAUSE" => 0xFF13,
        "SCROLLLOCK" | "SCROLL_LOCK" => 0xFF14,
        "PRINT" | "PRINTSCREEN" | "SYSREQ" => 0xFF61,
        "INSERT" | "INS" => 0xFF63,
        "HOME" => 0xFF50,
        "END" => 0xFF57,
        "PAGEUP" | "PRIOR" => 0xFF55,
        "PAGEDOWN" | "NEXT" => 0xFF56,
        "MENU" => 0xFF67,
        "SPACE" => XK_SPACE,
        _ => return None,
    })
}

/// Returns the keycode whose first column matches `keysym` on this server's
/// keymap, or None if no key produces that keysym at the unmodified level.
pub fn lookup_keycode(conn: &RustConnection, keysym: u32) -> Result<Option<u8>, Box<dyn Error>> {
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let max_kc = setup.max_keycode;
    let count = max_kc - min_kc + 1;
    let mapping = conn.get_keyboard_mapping(min_kc, count)?.reply()?;
    let stride = mapping.keysyms_per_keycode as usize;
    if stride == 0 {
        return Ok(None);
    }
    for i in 0..count as usize {
        if mapping.keysyms.get(i * stride).copied() == Some(keysym) {
            return Ok(Some(min_kc + i as u8));
        }
    }
    Ok(None)
}
