//! Wire protocol between the monitor (writer) and the countdown subprocess
//! (reader) over the FIFO at `/tmp/brk-flash-<pid>`.
//!
//! Today each event is a single-byte tag. The encoding is centralized here
//! so both sides agree on the same alphabet and so adding a new event type
//! later only touches one file.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorEvent {
    /// Any input that's not a known shortcut — flash the "input blocked" line.
    Flash,
    /// The user pressed SPACE; the countdown should re-run --message-cmd.
    RefreshMessage,
}

impl MonitorEvent {
    pub fn encode(self) -> u8 {
        match self {
            Self::Flash => b'.',
            Self::RefreshMessage => b'R',
        }
    }

    pub fn decode(byte: u8) -> Option<Self> {
        match byte {
            b'.' => Some(Self::Flash),
            b'R' => Some(Self::RefreshMessage),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for ev in [MonitorEvent::Flash, MonitorEvent::RefreshMessage] {
            assert_eq!(MonitorEvent::decode(ev.encode()), Some(ev));
        }
    }

    #[test]
    fn unknown_byte_is_none() {
        assert_eq!(MonitorEvent::decode(b'x'), None);
        assert_eq!(MonitorEvent::decode(0), None);
        assert_eq!(MonitorEvent::decode(0xff), None);
    }
}
