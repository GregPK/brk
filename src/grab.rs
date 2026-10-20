use std::error::Error;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, EventMask, GrabMode, GrabStatus, Window};
use x11rb::CURRENT_TIME;

pub struct GrabGuard<'a, C: Connection> {
    conn: &'a C,
}

impl<'a, C: Connection> Drop for GrabGuard<'a, C> {
    fn drop(&mut self) {
        let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        let _ = self.conn.flush();
    }
}

pub fn grab_all<C: Connection>(conn: &C, root: Window) -> Result<GrabGuard<'_, C>, Box<dyn Error>> {
    let kb = conn
        .grab_keyboard(false, root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?
        .reply()?;
    if kb.status != GrabStatus::SUCCESS {
        return Err(format!("grab_keyboard failed: {:?}", kb.status).into());
    }

    let event_mask =
        EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
    let pt = conn
        .grab_pointer(
            false,
            root,
            event_mask,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            CURRENT_TIME,
        )?
        .reply()?;
    if pt.status != GrabStatus::SUCCESS {
        let _ = conn.ungrab_keyboard(CURRENT_TIME);
        return Err(format!("grab_pointer failed: {:?}", pt.status).into());
    }

    Ok(GrabGuard { conn })
}
