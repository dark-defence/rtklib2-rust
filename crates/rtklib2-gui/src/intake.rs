//! The data path from bytes to messages: frames are cut from the bytes, each frame is
//! decoded and given to the live rtklib2 SPP session when one runs. It has no thread,
//! no port and no clock of its own, so every source of bytes can share it.

use std::time::Instant;

use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_formats::ubx::{FRAME_OVERHEAD, Frame, FrameReader, ReaderStats};

use crate::live_spp::{SppFeed, SppRun, SppUpdate};
use crate::message::Decoded;

/// Bytes in; decoded frames and the events of rtklib2 out.
pub(crate) struct Intake {
    reader: FrameReader,
    /// The counts of the readers before this one.
    before: ReaderStats,
    /// The bytes of the frames given back, by all readers.
    framed: u64,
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
            before: ReaderStats::default(),
            framed: 0,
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
        let frame = self.next_frame()?;
        self.feed(&frame);
        let decoded = Decoded::from_frame(&frame);
        Some((frame, decoded))
    }

    /// The next complete frame, which the SPP session has not seen. Give it to
    /// [`Intake::feed`] when it is taken.
    pub(crate) fn next_frame(&mut self) -> Option<Frame> {
        let frame = self.reader.next_frame()?;
        self.framed += frame_len(&frame);
        Some(frame)
    }

    /// Gives a frame of [`Intake::next_frame`] to the SPP session.
    pub(crate) fn feed(&mut self, frame: &Frame) {
        if let Some(feed) = self.spp.as_mut() {
            feed.push_frame(frame);
        }
    }

    /// The place in the stream right after the last frame given back: a new reader
    /// that gets the bytes from there gives the frames that follow.
    pub(crate) fn place(&self) -> u64 {
        self.counters().1.skipped_bytes + self.framed
    }

    /// The bytes that were pushed.
    pub(crate) fn pushed(&self) -> u64 {
        self.bytes_read
    }

    /// A copy that goes on from [`Intake::place`] with no byte of the stream in it: its
    /// next bytes are those from that place.
    pub(crate) fn cut(&self) -> Intake {
        Intake {
            reader: FrameReader::new(),
            before: self.counters().1,
            framed: self.framed,
            bytes_read: self.place(),
            spp: self.spp.clone(),
        }
    }

    /// Starts the live SPP session of `run` with an empty store; a running one is dropped.
    pub(crate) fn start_spp(&mut self, run: SppRun) {
        self.spp = Some(SppFeed::new(run));
    }

    /// The live SPP session goes on as `run`, with its navigation data. Without a
    /// session, with a stopped one or with one of the other kind, a new session starts.
    pub(crate) fn change_spp(&mut self, run: SppRun) {
        match self.spp.as_mut() {
            Some(feed) if !feed.is_stopped() && feed.keeps(run) => feed.change(run),
            _ => self.start_spp(run),
        }
    }

    /// Gives the messages of a caster connection to the live session, when it uses
    /// them.
    pub(crate) fn push_base(&mut self, connection: u32, frames: &[Rtcm3Frame]) {
        if let Some(feed) = self.spp.as_mut() {
            feed.push_base(connection, frames);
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
        let mut stats = self.reader.stats();
        stats.frames += self.before.frames;
        stats.bad_checksums += self.before.bad_checksums;
        stats.too_long += self.before.too_long;
        stats.skipped_bytes += self.before.skipped_bytes;
        (self.bytes_read, stats)
    }
}

/// The bytes of `frame` in the stream.
pub(crate) fn frame_len(frame: &Frame) -> u64 {
    (FRAME_OVERHEAD + frame.payload().len()) as u64
}

#[cfg(test)]
pub(crate) mod tests;
