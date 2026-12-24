//! The data path from bytes to messages: frames are cut from the bytes, each frame is
//! decoded and given to the live rtklib2 SPP session when one runs. It has no thread,
//! no port and no clock of its own, so every source of bytes can share it.

use std::time::Instant;

use rtklib2_formats::ubx::{Frame, FrameReader, ReaderStats};

use crate::live_spp::{SppFeed, SppRun, SppUpdate};
use crate::message::Decoded;

/// Bytes in; decoded frames and the events of rtklib2 out.
pub(crate) struct Intake {
    reader: FrameReader,
    bytes_read: u64,
    /// The live SPP session; `None` while it is off. It gets every frame and writes
    /// nothing.
    pub(crate) spp: Option<SppFeed>,
}

impl Intake {
    /// An intake with no data and no SPP session.
    pub(crate) fn new() -> Intake {
        Intake {
            reader: FrameReader::new(),
            bytes_read: 0,
            spp: None,
        }
    }

    /// Takes the next bytes. Then call [`Intake::next`] until it gives `None`.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.bytes_read += bytes.len() as u64;
        self.reader.push(bytes);
    }

    /// The next complete frame and what it decodes to. The SPP session gets the frame
    /// before this function returns.
    pub(crate) fn next(&mut self) -> Option<(Frame, Decoded)> {
        let frame = self.reader.next_frame()?;
        if let Some(feed) = self.spp.as_mut() {
            feed.push_frame(&frame);
        }
        let decoded = Decoded::from_frame(&frame);
        Some((frame, decoded))
    }

    /// Starts the live SPP session of `run` with an empty store; a running one is dropped.
    pub(crate) fn start_spp(&mut self, run: SppRun) {
        self.spp = Some(SppFeed::new(run));
    }

    /// The live SPP session goes on as `run`, with its navigation data. Without a
    /// session, or with a stopped one, a new session starts.
    pub(crate) fn change_spp(&mut self, run: SppRun) {
        match self.spp.as_mut() {
            Some(feed) if !feed.is_stopped() => feed.change(run),
            _ => self.start_spp(run),
        }
    }

    /// Drops the live SPP session.
    pub(crate) fn stop_spp(&mut self) {
        self.spp = None;
    }

    /// What the SPP session says about the frames since the last call; `arrived` is
    /// the time of those frames.
    pub(crate) fn take_spp_update(&mut self, arrived: Instant) -> Option<SppUpdate> {
        self.spp.as_mut()?.take_update(arrived)
    }

    /// The bytes read and the counters of the frame reader.
    pub(crate) fn counters(&self) -> (u64, ReaderStats) {
        (self.bytes_read, self.reader.stats())
    }
}

#[cfg(test)]
pub(crate) mod tests;
