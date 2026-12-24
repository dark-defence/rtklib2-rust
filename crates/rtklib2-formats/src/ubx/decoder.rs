// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// Copyright (C) 2014 by T.SUZUKI. BSD 2-Clause license, see LICENSE.

//! One decoder from UBX bytes to observation epochs and navigation data.
//!
//! [`UbxDecoder`] is the one owner of the routing of a UBX log or stream: frames from
//! [`FrameReader`], RXM-RAWX to [`RawxDecoder`] and RXM-RAW to [`RxmRaw`] (an epoch),
//! RXM-SFRBX to [`SfrbxDecoder`] with the last time, of an epoch or of a NAV-SOL or
//! NAV-TIMEGPS message (navigation data), GPS RXM-SFRB the same way as an SFRBX message,
//! SBAS RXM-SFRB as an SBAS message. TIM-TM2 gives a time mark. The session of
//! `rtklib2-stream` uses it. It does no input or output and uses only `core` and `alloc`.
//!
//! Emitted epochs use
//! [`CodeSelection::decoder_slots`](rtklib2_core::obs::CodeSelection::decoder_slots).
//! Raw signals stay available; positioning reads final primary decoder records only.
//! Caller can set epoch `code_selection` to `None` for explicit best-code behavior.
//!
//! # Routing
//!
//! * RAWX: a payload that does not decode counts in [`DecoderStats::bad_messages`]. A
//!   message that gives no epoch (week 0, a time that is not valid) counts in
//!   [`DecoderStats::rawx_without_epoch`]. An epoch gives [`RawEvent::Epoch`].
//! * SFRBX: a payload that does not decode counts in `bad_messages`. Before the first
//!   time, when no time is set (KD-UD1), the message waits (at most
//!   [`EARLY_SUBFRAME_LIMIT`] messages; when the queue is full the oldest message is
//!   dropped and [`DecoderStats::dropped_subframes`] counts it). The waiting messages are
//!   decoded, in order, with the first time; their events come out with the frame that
//!   gives it, before its epoch event. Later messages are decoded with the last time. A
//!   decoder error counts in `bad_messages`.
//! * RXM-RAW: a payload that does not decode counts in [`DecoderStats::bad_messages`]. A
//!   message that gives no epoch (week 0, a time that is not valid) counts in
//!   [`DecoderStats::rxm_raw_without_epoch`]. An epoch gives [`RawEvent::Epoch`].
//! * RXM-SFRB: a payload that does not decode, or a PRN with no satellite, counts in
//!   `bad_messages`. GPS: the subframe goes as an SFRBX message (low 24 bits of each word).
//!   SBAS: decoded with the last time (KD-UD1), else waits for the first time as an SFRBX
//!   message; a message whose CRC does not match counts in `bad_messages` (RTKLIB-EX gives
//!   no message).
//! * NAV-SOL and NAV-TIMEGPS: a payload that does not decode counts in `bad_messages`
//!   (KD-NT1 of [`super::nav_time`]). A message with a valid time (both validity bits of
//!   the flags set) makes it the last time; at the first time the waiting messages are
//!   decoded with it. The message gives no event.
//! * TIM-TM2: a payload that does not decode counts in `bad_messages` (KD-TM1 of
//!   [`super::tim`]). Else [`RawEvent::TimeMark`] at once, also before the first time:
//!   it needs no time.
//! * Every other frame is ignored.
//!
//! # Known differences from C
//!
//! RTKLIB-EX syncs on the frame start, reads the frame and decodes it; [`FrameReader`]
//! does this work on bytes, with rejected-frame search difference KD-UF1 of
//! [`crate::ubx`]. The GLONASS channel comes from RAWX messages, see
//! [`RawxDecoder::glonass_channel`].
//!
//! * KD-UD1 SFRBX or RXM-SFRB (GPS or SBAS) before the first time (an epoch of RAWX or
//!   RXM-RAW, or a NAV-SOL or NAV-TIMEGPS message with a valid time) waits (KD-UD2), then
//!   is decoded in order with that time; its events come out with the frame that gives
//!   it. RTKLIB-EX decodes at once with the time of its decoder. The converter gives the
//!   decoder the time of its stream at each file open when the stream has one, as
//!   RTKLIB-EX does; in the conversion pass of RTKLIB-EX that is the time of the stream
//!   after the first message of the scan pass that has a time; with `-ts` the stream
//!   starts at `ts` - 1 s, so the stream time is `ts` - 1 s unless that first message is
//!   an epoch. So there no message waits and the time is the one of RTKLIB-EX, when the
//!   scan pass gives the stream a time. When it gives none (no `-ts`, no epoch, and no
//!   navigation data after the first NAV-SOL or NAV-TIMEGPS message with a valid time),
//!   the messages wait in the conversion pass too and come out only at such a NAV
//!   message, with its time; with none they never come out. RTKLIB-EX decodes them at
//!   once with its stream time (0 here, or the NAV time after a frame of KD-CI1 of
//!   `convert/input.rs`): it writes their records, with other GLONASS `tof` and SFRBX
//!   SBAS times, and at the time 0 gives no SBAS message of RXM-SFRB. In a live session
//!   the time of RTKLIB-EX is 0 until the first message with a time (a RAWX or RXM-RAW
//!   epoch, or a NAV-SOL or NAV-TIMEGPS message with a valid time); while it is 0,
//!   RTKLIB-EX gives no SBAS message of RXM-SFRB. It also moves the time in the TRK
//!   frames; this decoder reads none of them, so a later message keeps the last time. The
//!   GPS LNAV week of RTKLIB-EX is read with the computer clock, not with that time.
//!   Values that RTKLIB-EX takes from its decoder time can differ in a live session and
//!   after such a TRK frame, also between two epochs: GLONASS `tof`, the UTC week, and
//!   the SBAS week and time of week. RTKLIB-EX cuts the SBAS time to whole seconds (the
//!   time plus 0.025 s for RXM-SFRB, the time minus 1 s for RXM-SFRBX), so a TRK time
//!   that cuts to another second than the last time moves the time of week by 1 s; in the
//!   converter that is the time of week of the SBAS log line and the `tof` of the SBAS
//!   record. `str2str` starts with no UBX time too. Early subframes use this queue rule.
//! * KD-UD2 Queue of KD-UD1 holds at most [`EARLY_SUBFRAME_LIMIT`] messages. Full queue:
//!   oldest message dropped, counted in [`DecoderStats::dropped_subframes`]. C has no
//!   queue, drops nothing. Test oracle `decode_ubx_log` has no limit.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::nav_time::{NavSol, NavTimeGps};
use super::rawx::{CodeChoice, Rawx, RawxDecoder};
use super::rxm_raw::RxmRaw;
use super::rxm_sfrb::RxmSfrb;
use super::sfrbx::{Sfrbx, SfrbxDecoder};
use super::tim::TimTm2;
use super::{Frame, FrameReader, ReaderStats};
use crate::navmsg::{GalileoIonosphere, NavEvent};
use crate::raw::{RawDecoder, RawEvent};

/// The most SFRBX and RXM-SFRB messages that wait for the first time. When the queue is
/// full the oldest message is dropped. A start value that is not tested on a receiver: a
/// receiver that sends SFRBX and no RAWX must not make the memory grow without end.
pub const EARLY_SUBFRAME_LIMIT: usize = 1 << 8;

/// Counters of a [`UbxDecoder`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecoderStats {
    /// Counters of the reader of `push_bytes` (zero when only `push_frame` is used).
    pub reader: ReaderStats,
    /// RAWX, SFRBX, RXM-RAW, RXM-SFRB, NAV-SOL, NAV-TIMEGPS or TIM-TM2 messages whose
    /// payload does not decode, RXM-SFRB messages of a PRN with no satellite, SBAS
    /// RXM-SFRB messages whose CRC does not match, and subframes that the navigation
    /// decoder rejects.
    pub bad_messages: u64,
    /// RAWX messages that give no epoch (week 0, a time that is not valid).
    pub rawx_without_epoch: u64,
    /// SFRBX and RXM-SFRB messages that waited for the first time and were dropped (the
    /// queue was full).
    pub dropped_subframes: u64,
    /// RXM-RAW messages that give no epoch (week 0, a time that is not valid).
    pub rxm_raw_without_epoch: u64,
}

/// A message that waits for the first time.
#[derive(Clone, Debug)]
enum Waiting {
    /// An SFRBX message, or a GPS RXM-SFRB message as one.
    Sfrbx(Sfrbx),
    /// An RXM-SFRB message of an SBAS PRN.
    SbasSfrb(RxmSfrb),
}

/// The decoder of a UBX log or stream. See the module documentation.
///
/// A clone is independent: what one of the two takes does not reach the other.
#[derive(Clone, Debug)]
pub struct UbxDecoder {
    reader: FrameReader,
    rawx: RawxDecoder,
    sfrbx: SfrbxDecoder,
    /// The last time: of the last epoch, of the last NAV-SOL or NAV-TIMEGPS message
    /// with a valid time, or of `set_time`; `None`: no time yet, so SFRBX and RXM-SFRB
    /// messages wait.
    last_time: Option<Time>,
    /// The SFRBX and RXM-SFRB messages that wait for the first time.
    waiting: VecDeque<Waiting>,
    stats: DecoderStats,
}

impl Default for UbxDecoder {
    fn default() -> Self {
        UbxDecoder::new()
    }
}

impl UbxDecoder {
    /// A decoder with no state. RXM-RAWX signals have the choice
    /// [`CodeChoice::Multicode`].
    pub fn new() -> UbxDecoder {
        UbxDecoder::with_code_choice(CodeChoice::default())
    }

    /// A decoder with no state and the given choice of the code of the RXM-RAWX signals
    /// (the receiver option `-MULTICODE` of RTKLIB-EX, see [`CodeChoice`]).
    pub fn with_code_choice(code_choice: CodeChoice) -> UbxDecoder {
        UbxDecoder::with_rawx(RawxDecoder::with_code_choice(code_choice))
    }

    /// A decoder as [`UbxDecoder::with_code_choice`] whose RXM-RAWX epochs follow the slot
    /// rule of RTKLIB-EX (see `RawxDecoder::with_slot_rule`). For the converter.
    pub(crate) fn with_slot_rule(code_choice: CodeChoice) -> UbxDecoder {
        UbxDecoder::with_rawx(RawxDecoder::with_slot_rule(code_choice))
    }

    /// A decoder with no state around the given RXM-RAWX decoder.
    fn with_rawx(rawx: RawxDecoder) -> UbxDecoder {
        UbxDecoder {
            reader: FrameReader::new(),
            rawx,
            sfrbx: SfrbxDecoder::new(),
            last_time: None,
            waiting: VecDeque::new(),
            stats: DecoderStats::default(),
        }
    }

    /// Emits every valid completed supported ephemeris when `enabled` is true, as
    /// RTKLIB-EX with `-EPHALL`. Default: false, suppress records whose comparison fields
    /// equal last record of that satellite. Supports GPS/QZSS LNAV, Galileo I/NAV, BeiDou
    /// D1/D2 and GLONASS.
    ///
    /// Changes only suppression flag. Keeps buffers, stored records, time, counters and
    /// waiting messages. Waiting messages use flag when decoded. Turning false compares
    /// next record against most recent decoded record, including enabled mode.
    pub fn set_all_ephemerides(&mut self, enabled: bool) {
        self.sfrbx.set_all_ephemerides(enabled);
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
                Ok(sfrbx) => self.route(Waiting::Sfrbx(sfrbx), out),
            }
        } else if let Some(decoded) = frame.decode::<RxmRaw>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(message) => match message.epoch() {
                    None => self.stats.rxm_raw_without_epoch += 1,
                    Some(epoch) => self.take_epoch(epoch, out),
                },
            }
        } else if let Some(decoded) = frame.decode::<RxmSfrb>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(message) => match message.satellite() {
                    None => self.stats.bad_messages += 1,
                    Some(satellite) if satellite.system() == System::Sbas => {
                        self.route(Waiting::SbasSfrb(message), out);
                    }
                    Some(_) => self.route(Waiting::Sfrbx(message.sfrbx()), out),
                },
            }
        } else if let Some(decoded) = frame.decode::<NavSol>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(message) => self.take_nav_time(message.time(), out),
            }
        } else if let Some(decoded) = frame.decode::<NavTimeGps>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(message) => self.take_nav_time(message.time(), out),
            }
        } else if let Some(decoded) = frame.decode::<TimTm2>() {
            match decoded {
                Err(_) => self.stats.bad_messages += 1,
                Ok(message) => out.push(RawEvent::TimeMark(message.time_mark())),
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

    /// The last Galileo ionosphere values, see [`SfrbxDecoder::galileo_ionosphere`].
    /// Pages that wait for the first time count only after it (KD-UD1). I/NAV only (KE2
    /// of [`navmsg::galileo_inav`](crate::navmsg::galileo_inav)).
    pub fn galileo_ionosphere(&self) -> Option<GalileoIonosphere> {
        self.sfrbx.galileo_ionosphere()
    }

    /// Sets the time that the next SFRBX and RXM-SFRB messages take until the next epoch
    /// or NAV-SOL or NAV-TIMEGPS message with a valid time, as RTKLIB-EX does for the
    /// converter at each file open. With messages in the waiting queue it does nothing:
    /// they keep the first time (KD-UD1).
    pub(crate) fn set_time(&mut self, time: Time) {
        if self.waiting.is_empty() {
            self.last_time = Some(time);
        }
    }

    /// A message of SFRBX or RXM-SFRB: decoded with the last time, else put in the waiting
    /// queue.
    fn route(&mut self, message: Waiting, out: &mut Vec<RawEvent>) {
        match self.last_time {
            Some(time) => self.decode_waiting(&message, time, out),
            None => self.wait(message),
        }
    }

    /// Puts a message in the waiting queue; the oldest message goes when it is full.
    fn wait(&mut self, message: Waiting) {
        if self.waiting.len() >= EARLY_SUBFRAME_LIMIT {
            self.waiting.pop_front();
            self.stats.dropped_subframes += 1;
        }
        self.waiting.push_back(message);
    }

    /// An epoch of RAWX or RXM-RAW: its time is the last time (see `take_time`); then the
    /// epoch event follows.
    fn take_epoch(&mut self, epoch: ObsEpoch, out: &mut Vec<RawEvent>) {
        self.take_time(epoch.time, out);
        out.push(RawEvent::Epoch(epoch));
    }

    /// A time of an epoch or of a NAV-SOL or NAV-TIMEGPS message: at the first time the
    /// waiting messages are decoded with it, in order; then it is the last time.
    fn take_time(&mut self, time: Time, out: &mut Vec<RawEvent>) {
        if self.last_time.is_none() {
            let waiting = core::mem::take(&mut self.waiting);
            for message in &waiting {
                self.decode_waiting(message, time, out);
            }
        }
        self.last_time = Some(time);
    }

    /// The time of a NAV-SOL or NAV-TIMEGPS message: `None` (flags without both validity
    /// bits) changes nothing, the last time stays.
    fn take_nav_time(&mut self, time: Option<Time>, out: &mut Vec<RawEvent>) {
        if let Some(time) = time {
            self.take_time(time, out);
        }
    }

    /// The last time: of the last epoch, of the last NAV-SOL or NAV-TIMEGPS message with
    /// a valid time, or of `set_time`; `None` while no time is set. The converter reads
    /// it after a message.
    pub(crate) fn time(&self) -> Option<Time> {
        self.last_time
    }

    /// Decodes one message with `time` and appends the event.
    fn decode_waiting(&mut self, message: &Waiting, time: Time, out: &mut Vec<RawEvent>) {
        match message {
            Waiting::Sfrbx(sfrbx) => match self.sfrbx.decode(sfrbx, time) {
                Ok(Some(event)) => out.push(RawEvent::Navigation(event)),
                Ok(None) => {}
                Err(_) => self.stats.bad_messages += 1,
            },
            Waiting::SbasSfrb(sfrb) => match sfrb.sbas_message(time) {
                Some(message) => out.push(RawEvent::Navigation(NavEvent::SbasMessage(message))),
                None => self.stats.bad_messages += 1,
            },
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

#[cfg(test)]
mod tests {
    use super::super::Message;
    use super::super::nav_time;
    use super::super::rawx::tests::{meas, payload as rawx_payload, rawx};
    use super::super::rxm_raw::tests::{payload as raw_payload, rec};
    use super::super::rxm_sfrb::tests::{SBAS_FRAME_WORDS, payload as sfrb_payload};
    use super::super::sfrbx::tests::payload as sfrbx_payload;
    use super::*;
    use crate::navmsg::galileo_inav::tests::pages_in_order;
    use crate::navmsg::gps_lnav::tests::sample_words;
    use rtklib2_core::signal::Code;

    // Source of the expected values: the rules of RTKLIB-EX (read) and of the module
    // documentation, unless a test names another source. A test of a known difference
    // names its label and takes its values from the rule of this crate.

    /// iTOW of the made-up RXM-RAW messages: 345600500 ms.
    const RAW_ITOW_MS: u32 = 345_600_500;
    /// Week of the made-up RXM-RAW messages.
    const RAW_WEEK: u16 = 1481;
    /// The PRN of the made-up GPS subframes.
    const SUBFRAME_PRN: u8 = 5;
    /// Bits above the 24 data bits of a word of RXM-SFRB (the decoder keeps the low 24),
    /// set to a value that must not reach the decoder.
    const WORD_JUNK: u32 = 0xab00_0000;

    fn raw_frame(week: u16, prns: &[u8]) -> Frame {
        let records: Vec<_> = prns.iter().map(|prn| rec(*prn)).collect();
        Frame::new(
            RxmRaw::CLASS,
            RxmRaw::ID,
            raw_payload(RAW_ITOW_MS, week, &records),
        )
        .unwrap()
    }

    fn sfrb_frame(prn: u8, words: &[u32; 10]) -> Frame {
        let words = words.map(|word| (word >> 6) | WORD_JUNK);
        Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, sfrb_payload(7, prn, words)).unwrap()
    }

    /// Source-rule check: the gates of RTKLIB-EX and the first-time queue of known
    /// difference KD-UD1 of the module documentation (those values follow the rule of
    /// this crate). Setter changes flag only, at decode time.
    #[test]
    fn all_ephemerides_setter_keeps_waiting_and_defaults() {
        let (sf1, sf2, sf3, ion) = sample_words();
        let sfrbx_frame = |words: &[u32; 10]| {
            Frame::new(
                Sfrbx::CLASS,
                Sfrbx::ID,
                sfrbx_payload(0, SUBFRAME_PRN, words),
            )
            .unwrap()
        };
        let frames = [
            sfrb_frame(SUBFRAME_PRN, &sf1),
            sfrbx_frame(&sf2),
            sfrb_frame(SUBFRAME_PRN, &sf3),
            sfrbx_frame(&sf3),
            sfrb_frame(SUBFRAME_PRN, &ion),
            early_sbas_frame(),
        ];
        let kinds = |events: &[RawEvent]| -> Vec<_> {
            events
                .iter()
                .map(|event| match event {
                    RawEvent::Navigation(NavEvent::Ephemeris(_)) => "ephemeris",
                    RawEvent::Navigation(NavEvent::Klobuchar(_)) => "ionosphere",
                    RawEvent::Navigation(NavEvent::SbasMessage(_)) => "SBAS",
                    RawEvent::Epoch(_) => "epoch",
                    _ => "other",
                })
                .collect()
        };
        for mut decoder in [
            UbxDecoder::new(),
            UbxDecoder::default(),
            UbxDecoder::with_code_choice(CodeChoice::Combined),
            UbxDecoder::with_slot_rule(CodeChoice::Multicode),
        ] {
            let mut events = Vec::new();
            for frame in &frames {
                decoder.push_frame(frame, &mut events);
            }
            assert!(events.is_empty());
            decoder.push_frame(&raw_frame(RAW_WEEK, &[SUBFRAME_PRN]), &mut events);
            assert_eq!(kinds(&events), ["ephemeris", "ionosphere", "SBAS", "epoch"]);
            events.clear();
            let before = (decoder.stats(), decoder.time());
            decoder.set_all_ephemerides(true);
            decoder.set_all_ephemerides(false);
            assert_eq!((decoder.stats(), decoder.time()), before);
            decoder.push_frame(&frames[2], &mut events);
            assert!(events.is_empty());
        }
        for mut decoder in [SfrbxDecoder::new(), SfrbxDecoder::default()] {
            let mut count = 0;
            for words in [sf1, sf2, sf3, sf3] {
                let message = Sfrbx::from_payload(&sfrbx_payload(0, SUBFRAME_PRN, &words)).unwrap();
                count += usize::from(
                    decoder
                        .decode(&message, crate::navmsg::gps_lnav::tests::now())
                        .unwrap()
                        .is_some(),
                );
            }
            assert_eq!(count, 1);
        }
        for enabled in [false, true] {
            let mut decoder = UbxDecoder::new();
            let mut events = Vec::new();
            for frame in &frames {
                decoder.push_frame(frame, &mut events);
            }
            let before = (decoder.stats(), decoder.time(), decoder.waiting.len());
            decoder.set_all_ephemerides(true);
            decoder.set_all_ephemerides(enabled);
            assert_eq!(
                (decoder.stats(), decoder.time(), decoder.waiting.len()),
                before
            );
            assert!(events.is_empty());
            assert!(decoder.galileo_ionosphere().is_none());
            decoder.push_frame(&raw_frame(RAW_WEEK, &[SUBFRAME_PRN]), &mut events);
            let expected = if enabled {
                vec!["ephemeris", "ephemeris", "ionosphere", "SBAS", "epoch"]
            } else {
                vec!["ephemeris", "ionosphere", "SBAS", "epoch"]
            };
            assert_eq!(kinds(&events), expected);
            assert!(decoder.waiting.is_empty());
            events.clear();
            decoder.set_all_ephemerides(true);
            for frame in &frames[2..4] {
                decoder.push_frame(frame, &mut events);
            }
            assert_eq!(kinds(&events), ["ephemeris", "ephemeris"]);
            events.clear();
            decoder.set_all_ephemerides(false);
            decoder.push_frame(&frames[2], &mut events);
            assert!(events.is_empty());
            decoder.set_all_ephemerides(true);
            let bad_before = decoder.stats().bad_messages;
            for frame in [
                Frame::new(0xff, 0xff, Vec::new()).unwrap(),
                Frame::new(Sfrbx::CLASS, Sfrbx::ID, Vec::new()).unwrap(),
                Frame::new(Sfrbx::CLASS, Sfrbx::ID, sfrbx_payload(99, 5, &sf3)).unwrap(),
                sfrbx_frame(&[0; 10]),
            ] {
                decoder.push_frame(&frame, &mut events);
            }
            assert!(events.is_empty());
            assert_eq!(decoder.stats().bad_messages, bad_before + 1);
        }
    }

    /// The choice of the code goes to the RXM-RAWX decoder: GPS `sigId` 3 is `2L` with
    /// `Multicode` (the default) and `2X` with `Combined`. Source: the `-MULTICODE` rule of
    /// RTKLIB-EX, read (module documentation of `rawx`).
    #[test]
    fn code_choice_reaches_the_rawx_decoder() {
        let mut gps_l2l = meas(0, 5);
        gps_l2l.sig_id = 3;
        let frame =
            Frame::new(Rawx::CLASS, Rawx::ID, rawx_payload(&rawx(1, vec![gps_l2l]))).unwrap();
        let code_of = |mut decoder: UbxDecoder| {
            let mut events = Vec::new();
            decoder.push_frame(&frame, &mut events);
            let [RawEvent::Epoch(epoch)] = events.as_slice() else {
                panic!("expected one epoch, got {events:?}");
            };
            epoch.satellites[0].signals[0].code
        };
        assert_eq!(code_of(UbxDecoder::new()), Code::L2L);
        assert_eq!(
            code_of(UbxDecoder::with_code_choice(CodeChoice::Combined)),
            Code::L2X
        );
    }

    /// RXM-RAW gives an epoch event. Week 0 gives none and counts in
    /// `rxm_raw_without_epoch`; a payload that is too short counts in `bad_messages`
    /// (KD-U6-1 of `rtklib2_formats::ubx::rxm_raw`). Two frames of week 0 and one short
    /// frame: counts (2, 1) differ, so a swap of the two counters fails.
    #[test]
    fn rxm_raw_gives_epochs_and_counts() {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&raw_frame(RAW_WEEK, &[18, 129]), &mut events);
        let [RawEvent::Epoch(epoch)] = events.as_slice() else {
            panic!("expected one epoch, got {events:?}");
        };
        assert_eq!(epoch.satellites.len(), 2);
        assert_eq!(epoch.time.to_gps_week().0, i32::from(RAW_WEEK));
        events.clear();

        decoder.push_frame(&raw_frame(0, &[18]), &mut events);
        decoder.push_frame(&raw_frame(0, &[18]), &mut events);
        let mut short = raw_payload(RAW_ITOW_MS, RAW_WEEK, &[rec(18)]);
        short.pop();
        let short = Frame::new(RxmRaw::CLASS, RxmRaw::ID, short).unwrap();
        decoder.push_frame(&short, &mut events);
        assert!(events.is_empty());
        let stats = decoder.stats();
        assert_eq!(
            (
                stats.rxm_raw_without_epoch,
                stats.bad_messages,
                stats.rawx_without_epoch
            ),
            (2, 1, 0)
        );
    }

    /// GPS RXM-SFRB goes the SFRBX way: the events equal those of the SFRBX decoder fed
    /// with the same words as RXM-SFRBX messages (30-bit words, the data in bits 6 to 29).
    /// The subframes come before the first epoch and wait (KD-UD1); the high bits of each
    /// word of RXM-SFRB are junk and must not matter. The values are those of the SFRBX
    /// decoder (`ubx/sfrbx.rs` tests, the local and public checks against RTKLIB-EX).
    #[test]
    fn gps_rxm_sfrb_goes_the_sfrbx_way() {
        let (sf1, sf2, sf3, ion) = sample_words();
        let subframes = [sf1, sf2, sf3, ion];
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        for words in &subframes {
            decoder.push_frame(&sfrb_frame(SUBFRAME_PRN, words), &mut events);
        }
        assert!(events.is_empty(), "subframes wait for the first epoch");
        decoder.push_frame(&raw_frame(RAW_WEEK, &[SUBFRAME_PRN]), &mut events);
        let Some(RawEvent::Epoch(epoch)) = events.last() else {
            panic!("the last event must be the epoch");
        };
        let mut reference = SfrbxDecoder::new();
        let expected: Vec<NavEvent> = subframes
            .iter()
            .filter_map(|words| {
                let sfrbx = sfrbx_payload(0, SUBFRAME_PRN, words);
                let sfrbx = Sfrbx::from_payload(&sfrbx).unwrap();
                reference.decode(&sfrbx, epoch.time).unwrap()
            })
            .collect();
        assert_eq!(expected.len(), 2, "an ephemeris and a Klobuchar set");
        let got: Vec<NavEvent> = events[..events.len() - 1]
            .iter()
            .map(|event| match event {
                RawEvent::Navigation(event) => event.clone(),
                other => panic!("unexpected event {other:?}"),
            })
            .collect();
        assert_eq!(got, expected);
        assert_eq!(decoder.stats(), DecoderStats::default());

        // After the first epoch a subframe is decoded at once with the last epoch time: the
        // ionosphere subframe again gives its Klobuchar event.
        events.clear();
        decoder.push_frame(&sfrb_frame(SUBFRAME_PRN, &ion), &mut events);
        assert!(
            matches!(
                events.as_slice(),
                [RawEvent::Navigation(NavEvent::Klobuchar(_))]
            ),
            "expected one Klobuchar event, got {events:?}"
        );
    }

    /// A PRN with no satellite (PRN 0, 33, 119, 159) and a payload below 42 bytes count
    /// in `bad_messages` (KD-U6-2 of `rtklib2_formats::ubx::rxm_sfrb`).
    #[test]
    fn rxm_sfrb_bad_messages_are_counted() {
        let (sf1, ..) = sample_words();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        for prn in [0, 33, 119, 159] {
            decoder.push_frame(&sfrb_frame(prn, &sf1), &mut events);
        }
        let mut short = sfrb_payload(7, SUBFRAME_PRN, sf1);
        short.pop();
        let short = Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, short).unwrap();
        decoder.push_frame(&short, &mut events);
        assert!(events.is_empty());
        let stats = decoder.stats();
        assert_eq!((stats.bad_messages, stats.dropped_subframes), (5, 0));
    }

    /// An SBAS RXM-SFRB frame before the first epoch waits (KD-UD1). The epoch frame then
    /// gives two events: the SBAS message, then the epoch. A frame whose CRC does not
    /// match gives no event and counts in `bad_messages`. Source of the words: the first
    /// SBAS frame of the public log `testdata/raw/ubx_20080526.ubx` (week 1481, iTOW
    /// 107964999 ms) and line 1 of the stored RTKLIB-EX log
    /// `testdata/reference/ubx_20080526.sbs`; the bad frame has word 7 with the CRC bit 0
    /// flipped.
    #[test]
    fn sbas_rxm_sfrb_waits_and_gives_the_message() {
        let words = SBAS_FRAME_WORDS;
        let sbas_frame =
            |words| Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, sfrb_payload(4, 129, words));
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&sbas_frame(words).unwrap(), &mut events);
        assert!(events.is_empty(), "the message waits for the first epoch");
        let epoch = Frame::new(
            RxmRaw::CLASS,
            RxmRaw::ID,
            raw_payload(107_964_999, 1481, &[rec(5)]),
        )
        .unwrap();
        decoder.push_frame(&epoch, &mut events);
        let [
            RawEvent::Navigation(NavEvent::SbasMessage(m)),
            RawEvent::Epoch(_),
        ] = events.as_slice()
        else {
            panic!("expected the message and the epoch, got {events:?}");
        };
        assert_eq!((m.week, m.tow, m.prn, m.msg[0]), (1481, 107_965, 129, 0x53));
        events.clear();
        let mut bad = words;
        bad[7] ^= 1;
        decoder.push_frame(&sbas_frame(bad).unwrap(), &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.stats().bad_messages, 1);
    }

    /// By hand: the SBAS time of week is the time plus 0.025 s, cut to whole seconds.
    /// Source: RTKLIB-EX source, read.
    #[test]
    fn a_set_time_decodes_an_early_sbas_message_at_once() {
        let frame = Frame::new(
            RxmSfrb::CLASS,
            RxmSfrb::ID,
            sfrb_payload(4, 129, SBAS_FRAME_WORDS),
        )
        .unwrap();
        let mut decoder = UbxDecoder::new();
        decoder.set_time(Time::from_gps_week(1481, 107_965.5).unwrap());
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        let [RawEvent::Navigation(NavEvent::SbasMessage(m))] = events.as_slice() else {
            panic!("expected the message at once, got {events:?}");
        };
        assert_eq!((m.week, m.tow, m.prn), (1481, 107_965, 129));
    }

    /// A message that waits keeps the time of the first epoch, whatever `set_time` gives.
    /// Known difference KD-UD1 of the module documentation: RTKLIB-EX decodes at once with
    /// its own time; the expected values follow the waiting rule of this crate.
    #[test]
    fn a_set_time_leaves_waiting_messages_waiting() {
        let frame = Frame::new(
            RxmSfrb::CLASS,
            RxmSfrb::ID,
            sfrb_payload(4, 129, SBAS_FRAME_WORDS),
        )
        .unwrap();
        let epoch = Frame::new(
            RxmRaw::CLASS,
            RxmRaw::ID,
            raw_payload(107_964_999, 1481, &[rec(5)]),
        )
        .unwrap();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        decoder.set_time(Time::from_gps_week(1481, 100_000.0).unwrap());
        assert!(events.is_empty());
        decoder.push_frame(&epoch, &mut events);
        let [
            RawEvent::Navigation(NavEvent::SbasMessage(m)),
            RawEvent::Epoch(_),
        ] = events.as_slice()
        else {
            panic!("expected the message and the epoch, got {events:?}");
        };
        assert_eq!(m.tow, 107_965);
    }

    /// An SBAS RXM-SFRB frame whose CRC does not match, before the first epoch, waits as
    /// well. At the first epoch it gives no event and counts in `bad_messages`. Known
    /// difference KD-UD1 of the module documentation: the expected values follow the
    /// waiting rule of this crate.
    #[test]
    fn waiting_sbas_rxm_sfrb_with_a_bad_crc_is_counted_at_the_epoch() {
        let mut bad = SBAS_FRAME_WORDS;
        bad[7] ^= 1;
        let frame = Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, sfrb_payload(4, 129, bad)).unwrap();
        let epoch = Frame::new(
            RxmRaw::CLASS,
            RxmRaw::ID,
            raw_payload(107_964_999, 1481, &[rec(5)]),
        )
        .unwrap();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        assert_eq!(decoder.stats().bad_messages, 0, "counted at the epoch");
        decoder.push_frame(&epoch, &mut events);
        assert!(
            matches!(events.as_slice(), [RawEvent::Epoch(_)]),
            "{events:?}"
        );
        assert_eq!(decoder.stats().bad_messages, 1);
    }

    /// The forwarder gives the value of the SFRBX decoder, after the first epoch only
    /// (KD-UD1). Pages: Galileo satellite 5, six pages of the test encoder, `sigId` 0
    /// (every `sigId` other than 3 and 8 is decoded as I/NAV). The test proves the
    /// forwarding and the moment, not the values: `SfrbxDecoder` tests (`ubx/sfrbx.rs`)
    /// and the local test `local_nav_ionosphere_304` own the values.
    #[test]
    fn galileo_ionosphere_comes_from_the_sfrbx_decoder() {
        let frames: Vec<Frame> = pages_in_order('b', 5)
            .iter()
            .map(|page| Frame::new(Sfrbx::CLASS, Sfrbx::ID, sfrbx_payload(2, 5, page)).unwrap())
            .collect();
        let epoch_frame =
            Frame::new(Rawx::CLASS, Rawx::ID, rawx_payload(&rawx(1, Vec::new()))).unwrap();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        for frame in &frames {
            decoder.push_frame(frame, &mut events);
        }
        assert!(events.is_empty(), "pages wait for the first epoch");
        assert!(decoder.galileo_ionosphere().is_none());

        decoder.push_frame(&epoch_frame, &mut events);
        // The last event is the epoch; the events of the waiting pages come before it.
        let Some(RawEvent::Epoch(epoch)) = events.last() else {
            panic!("the last event must be the epoch");
        };
        let mut reference = SfrbxDecoder::new();
        for frame in &frames {
            let sfrbx = frame.decode::<Sfrbx>().unwrap().unwrap();
            reference.decode(&sfrbx, epoch.time).unwrap();
        }
        assert!(reference.galileo_ionosphere().is_some());
        assert_eq!(decoder.galileo_ionosphere(), reference.galileo_ionosphere());
    }

    /// `iTOW` of the NAV frames: 107964999 ms, the time of the made-up SBAS frame of the
    /// tests above.
    const NAV_ITOW_MS: u32 = 107_964_999;

    /// A NAV-SOL or NAV-TIMEGPS frame of week 1481 with the given `iTOW` and flags.
    fn nav_frame(sol: bool, itow: u32, flags: u8, len: usize) -> Frame {
        let bytes = nav_time::tests::payload(itow, 0, RAW_WEEK, flags, len);
        if sol {
            Frame::new(NavSol::CLASS, NavSol::ID, bytes).unwrap()
        } else {
            Frame::new(NavTimeGps::CLASS, NavTimeGps::ID, bytes).unwrap()
        }
    }

    fn early_sbas_frame() -> Frame {
        Frame::new(
            RxmSfrb::CLASS,
            RxmSfrb::ID,
            sfrb_payload(4, 129, SBAS_FRAME_WORDS),
        )
        .unwrap()
    }

    /// A valid NAV time ends the wait: the events equal those of a decoder that got the
    /// same time from `set_time`. Known difference KD-UD1 of the module documentation:
    /// the expected values follow the waiting rule of this crate.
    #[test]
    fn nav_time_ends_the_wait() {
        let time = Time::from_gps_week(1481, 107_964_999.0 * 1e-3).unwrap();
        let mut expected = Vec::new();
        let mut reference = UbxDecoder::new();
        reference.set_time(time);
        reference.push_frame(&early_sbas_frame(), &mut expected);
        assert_eq!(expected.len(), 1);

        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&early_sbas_frame(), &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.time(), None);
        decoder.push_frame(&nav_frame(false, NAV_ITOW_MS, 0x03, 16), &mut events);
        assert_eq!(events, expected);
        assert_eq!(decoder.time(), Some(time));
        events.clear();
        // A NAV-SOL frame with another time moves the time: 107965999 ms * 1e-3 is
        // 107965.999 s of week 1481, one second after the first.
        decoder.push_frame(&nav_frame(true, NAV_ITOW_MS + 1000, 0x0C, 52), &mut events);
        assert!(
            events.is_empty(),
            "nothing waits, the message gives no event"
        );
        let later = Time::from_gps_week(1481, 107_965_999.0 * 1e-3).unwrap();
        assert_eq!(decoder.time(), Some(later));
    }

    /// Flags without both validity bits set no time: the SBAS frame still waits and comes
    /// out with the next epoch. Known difference KD-UD1 of the module documentation: the
    /// expected values follow the waiting rule of this crate.
    #[test]
    fn nav_time_not_valid_changes_nothing() {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&early_sbas_frame(), &mut events);
        decoder.push_frame(&nav_frame(true, NAV_ITOW_MS, 0x04, 52), &mut events);
        decoder.push_frame(&nav_frame(true, NAV_ITOW_MS, 0x08, 52), &mut events);
        decoder.push_frame(&nav_frame(false, NAV_ITOW_MS, 0x01, 16), &mut events);
        decoder.push_frame(&nav_frame(false, NAV_ITOW_MS, 0x02, 16), &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.time(), None);
        decoder.push_frame(&raw_frame(RAW_WEEK, &[5]), &mut events);
        assert!(
            matches!(
                events.as_slice(),
                [
                    RawEvent::Navigation(NavEvent::SbasMessage(_)),
                    RawEvent::Epoch(_)
                ]
            ),
            "{events:?}"
        );
    }

    /// KD-NT1: a payload below 12 bytes does not decode and counts, for both messages.
    #[test]
    fn short_nav_payload_counts_as_bad() {
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&nav_frame(true, NAV_ITOW_MS, 0x0C, 11), &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.stats().bad_messages, 1);
        decoder.push_frame(&nav_frame(false, NAV_ITOW_MS, 0x03, 11), &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.stats().bad_messages, 2);
        assert_eq!(decoder.time(), None);
    }

    /// A TIM-TM2 frame (flags 0x4C: new falling edge, time valid; week 1481, towMsF
    /// 107966000 ms) gives one time mark at once, before any epoch, and sets no time.
    /// Source: RTKLIB-EX source, read (module documentation of `tim`).
    #[test]
    fn a_time_mark_comes_at_once_and_sets_no_time() {
        let mut bytes = vec![0_u8; 28];
        bytes[1] = 0x4C;
        bytes[6..8].copy_from_slice(&1481_u16.to_le_bytes());
        bytes[16..20].copy_from_slice(&107_966_000_u32.to_le_bytes());
        let frame = Frame::new(TimTm2::CLASS, TimTm2::ID, bytes).unwrap();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        let [RawEvent::TimeMark(mark)] = events.as_slice() else {
            panic!("expected one time mark, got {events:?}");
        };
        assert_eq!(mark.falling_edge, Time::from_gps_week(1481, 107_966.0).ok());
        assert!(mark.time_valid);
        assert_eq!(decoder.time(), None);
    }

    /// KD-TM1: a TIM-TM2 payload of 27 bytes counts in `bad_messages` and gives no event.
    #[test]
    fn a_short_time_mark_is_counted() {
        let frame = Frame::new(TimTm2::CLASS, TimTm2::ID, vec![0_u8; 27]).unwrap();
        let mut decoder = UbxDecoder::new();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        assert!(events.is_empty());
        assert_eq!(decoder.stats().bad_messages, 1);
    }
}
