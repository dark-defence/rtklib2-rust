//! One decoder from UBX bytes to observation epochs and navigation data.
//!
//! [`UbxDecoder`] is the one owner of the routing of a UBX log or stream: frames from
//! [`FrameReader`], RXM-RAWX to [`RawxDecoder`] (an epoch), RXM-SFRBX to [`SfrbxDecoder`]
//! with the time of the last epoch (navigation data). The session of `rtklib2-stream`
//! uses it; the converter is to use it. It does no input or output and uses only `core`
//! and `alloc`.
//!
//! # Routing
//!
//! * RAWX: a payload that does not decode counts in [`DecoderStats::bad_messages`]. A
//!   message that gives no epoch (week 0, a time that is not valid) counts in
//!   [`DecoderStats::rawx_without_epoch`]. An epoch gives [`RawEvent::Epoch`].
//! * SFRBX: a payload that does not decode counts in `bad_messages`. Before the first
//!   epoch the message waits (at most [`EARLY_SUBFRAME_LIMIT`] messages; when the queue
//!   is full the oldest message is dropped and [`DecoderStats::dropped_subframes`] counts
//!   it). The waiting messages are decoded, in order, with the time of the first epoch;
//!   their events come before the epoch event. Later messages are decoded with the time
//!   of the last epoch. A decoder error counts in `bad_messages`.
//! * Every other frame is ignored.
//!
//! # C and the known differences
//!
//! C: `input_ubxf` (`src/rcv/ublox.c:1466`) syncs on the frame start, reads the frame and
//! calls `decode_ubx`; [`FrameReader`] does this work on the bytes. The GLONASS channel
//! comes from the RAWX messages (`src/rcv/ublox.c:472-474`), see
//! [`RawxDecoder::glonass_channel`].
//!
//! * KD-UD1 SFRBX before first RAWX epoch waits (KD-UD2), then is decoded in order with
//!   time of first epoch; its events come just before that epoch event. C decodes at once
//!   with `raw->time`. `convbin` pass: set at file open to `str->tstart`
//!   (`src/convrnx.c:1357`, `:1402`, `:322`), time of first message with time in scan
//!   pass (`:298-300`); without `-ts` time of first epoch, as here, when no NAV-SOL,
//!   NAV-TIME or TRK message comes first (`src/rcv/ublox.c:563`, `582`, `722`, `837`);
//!   with `-ts` can be `ts` - 1 s (`src/convrnx.c:1325`). `rtksvr`: 0 until first message
//!   with time (`init_raw`, `src/rtksvr.c:987`, `src/rcvraw.c:1312`; RAWX sets it,
//!   `src/rcv/ublox.c:544`). C GPS LNAV week reads no `raw->time` (`adjgpsweek`, computer
//!   clock, `src/rcvraw.c:1084`). Values that C takes from `raw->time` can differ in
//!   these cases (`rtksvr`; `convbin` with `-ts` or with such a message first): GLONASS
//!   `tof` (`src/rcv/ublox.c:1146`), UTC week (`adj_utcweek`, `src/rcv/ublox.c:880`).
//! * KD-UD2 Queue of KD-UD1 holds at most [`EARLY_SUBFRAME_LIMIT`] messages. Full queue:
//!   oldest message dropped, counted in [`DecoderStats::dropped_subframes`]. C has no
//!   queue, drops nothing. Test oracle `decode_ubx_log` has no limit.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;

use super::rawx::{Rawx, RawxDecoder};
use super::sfrbx::{Sfrbx, SfrbxDecoder};
use super::{Frame, FrameReader, ReaderStats};
use crate::raw::{RawDecoder, RawEvent};

/// The most SFRBX messages that wait for the first epoch (rule D5 of the task RR-33). When
/// the queue is full the oldest message is dropped. A start value that is not tested on a
/// receiver: a receiver that sends SFRBX and no RAWX must not make the memory grow
/// without end.
pub const EARLY_SUBFRAME_LIMIT: usize = 1 << 8;

/// Counters of a [`UbxDecoder`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecoderStats {
    /// Counters of the reader of `push_bytes` (zero when only `push_frame` is used).
    pub reader: ReaderStats,
    /// RAWX or SFRBX messages whose payload does not decode, and SFRBX messages that the
    /// navigation decoder rejects.
    pub bad_messages: u64,
    /// RAWX messages that give no epoch (week 0, a time that is not valid).
    pub rawx_without_epoch: u64,
    /// SFRBX messages before the first epoch that were dropped (the queue was full).
    pub dropped_subframes: u64,
}

/// The decoder of a UBX log or stream. See the module documentation.
#[derive(Debug)]
pub struct UbxDecoder {
    reader: FrameReader,
    rawx: RawxDecoder,
    sfrbx: SfrbxDecoder,
    /// The time of the last epoch; `None` until the first epoch.
    last_time: Option<Time>,
    /// The SFRBX messages that wait for the first epoch.
    waiting: VecDeque<Sfrbx>,
    stats: DecoderStats,
}

impl Default for UbxDecoder {
    fn default() -> Self {
        UbxDecoder::new()
    }
}

impl UbxDecoder {
    /// A decoder with no state.
    pub fn new() -> UbxDecoder {
        UbxDecoder {
            reader: FrameReader::new(),
            rawx: RawxDecoder::new(),
            sfrbx: SfrbxDecoder::new(),
            last_time: None,
            waiting: VecDeque::new(),
            stats: DecoderStats::default(),
        }
    }

    /// Appends the events of one frame to `out`. For a caller that cuts the frames itself.
    /// This is the one place of the routing; `push_bytes` calls it.
    pub fn push_frame(&mut self, frame: &Frame, out: &mut Vec<RawEvent>) {
        if let Some(decoded) = frame.decode::<Rawx>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(rawx) => match self.rawx.decode(&rawx) {
                    None => self.stats.rawx_without_epoch += 1,
                    Some(epoch) => self.take_epoch(epoch, out),
                },
            }
        } else if let Some(decoded) = frame.decode::<Sfrbx>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(sfrbx) => match self.last_time {
                    Some(time) => self.decode_sfrbx(&sfrbx, time, out),
                    None => self.wait(sfrbx),
                },
            }
        }
    }

    /// The counters of the decoder.
    pub fn stats(&self) -> DecoderStats {
        DecoderStats {
            reader: self.reader.stats(),
            ..self.stats
        }
    }

    /// Puts an SFRBX message in the waiting queue; the oldest message goes when it is full.
    fn wait(&mut self, sfrbx: Sfrbx) {
        if self.waiting.len() >= EARLY_SUBFRAME_LIMIT {
            self.waiting.pop_front();
            self.stats.dropped_subframes += 1;
        }
        self.waiting.push_back(sfrbx);
    }

    /// An epoch from the RAWX decoder: at the first one, the waiting messages are decoded
    /// with its time; then the epoch event follows.
    fn take_epoch(&mut self, epoch: ObsEpoch, out: &mut Vec<RawEvent>) {
        if self.last_time.is_none() {
            let waiting = core::mem::take(&mut self.waiting);
            for sfrbx in &waiting {
                self.decode_sfrbx(sfrbx, epoch.time, out);
            }
        }
        self.last_time = Some(epoch.time);
        out.push(RawEvent::Epoch(epoch));
    }

    /// Decodes one SFRBX message with `time` and appends the event.
    fn decode_sfrbx(&mut self, sfrbx: &Sfrbx, time: Time, out: &mut Vec<RawEvent>) {
        match self.sfrbx.decode(sfrbx, time) {
            Ok(Some(event)) => out.push(RawEvent::Navigation(event)),
            Ok(None) => {}
            Err(_) => self.stats.bad_messages += 1,
        }
    }
}

impl RawDecoder for UbxDecoder {
    fn push_bytes(&mut self, bytes: &[u8], out: &mut Vec<RawEvent>) {
        self.reader.push(bytes);
        while let Some(frame) = self.reader.next_frame() {
            self.push_frame(&frame, out);
        }
    }

    fn glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        self.rawx.glonass_channel(satellite).map(i32::from)
    }
}
