//! Wire protocol between the monitor (writer) and the countdown subprocess
//! (reader) over the FIFO at `/tmp/brk-flash-<pid>`.
//!
//! Most events are a single-byte tag. Progress is encoded as `P` followed by
//! one byte containing a percentage, so the decoder keeps a tiny amount of
//! framing state in case a FIFO read ends between those bytes.

use std::io::{self, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorEvent {
    /// Any input that's not a known shortcut — flash the "input blocked" line.
    Flash,
    /// The user pressed SPACE; the countdown should re-run --message-cmd.
    RefreshMessage,
    /// A matching webhook reported partial completion.
    Progress(u8),
}

impl MonitorEvent {
    pub fn write_to(self, writer: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Flash => writer.write_all(b"."),
            Self::RefreshMessage => writer.write_all(b"R"),
            Self::Progress(percent) => writer.write_all(&[b'P', percent.min(100)]),
        }
    }
}

#[derive(Debug, Default)]
pub struct MonitorEventDecoder {
    awaiting_progress: bool,
}

impl MonitorEventDecoder {
    pub fn decode(&mut self, byte: u8) -> Option<MonitorEvent> {
        if self.awaiting_progress {
            self.awaiting_progress = false;
            return (byte <= 100).then_some(MonitorEvent::Progress(byte));
        }

        match byte {
            b'.' => Some(MonitorEvent::Flash),
            b'R' => Some(MonitorEvent::RefreshMessage),
            b'P' => {
                self.awaiting_progress = true;
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for event in [
            MonitorEvent::Flash,
            MonitorEvent::RefreshMessage,
            MonitorEvent::Progress(42),
        ] {
            let mut encoded = Vec::new();
            event.write_to(&mut encoded).unwrap();
            let mut decoder = MonitorEventDecoder::default();
            let decoded = encoded
                .into_iter()
                .filter_map(|byte| decoder.decode(byte))
                .collect::<Vec<_>>();
            assert_eq!(decoded, vec![event]);
        }
    }

    #[test]
    fn unknown_byte_is_none() {
        let mut decoder = MonitorEventDecoder::default();
        assert_eq!(decoder.decode(b'x'), None);
        assert_eq!(decoder.decode(0), None);
        assert_eq!(decoder.decode(0xff), None);
    }

    #[test]
    fn progress_can_span_reads() {
        let mut decoder = MonitorEventDecoder::default();
        assert_eq!(decoder.decode(b'P'), None);
        assert_eq!(decoder.decode(73), Some(MonitorEvent::Progress(73)));
    }

    #[test]
    fn invalid_progress_is_discarded_without_losing_framing() {
        let mut decoder = MonitorEventDecoder::default();
        assert_eq!(decoder.decode(b'P'), None);
        assert_eq!(decoder.decode(101), None);
        assert_eq!(decoder.decode(b'R'), Some(MonitorEvent::RefreshMessage));
    }
}
