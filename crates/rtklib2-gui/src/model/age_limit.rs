//! The age limit of the receiver for corrections. With a limit of 0 the
//! receiver takes the corrections and does not use them. While the
//! corrections go to the receiver, the program reads this one setting and
//! never writes it.

use std::time::{Duration, Instant};

use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::cfg::{AckOutcome, Layer, ValGet, ValGetResult, keys};

use super::Model;
use crate::session::{ReadRequest, Request, RequestOutcome, RequestReport, Tag};

/// The time from one read to the next (start value, `untested`).
pub(crate) const AGE_LIMIT_PERIOD: Duration = Duration::from_secs(30);

/// Where the reads stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Read {
    /// A read goes out as soon as it can.
    #[default]
    Due,
    /// A read is under way, and when it was asked.
    Asking(Tag, Instant),
    /// A value came; when it was asked.
    Answered(Instant),
    /// The read was refused, or no value came: no further read.
    Stopped,
}

/// What the program knows of the age limit.
#[derive(Debug, Default)]
pub(super) struct AgeLimit {
    read: Read,
    /// The newest value that came is 0.
    zero: bool,
}

impl Model {
    /// One look between two frames: the read that is due at `now`.
    /// `forward`: the corrections go to the receiver.
    pub(crate) fn follow_age_limit(
        &mut self,
        forward: bool,
        now: Instant,
    ) -> Option<(Tag, Request)> {
        if !(forward && self.connected) {
            self.age_limit.zero = false;
            // A read under way keeps its tag, so that its report is still known.
            if !matches!(self.age_limit.read, Read::Asking(..)) {
                self.age_limit.read = Read::Due;
            }
            return None;
        }
        let due = match self.age_limit.read {
            Read::Due => true,
            Read::Answered(at) => now.saturating_duration_since(at) >= AGE_LIMIT_PERIOD,
            Read::Asking(..) | Read::Stopped => false,
        };
        // A request of the configuration view goes first.
        if !due || self.config.busy() {
            return None;
        }
        let tag = self.issue_tag();
        self.age_limit.read = Read::Asking(tag, now);
        let read = ReadRequest {
            layer: Layer::Ram,
            keys: vec![keys::NAVSPG_CONSTR_DGNSSTO.id],
        };
        Some((tag, Request::Read(read)))
    }

    /// Takes the report of the read of the age limit. `false` for any other
    /// report. It makes no status text.
    pub(super) fn on_age_limit_read(&mut self, report: &RequestReport) -> bool {
        let Read::Asking(tag, asked) = self.age_limit.read else {
            return false;
        };
        if tag != report.tag {
            return false;
        }
        let value = match &report.outcome {
            RequestOutcome::Read(ValGetResult {
                answer: Some(answer),
                outcome: AckOutcome::Acked,
            }) => answer
                .items
                .iter()
                .find(|(id, _)| *id == keys::NAVSPG_CONSTR_DGNSSTO.id)
                .map(|(_, raw)| raw.bits()),
            _ => None,
        };
        // After a missing answer the program does not ask again: a receiver
        // that is asked in vain can stop to answer.
        self.age_limit.read = value.map_or(Read::Stopped, |_| Read::Answered(asked));
        self.age_limit.zero = value == Some(0);
        true
    }

    /// Whether a UBX-ACK-NAK of the message `class` `id` is the refusal of the
    /// read under way. One request is open at a time.
    pub(super) fn refuses_age_limit_read(&self, class: u8, id: u8) -> bool {
        matches!(self.age_limit.read, Read::Asking(..))
            && (class, id) == (ValGet::CLASS, ValGet::ID)
    }

    /// Whether the receiver said that its age limit for corrections is 0. The
    /// value stays while the next read is under way.
    pub(crate) fn age_limit_is_zero(&self) -> bool {
        self.connected && self.age_limit.zero
    }
}
