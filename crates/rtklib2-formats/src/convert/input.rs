// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// Copyright (C) 2014 by T.SUZUKI. BSD 2-Clause license, see LICENSE.

//! Converter input: one reader and decoder over ordered sources.
//!
//! This is the input of the converter for UBX and RTCM 3. The decoder and the frame
//! reader live from the first input to the last, as the raw data of C do, so the state of
//! the decoder passes from one input to the next. Byte framing across files differs:
//! KD-CI2 of [`crate::convert`].
//!
//! UBX returns one frame per call, also with no event. RTCM follows the file reader of
//! RTKLIB-EX: stop at a positive/error result, EOF or net 4096 bytes. Consumed incomplete
//! RTCM framing survives ordinary opens and end-time stops; unread bytes are discarded at
//! a stop. CRC recovery follows the successful within-input rewind limit of KD-RC1 in
//! [`crate::rtcm3::Rtcm3Reader`].
//!
//! Known difference from C:
//!
//! - KD-CI1. For UBX, C sets the stream time after each message of type 1 or more. This
//!   stream sets it after a frame that gives an epoch event, or a navigation event while
//!   the decoder had a time. The TRK frames aside, which this library does not read (C
//!   takes epochs, navigation data and the time from them), the two rules differ only at
//!   these frames. C counts them and they give no event here: the UTC values of GLONASS
//!   string 5 (KG3 of [`crate::navmsg::glonass`]); the UTC page 102 of a BeiDou GEO
//!   satellite (KB3 of [`crate::navmsg::beidou`]); a new F/NAV ephemeris of Galileo (KE2
//!   of [`crate::navmsg::galileo_inav`]); an ephemeris that C gives again with the
//!   receiver option `-EPHALL`, which the converter refuses (its UBX decoder keeps default
//!   suppression); a malformed RAWX or RXM-RAW frame that C still takes (K3 of
//!   [`crate::ubx::rawx`], KD-U6-1 of [`crate::ubx::rxm_raw`]). They give an event here
//!   and C does not count them: an I/NAV ephemeris of Galileo with the receiver option
//!   `-GALFNAV`; a BeiDou record or D1 ionosphere that C loses after the page 102 of a GEO
//!   satellite (KB3). The two times differ only from such a frame to the next frame that
//!   sets the time on both sides, and only when a NAV-SOL or NAV-TIMEGPS message moved the
//!   decoder time after the last such frame. A frame that gives data on both sides sets
//!   the time on both sides, so inside one input the time screens (`-ts`, `-te`) take the
//!   same data, for times that only go forward. Output bytes can differ in two cases.
//!   First, an input ends while the times differ: the next input starts the decoder with
//!   another time, so its SBAS messages and GLONASS records before its first epoch or NAV
//!   message get other times (time of week of the SBAS log line, the time of frame of the
//!   SBAS and GLONASS records, and, through the time screen of the SBAS messages, the SBAS
//!   records that the approximate position uses); with `-ts` or `-te`, whether an input is
//!   read at all can differ too (its data and its `log:` comment line). Second, the first
//!   time of the stream differs, because its frame on one side is such a frame: pass 2
//!   starts the decoder with it, with the same effect on the messages before the first
//!   epoch or NAV message, and the time keywords of the output paths take it. With `-ts`
//!   the stream starts 1 s before the start time on both sides and the first message sets
//!   the first time the same way on both sides, so the second case needs no `-ts`.

use std::io::{self, Read};

use rtklib2_core::time::Time;

use rtklib2_core::obs::SignalObs;
use rtklib2_core::sat::Satellite;
use rtklib2_core::sat::System;

use super::options::{ConvertInput, ConvertOptions, InputFormat};
use crate::Error;
use crate::raw::{RawDecoder, RawEvent};
use crate::rtcm3::{Rtcm3Decoder, Rtcm3Options, Rtcm3Reader, StationInfo};
use crate::ubx::FrameReader;
use crate::ubx::decoder::UbxDecoder;
use crate::ubx::rawx::{CodeChoice, sig_idx};

/// Bytes that one read of a source asks for.
const READ_CHUNK_BYTES: usize = 1 << 16;

/// Net bytes per RTCM file call of RTKLIB-EX.
const RTCM_CALL_BYTES: u64 = 4096;

/// Original source coordinate at an opened input's start in pushed bytes.
struct SourceStart {
    index: usize,
    pushed: u64,
    offset: u64,
}

fn coordinate_error() -> io::Error {
    io::Error::other("input byte coordinate overflow")
}

/// The slot of a signal in the observation record of the format: the index that the C
/// decoder gives the signal (UBX: `sig_idx`). `None`: the decoder drops the signal. RTCM
/// uses retained source slots, including holes and extras.
pub(crate) fn slot(format: InputFormat, system: System, signal: &SignalObs) -> Option<usize> {
    match format {
        InputFormat::Ubx => sig_idx(system, signal.code),
        InputFormat::Rtcm3 => signal.source_slot,
    }
}

/// One active format-specific reader/decoder pair. Byte adapters on the decoders stay idle.
#[allow(
    clippy::large_enum_variant,
    reason = "one decoder per conversion; no per-frame allocation"
)]
enum InputState {
    Ubx {
        reader: FrameReader,
        decoder: UbxDecoder,
    },
    Rtcm3 {
        reader: Rtcm3Reader,
        decoder: Rtcm3Decoder,
        cursor: u64,
    },
}

/// The decoder, the reader and the open source of the converter input.
pub(crate) struct InputStream<'a> {
    state: InputState,
    source: Option<Box<dyn Read + 'a>>,
    starts: Vec<SourceStart>,
    pushed: u64,
    /// End of preceding parser frame, also one with no events; not current sync.
    search_start: u64,
    frame_origin: Option<(usize, u64)>,
    last_input: Option<usize>,
    /// The time of the stream: see [`InputStream::next`]; `None` is the time 0 of C.
    time: Option<Time>,
    /// The first time that the stream had after a read.
    first_time: Option<Time>,
    station_id: Option<u16>,
}

impl<'a> InputStream<'a> {
    /// A stream with no input open and no time. The decoder takes the code choice of the
    /// receiver options (`-MULTICODE`) and the slot rule of C: one signal for each slot of
    /// `sig_idx`, the last one, in slot order, and the lock state of each slot, so every
    /// pass sees the codes, values and LLI of the epochs of C (K1 of `crate::ubx::rawx`).
    pub(crate) fn new(
        format: InputFormat,
        options: &ConvertOptions,
    ) -> Result<InputStream<'a>, Error> {
        let state = match format {
            InputFormat::Ubx => InputState::Ubx {
                reader: FrameReader::new(),
                decoder: UbxDecoder::with_slot_rule(CodeChoice::from_options(
                    &options.receiver_options,
                )),
            },
            InputFormat::Rtcm3 => {
                let mut decoder = Rtcm3Decoder::new();
                decoder.set_options(Rtcm3Options::from_options(&options.receiver_options)?);
                InputState::Rtcm3 {
                    reader: Rtcm3Reader::new(),
                    decoder,
                    cursor: 0,
                }
            }
        };
        Ok(InputStream {
            state,
            source: None,
            starts: Vec::new(),
            pushed: 0,
            search_start: 0,
            frame_origin: None,
            last_input: None,
            time: None,
            first_time: None,
            station_id: None,
        })
    }

    /// Sets the time of the stream.
    pub(crate) fn set_time(&mut self, time: Option<Time>) {
        self.time = time;
    }

    /// The time of the stream (see [`InputStream::next`]), or the time that was set.
    pub(crate) fn time(&self) -> Option<Time> {
        self.time
    }

    /// The first time that the stream had after a call of [`InputStream::next`], also a
    /// time that was set before it.
    pub(crate) fn first_time(&self) -> Option<Time> {
        self.first_time
    }

    /// Decoder time; UBX can move it without moving converter stream time.
    #[cfg(test)]
    pub(crate) fn decoder_time(&self) -> Option<Time> {
        match &self.state {
            InputState::Ubx { decoder, .. } => decoder.time(),
            InputState::Rtcm3 { decoder, .. } => decoder.time(),
        }
    }

    pub(crate) fn glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        match &self.state {
            InputState::Ubx { decoder, .. } => decoder.glonass_channel(satellite),
            InputState::Rtcm3 { decoder, .. } => decoder.glonass_channel(satellite),
        }
    }

    pub(crate) fn galileo_ionosphere(&self) -> Option<[f64; 3]> {
        match &self.state {
            InputState::Ubx { decoder, .. } => decoder.galileo_ionosphere().map(|values| values.ai),
            InputState::Rtcm3 { .. } => None,
        }
    }

    pub(crate) fn station_id(&self) -> Option<u16> {
        self.station_id
    }

    pub(crate) fn station(&self) -> Option<&StationInfo> {
        match &self.state {
            InputState::Rtcm3 { decoder, .. } => Some(decoder.station()),
            InputState::Ubx { .. } => None,
        }
    }

    pub(crate) fn seed_glonass_channels(&mut self, channels: &[(u8, i32)]) {
        if let InputState::Rtcm3 { decoder, .. } = &mut self.state {
            decoder.set_glonass_channels(channels);
        }
    }

    /// Final header precedence: decoder ephemeris before observation table.
    pub(crate) fn final_glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        match &self.state {
            InputState::Rtcm3 { decoder, .. } => decoder
                .glonass_ephemeris(satellite.prn())
                .map(|record| record.channel)
                .or_else(|| decoder.glonass_channel(satellite)),
            InputState::Ubx { decoder, .. } => decoder.glonass_channel(satellite),
        }
    }

    /// Opens an input at original byte offset; an input that is open is closed first.
    /// Discarded prefix is never decoded. A short prefix is an I/O error. An input that
    /// cannot be opened is an error (KD-CS1 of [`crate::convert::scan::scan`]). The
    /// decoder takes the time of the stream, when it has one, as the time of the messages
    /// until the next epoch or NAV-SOL or NAV-TIMEGPS message with a valid time.
    pub(crate) fn open(
        &mut self,
        input: &'a dyn ConvertInput,
        index: usize,
        offset: u64,
    ) -> io::Result<()> {
        self.close();
        let mut source = input.open()?;
        if io::copy(&mut source.by_ref().take(offset), &mut io::sink())? != offset {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short input prefix",
            ));
        }
        if matches!(self.state, InputState::Ubx { .. }) {
            if offset != 0 || self.last_input.and_then(|i| i.checked_add(1)) != Some(index) {
                self.reset_framing();
            }
            self.starts.push(SourceStart {
                index,
                pushed: self.pushed,
                offset,
            });
            self.last_input = Some(index);
        }
        self.source = Some(source);
        if let Some(time) = self.time {
            match &mut self.state {
                InputState::Ubx { decoder, .. } => decoder.set_time(time),
                InputState::Rtcm3 { decoder, .. } => decoder.set_time(time),
            }
        }
        Ok(())
    }

    /// Closes the input that is open.
    pub(crate) fn close(&mut self) {
        self.source = None;
    }

    /// End-time stop closes source and drops unread bytes. UBX resets framing; RTCM
    /// retains only consumed incomplete prefix, as C keeps its byte count. Natural EOF
    /// keeps partial framing; UBX follows KD-CI2 of [`crate::convert`].
    pub(crate) fn stop(&mut self) -> io::Result<()> {
        self.source = None;
        if let InputState::Rtcm3 { reader, cursor, .. } = &mut self.state {
            let start = self
                .pushed
                .checked_sub(u64::try_from(reader.pending_len()).map_err(|_| coordinate_error())?)
                .ok_or_else(coordinate_error)?;
            let keep = cursor
                .checked_sub(start)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(coordinate_error)?;
            if !reader.retain_pending_prefix(keep) {
                return Err(coordinate_error());
            }
            self.pushed = *cursor;
        } else {
            self.reset_framing();
        }
        Ok(())
    }

    fn reset_framing(&mut self) {
        if let InputState::Ubx { reader, .. } = &mut self.state {
            *reader = FrameReader::new();
        }
        self.starts.clear();
        self.pushed = 0;
        self.search_start = 0;
        self.frame_origin = None;
        self.last_input = None;
    }

    /// Earliest byte of search span for last returned frame, including empty events.
    pub(crate) fn frame_origin(&self) -> Option<(usize, u64)> {
        self.frame_origin
    }

    /// UBX reads the next frame and gives the events that its decoding makes (no event for
    /// a message that gives none), or `None` at the end of the input. After a frame that
    /// gives an epoch event, or a navigation event while the decoder had a time before the
    /// frame, the time of the stream is the time of the decoder: C sets it to the time of
    /// its decoder after each message of type 1 or more; a message that waits for the
    /// first time has the C time 0 there, so it sets none (KD-CI1, module doc). A read
    /// error is an error (KD-CS1 of [`crate::convert::scan::scan`]). RTCM returns at a
    /// nonzero result or the 4096-byte/EOF boundary; only positive results copy decoder
    /// time.
    pub(crate) fn next(&mut self) -> io::Result<Option<Vec<RawEvent>>> {
        let target = match &self.state {
            InputState::Ubx { .. } => None,
            InputState::Rtcm3 { cursor, .. } => Some(
                cursor
                    .checked_add(RTCM_CALL_BYTES)
                    .ok_or_else(coordinate_error)?,
            ),
        };
        let events = loop {
            let (events, parsed) = match &mut self.state {
                InputState::Ubx { reader, decoder } => {
                    if let Some(frame) = reader.next_frame() {
                        let unread =
                            u64::try_from(reader.unread_len()).map_err(|_| coordinate_error())?;
                        let end = self
                            .pushed
                            .checked_sub(unread)
                            .ok_or_else(coordinate_error)?;
                        let start = self
                            .starts
                            .iter()
                            .rev()
                            .find(|s| s.pushed <= self.search_start)
                            .ok_or_else(coordinate_error)?;
                        let offset = self
                            .search_start
                            .checked_sub(start.pushed)
                            .and_then(|n| start.offset.checked_add(n))
                            .ok_or_else(coordinate_error)?;
                        self.frame_origin = Some((start.index, offset));
                        self.search_start = end;
                        let had_time = decoder.time().is_some();
                        let mut events = Vec::new();
                        decoder.push_frame(&frame, &mut events);
                        if events.iter().any(|event| {
                            matches!(event, RawEvent::Epoch(_))
                                || had_time && matches!(event, RawEvent::Navigation(_))
                        }) {
                            self.time = decoder.time();
                        }
                        (Some(events), true)
                    } else {
                        (None, false)
                    }
                }
                InputState::Rtcm3 {
                    reader,
                    decoder,
                    cursor,
                } => {
                    let target = target.ok_or_else(coordinate_error)?;
                    let pending =
                        u64::try_from(reader.pending_len()).map_err(|_| coordinate_error())?;
                    let start = self
                        .pushed
                        .checked_sub(pending)
                        .ok_or_else(coordinate_error)?;
                    let visible = target
                        .checked_sub(start)
                        .ok_or_else(coordinate_error)?
                        .min(pending);
                    if let Some(frame) = reader.next_frame_through(
                        usize::try_from(visible).map_err(|_| coordinate_error())?,
                    ) {
                        *cursor = self
                            .pushed
                            .checked_sub(
                                u64::try_from(reader.pending_len())
                                    .map_err(|_| coordinate_error())?,
                            )
                            .ok_or_else(coordinate_error)?;
                        let mut events = Vec::new();
                        let failed = decoder.push_frame(&frame, &mut events).is_err();
                        // C returns 0 for corrections with more to follow: no event, no
                        // time, and the call goes on.
                        events.retain(|event| {
                            !matches!(event, RawEvent::Corrections(message) if !message.is_data())
                        });
                        if !events.is_empty() {
                            self.time = decoder.time();
                            self.station_id = Some(decoder.station_id());
                        }
                        let ends_call = failed || !events.is_empty();
                        (ends_call.then_some(events), true)
                    } else {
                        *cursor = self.pushed.min(target);
                        if *cursor == target {
                            break Some(Vec::new());
                        }
                        (None, false)
                    }
                }
            };
            if events.is_some() {
                break events;
            }
            if parsed {
                continue;
            }
            let count = match target {
                Some(target) => usize::try_from(
                    target
                        .checked_sub(self.pushed)
                        .ok_or_else(coordinate_error)?,
                )
                .map_err(|_| coordinate_error())?
                .min(READ_CHUNK_BYTES),
                None => READ_CHUNK_BYTES,
            };
            if !self.read_chunk(count)? {
                break None;
            }
        };
        if self.first_time.is_none() {
            self.first_time = self.time;
        }
        Ok(events)
    }

    /// Reads bytes of the source into the frame reader; `false` at the end of the input or
    /// when no input is open.
    fn read_chunk(&mut self, limit: usize) -> io::Result<bool> {
        let Some(source) = self.source.as_mut() else {
            return Ok(false);
        };
        let mut chunk = vec![0; limit];
        loop {
            match source.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(count) => {
                    self.pushed = self
                        .pushed
                        .checked_add(u64::try_from(count).map_err(|_| coordinate_error())?)
                        .ok_or_else(coordinate_error)?;
                    match &mut self.state {
                        InputState::Ubx { reader, .. } => reader.push(&chunk[..count]),
                        InputState::Rtcm3 { reader, .. } => reader.push(&chunk[..count]),
                    }
                    return Ok(true);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rtcm3::Rtcm3Frame;
    use crate::ubx::nav_time::{NavTimeGps, tests::payload as nav_payload};
    use crate::ubx::rawx::tests::{meas, payload, rawx};
    use crate::ubx::{Frame, Message, rawx::Rawx};

    /// An input over bytes in memory.
    pub(crate) struct Bytes(pub(crate) Vec<u8>);

    impl ConvertInput for Bytes {
        fn name(&self) -> &str {
            "bytes"
        }

        fn open(&self) -> io::Result<Box<dyn Read + '_>> {
            Ok(Box::new(self.0.as_slice()))
        }
    }

    /// A frame of UBX-RXM-RAWX with one satellite: it gives one epoch event.
    pub(crate) fn epoch_frame() -> Vec<u8> {
        let message = rawx(1, vec![meas(0, 5)]);
        Frame::new(Rawx::CLASS, Rawx::ID, payload(&message))
            .unwrap()
            .to_bytes()
    }

    /// Valid 1005, station 611, remaining fields zero.
    fn station_frame() -> Vec<u8> {
        let mut payload = vec![0; 19];
        crate::navmsg::bits::set_bitu(&mut payload, 0, 12, 1005).unwrap();
        crate::navmsg::bits::set_bitu(&mut payload, 12, 12, 611).unwrap();
        Rtcm3Frame::from_payload(&payload).unwrap().to_bytes()
    }

    /// A state space message of GPS with no record at time of week `tow`: the clock
    /// message 1058, or the phase bias message 1265 with its 2 indicator bits.
    fn corrections_frame(number: u32, tow: u32, more_follows: u32) -> Vec<u8> {
        let mut payload = vec![0; 10];
        let mut pos = 0;
        let indicators = if number == 1265 { 2 } else { 0 };
        for (len, value) in [(12, number), (20, tow), (4, 0), (1, more_follows)] {
            crate::navmsg::bits::set_bitu(&mut payload, pos, len, value).unwrap();
            pos += len;
        }
        // issue, provider, solution, indicators and the count of 0 satellites
        payload.truncate((pos + 4 + 16 + 4 + indicators + 6_usize).div_ceil(8));
        Rtcm3Frame::from_payload(&payload).unwrap().to_bytes()
    }

    /// RTKLIB-EX returns 0 for a clock message with more to follow: no event and no time,
    /// and the call reads on. A phase bias message and the last message give both.
    #[test]
    fn corrections_with_more_to_follow_end_no_call() {
        let start = Time::from_gps_week(2442, 1000.0).unwrap();
        let tow = |time: Option<Time>| time.map(|time| time.to_gps_week().1);
        // The events and time of each call, and the time at the end of the input.
        let read = |input: Vec<u8>| {
            let input = Bytes(input);
            let options = ConvertOptions::default();
            let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
            stream.set_time(Some(start));
            stream.open(&input, 0, 0).unwrap();
            let mut calls = Vec::new();
            while let Some(events) = stream.next().unwrap() {
                calls.push((events.len(), tow(stream.time())));
            }
            (calls, tow(stream.time()))
        };
        let input = [
            corrections_frame(1058, 1030, 1),
            corrections_frame(1265, 1060, 1),
            corrections_frame(1058, 1090, 1),
            corrections_frame(1058, 1120, 0),
        ];
        let calls = vec![(1, Some(1060.0)), (1, Some(1120.0))];
        assert_eq!(read(input.concat()), (calls, Some(1120.0)));
        let waiting = read(corrections_frame(1058, 1030, 1));
        assert_eq!(waiting, (Vec::new(), Some(1000.0)));
    }

    #[test]
    fn rtcm_budget_distinguishes_eof_and_nonzero_at_exact_boundary() {
        let options = ConvertOptions::default();
        let good = station_frame();
        let short = Rtcm3Frame::from_payload(&[0x3e, 0xd0]).unwrap().to_bytes();
        for (frame, length, event_count, bad) in [
            (Vec::new(), 4095, None, 0),
            (Vec::new(), 4096, Some(0), 0),
            (good, 4096, Some(1), 0),
            (short, 4096, Some(0), 1),
        ] {
            let input = Bytes([vec![0; length - frame.len()], frame].concat());
            let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
            stream.open(&input, 0, 0).unwrap();
            assert_eq!(stream.next().unwrap().map(|e| e.len()), event_count);
            assert!(stream.next().unwrap().is_none());
            let InputState::Rtcm3 { decoder, .. } = &stream.state else {
                panic!("format")
            };
            assert_eq!(decoder.stats().bad_messages, bad);
        }
    }

    #[test]
    fn rtcm_stop_and_index_gap_keep_only_consumed_incomplete_prefix() {
        let options = ConvertOptions::default();
        let frame = station_frame();
        for prefix in [1, 8, frame.len() - 1] {
            let first = Bytes(
                [
                    vec![0; 4096 - prefix],
                    frame[..prefix].to_vec(),
                    frame.clone(),
                ]
                .concat(),
            );
            let tail = Bytes(frame[prefix..].to_vec());
            let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().unwrap().is_empty());
            stream.stop().unwrap();
            stream.open(&tail, 4, 0).unwrap();
            assert!(matches!(
                stream.next().unwrap().unwrap().as_slice(),
                [RawEvent::Station(_)]
            ));
            assert!(stream.next().unwrap().is_none());
        }
        let first = Bytes([frame.clone(), frame].concat());
        let empty = Bytes(Vec::new());
        let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
        stream.open(&first, 0, 0).unwrap();
        assert_eq!(stream.next().unwrap().unwrap().len(), 1);
        stream.stop().unwrap();
        stream.open(&empty, 1, 0).unwrap();
        assert!(
            stream.next().unwrap().is_none(),
            "unread second frame discarded"
        );
    }

    #[test]
    fn rtcm_station_id_copies_only_positive_result_and_stop_accounts_unread() {
        let frame = station_frame();
        let mut payload = vec![0; 19];
        crate::navmsg::bits::set_bitu(&mut payload, 0, 12, 1005).unwrap();
        crate::navmsg::bits::set_bitu(&mut payload, 12, 12, 612).unwrap();
        let other = Rtcm3Frame::from_payload(&payload).unwrap().to_bytes();
        let input = Bytes([frame.clone(), other, vec![0; 100]].concat());
        let mut stream = InputStream::new(InputFormat::Rtcm3, &ConvertOptions::default()).unwrap();
        stream.open(&input, 0, 0).unwrap();
        assert_eq!(stream.station_id(), None);
        assert_eq!(stream.next().unwrap().unwrap().len(), 1);
        assert_eq!(stream.station_id(), Some(611));
        assert!(stream.next().unwrap().unwrap().is_empty(), "wrong ID error");
        let InputState::Rtcm3 {
            reader,
            decoder,
            cursor,
        } = &stream.state
        else {
            panic!("format")
        };
        assert_eq!(
            decoder.station_id(),
            0,
            "decoder error resets its active ID"
        );
        assert_eq!(
            stream.station_id(),
            Some(611),
            "stream ID is not copied on error"
        );
        let read = stream.pushed;
        let discard = read - cursor;
        let returned = 2 * frame.len() as u64;
        assert_eq!(
            read,
            reader.stats().skipped_bytes + returned + reader.pending_len() as u64
        );
        stream.stop().unwrap();
        let InputState::Rtcm3 { reader, .. } = &stream.state else {
            panic!("format")
        };
        assert_eq!(
            read,
            reader.stats().skipped_bytes + returned + reader.pending_len() as u64 + discard
        );
        assert_eq!(
            reader.stats().skipped_bytes,
            0,
            "discard is not parser skip"
        );
    }

    #[test]
    fn rtcm_crc_rewind_does_not_slide_budget_through_queued_data() {
        let options = ConvertOptions::default();
        let frame = station_frame();
        let payload = [vec![0x3f, 0x50], frame.clone(), vec![0; 500]].concat();
        let mut outer = Rtcm3Frame::from_payload(&payload).unwrap().to_bytes();
        *outer.last_mut().unwrap() ^= 1;
        let inner_end = 4000 + 3 + 2 + frame.len();
        let third_end = inner_end + 4096;
        let unknown = Rtcm3Frame::from_payload(&[0x3f, 0x50]).unwrap().to_bytes();
        for prefix in [0, 1, 8, frame.len() - 1] {
            let mut payload = [vec![0; 4000], outer.clone(), unknown.clone()].concat();
            payload.resize(
                if prefix == 0 {
                    third_end + 10
                } else {
                    third_end - prefix
                },
                0,
            );
            payload.extend(&frame);
            payload.resize(9000, 0);
            let input = Bytes(payload);
            let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
            stream.open(&input, 0, 0).unwrap();
            assert!(stream.next().unwrap().unwrap().is_empty());
            assert_eq!(
                stream.next().unwrap().unwrap().len(),
                1,
                "inner positive after rewind"
            );
            assert!(
                stream.next().unwrap().unwrap().is_empty(),
                "fixed target inside queued noise/header/payload/CRC"
            );
            let InputState::Rtcm3 { cursor, reader, .. } = &stream.state else {
                panic!("format")
            };
            assert_eq!(*cursor, third_end as u64);
            assert_eq!(
                reader.stats().frames,
                2,
                "queued next frame still undecoded"
            );
            assert_eq!(stream.next().unwrap().unwrap().len(), 1);
            let InputState::Rtcm3 { cursor, reader, .. } = &mut stream.state else {
                panic!("format")
            };
            assert_eq!(reader.stats().bad_crc, 1);
            *cursor = u64::MAX;
            assert!(stream.next().is_err(), "checked call target");
        }
    }

    #[test]
    fn cross_file_crc_recovery_holds_buffer_contract_without_seek_parity() {
        // Known difference KD-RC1 of `crate::rtcm3::Rtcm3Reader` (a candidate that spans
        // files): no claim of parity with C. Controlled corruption, no C failed-seek
        // oracle. Retained prefix can precede current source; only reader recovery and
        // bounded I/O checked.
        let frame = station_frame();
        let mut payload = vec![0; 400];
        payload[9..9 + frame.len()].copy_from_slice(&frame);
        let mut outer = Rtcm3Frame::from_payload(&payload).unwrap().to_bytes();
        *outer.last_mut().unwrap() ^= 1;
        let options = ConvertOptions::default();
        for chunk in [1, READ_CHUNK_BYTES] {
            let first = read_input(outer[..32].to_vec(), chunk);
            let tail = read_input(outer[32..].to_vec(), chunk);
            let mut stream = InputStream::new(InputFormat::Rtcm3, &options).unwrap();
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none());
            stream.close();
            stream.open(&tail, 1, 0).unwrap();
            assert_eq!(stream.next().unwrap().unwrap().len(), 1);
            assert!(stream.next().unwrap().is_none());
            let InputState::Rtcm3 { reader, .. } = &stream.state else {
                panic!("format")
            };
            assert_eq!(reader.stats().bad_crc, 1);
            assert_eq!(reader.stats().frames, 1);
            assert_eq!(stream.pushed, outer.len() as u64);
        }
    }

    #[test]
    fn a_stopped_input_gives_no_more_frames() {
        // Source: RTKLIB-EX source, read. C reads one message at a time and no byte after
        // the stop: the second frame of the stopped input never reaches the next input.
        let options = ConvertOptions::default();
        let first = Bytes([epoch_frame(), epoch_frame()].concat());
        let second = Bytes(Vec::new());
        let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
        stream.open(&first, 0, 0).unwrap();
        assert!(stream.next().unwrap().is_some());
        stream.stop().unwrap();
        stream.open(&second, 1, 0).unwrap();
        assert!(stream.next().unwrap().is_none());

        // Known difference KD-CI2 of `crate::convert`: natural EOF retains the split
        // frame. C does not resume a short read at the old offset, so the last assert (an
        // event from the split frame) differs from C. Expected values follow the rule of
        // this crate.
        let frame = epoch_frame();
        let (head, tail) = frame.split_at(frame.len() / 2);
        let first = Bytes([epoch_frame(), head.to_vec()].concat());
        let second = Bytes(tail.to_vec());
        let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
        stream.open(&first, 0, 0).unwrap();
        assert!(stream.next().unwrap().is_some());
        assert!(stream.next().unwrap().is_none());
        stream.close();
        stream.open(&second, 1, 0).unwrap();
        assert!(stream.next().unwrap().is_some());
    }

    /// Read-only source with bounded chunks and deterministic I/O faults.
    pub(crate) struct ReadInput {
        bytes: Vec<u8>,
        chunk: usize,
        interrupt: bool,
        pub(crate) error_after: Option<usize>,
        open_error: bool,
    }

    struct TestReader<'a> {
        input: &'a ReadInput,
        read: usize,
        interrupted: bool,
    }

    impl Read for TestReader<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.input.interrupt && !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.input.error_after.is_some_and(|n| self.read >= n) {
                return Err(io::Error::other("test read failure"));
            }
            let count = out
                .len()
                .min(self.input.chunk)
                .min(self.input.bytes.len() - self.read);
            out[..count].copy_from_slice(&self.input.bytes[self.read..self.read + count]);
            self.read += count;
            Ok(count)
        }
    }

    impl ConvertInput for ReadInput {
        fn name(&self) -> &str {
            "read-only"
        }

        fn open(&self) -> io::Result<Box<dyn Read + '_>> {
            if self.open_error {
                return Err(io::Error::other("test open failure"));
            }
            Ok(Box::new(TestReader {
                input: self,
                read: 0,
                interrupted: false,
            }))
        }
    }

    pub(crate) fn read_input(bytes: Vec<u8>, chunk: usize) -> ReadInput {
        ReadInput {
            bytes,
            chunk,
            interrupt: false,
            error_after: None,
            open_error: false,
        }
    }

    /// Known difference KD-CI2 of `crate::convert`: a frame cut inside its header, body or
    /// checksum between two inputs is kept here; C does not resume such a read, so the
    /// asserts on the events after the cut differ from C (a cut of one byte, inside the
    /// sync bytes, is not claimed). Expected values follow the rule of this crate.
    #[test]
    fn natural_eof_keeps_header_body_and_checksum_fragments() {
        let frame = epoch_frame();
        let options = ConvertOptions::default();
        for cut in 1..frame.len() {
            let first = Bytes(frame[..cut].to_vec());
            let second = Bytes(frame[cut..].to_vec());
            let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none(), "cut {cut}");
            stream.close();
            stream.open(&second, 1, 0).unwrap();
            assert_eq!(stream.next().unwrap().unwrap().len(), 1, "cut {cut}");
            assert_eq!(stream.frame_origin(), Some((0, 0)), "cut {cut}");
        }
        let pieces: Vec<_> = frame.iter().map(|b| Bytes(vec![*b])).collect();
        let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
        for (index, piece) in pieces.iter().enumerate() {
            stream.open(piece, index, 0).unwrap();
            assert_eq!(stream.next().unwrap().is_some(), index + 1 == pieces.len());
            stream.close();
        }
    }

    #[test]
    fn replay_gap_and_offset_drop_old_framing() {
        let options = ConvertOptions::default();
        let frame = epoch_frame();
        let first = Bytes(frame[..4].to_vec());
        for (index, offset) in [(2, 0), (1, 1)] {
            let tail = Bytes([vec![0; offset], frame[4..].to_vec()].concat());
            let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none());
            stream.close();
            stream.open(&tail, index, offset as u64).unwrap();
            assert!(
                stream.next().unwrap().is_none(),
                "index {index} offset {offset}"
            );
        }
    }

    #[test]
    fn replay_discard_uses_read_and_propagates_failures() {
        let options = ConvertOptions::default();
        let mut input = read_input([vec![0; 9], epoch_frame()].concat(), 1);
        input.interrupt = true;
        let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
        stream.open(&input, 0, 9).unwrap();
        assert_eq!(stream.next().unwrap().unwrap().len(), 1);
        assert_eq!(stream.frame_origin(), Some((0, 9)));
        let mut short = read_input(vec![0; 2], 1);
        for (open_error, error_after, kind) in [
            (true, None, io::ErrorKind::Other),
            (false, Some(1), io::ErrorKind::Other),
            (false, None, io::ErrorKind::UnexpectedEof),
        ] {
            short.open_error = open_error;
            short.error_after = error_after;
            let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
            assert_eq!(stream.open(&short, 0, 3).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn byte_coordinate_overflow_is_an_io_error() {
        let input = Bytes(vec![0]);
        let options = ConvertOptions::default();
        let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
        stream.open(&input, 0, 0).unwrap();
        stream.pushed = u64::MAX;
        assert_eq!(stream.next().unwrap_err().kind(), io::ErrorKind::Other);
    }

    #[test]
    fn zero_event_frame_advances_suffix_without_replaying_nav_time() {
        // Source: RTKLIB-EX source, read. NAV-TIMEGPS with flags 3 sets the time of the
        // decoder and gives no event. Known difference KD-CI2 of `crate::convert`: the
        // epoch frame is cut after 4 bytes between the inputs and is kept here; C does not
        // resume such a read, so the event assert after the cut differs from C. Expected
        // values follow the rule of this crate.
        let nav = Frame::new(
            NavTimeGps::CLASS,
            NavTimeGps::ID,
            nav_payload(10_000, 0, 2000, 3, 16),
        )
        .unwrap()
        .to_bytes();
        let epoch = epoch_frame();
        let first = Bytes([nav.clone(), epoch[..4].to_vec()].concat());
        let tail = Bytes(epoch[4..].to_vec());
        let options = ConvertOptions::default();
        let seed = Time::from_gps_week(2000, 5.0).unwrap();
        let mut scan = InputStream::new(InputFormat::Ubx, &options).unwrap();
        scan.set_time(Some(seed));
        scan.open(&first, 0, 0).unwrap();
        assert!(scan.next().unwrap().unwrap().is_empty());
        assert_eq!(scan.decoder_time(), Some(seed + 5.0));
        assert!(scan.next().unwrap().is_none());
        scan.close();
        scan.open(&tail, 1, 0).unwrap();
        assert_eq!(scan.next().unwrap().unwrap().len(), 1);
        assert_eq!(scan.frame_origin(), Some((0, nav.len() as u64)));
        let mut replay = InputStream::new(InputFormat::Ubx, &options).unwrap();
        replay.set_time(Some(seed));
        replay.open(&first, 0, nav.len() as u64).unwrap();
        assert!(replay.next().unwrap().is_none());
        assert_eq!(
            replay.decoder_time(),
            Some(seed),
            "discarded NAV time stays excluded"
        );
    }

    /// Synthetic outer checksum fault; valid NAV time and epoch wholly inside it.
    pub(crate) fn rejected_candidate() -> (Vec<u8>, u64) {
        let inner = Frame::new(
            NavTimeGps::CLASS,
            NavTimeGps::ID,
            nav_payload(10_000, 0, 2000, 3, 16),
        )
        .unwrap()
        .to_bytes();
        let mut outer = Frame::new(
            0xff,
            0xff,
            [inner.clone(), epoch_frame(), vec![0; 8]].concat(),
        )
        .unwrap()
        .to_bytes();
        *outer.last_mut().unwrap() ^= 1;
        (outer, (6 + inner.len()) as u64)
    }

    /// Known differences KD-CI2 of `crate::convert` and KD-UF1 of [`crate::ubx`]: the
    /// rejected frame is cut one byte before its end between two inputs and is kept here;
    /// after its checksum fails the search goes on one byte after its first sync byte, so
    /// the NAV time and the epoch inside it set the decoder time and give the event. C
    /// does not resume such a read and discards a whole candidate whose checksum fails, so
    /// the asserts on the decoder time and the events after the cut differ from C.
    /// Expected values follow the rule of this crate.
    #[test]
    fn rejected_candidate_across_eof_keeps_search_causality() {
        let options = ConvertOptions::default();
        let (outer, inner_end) = rejected_candidate();
        for chunk in [1, READ_CHUNK_BYTES] {
            let cut = outer.len() - 1;
            let first = read_input(outer[..cut].to_vec(), chunk);
            let second = read_input(outer[cut..].to_vec(), chunk);
            let mut stream = InputStream::new(InputFormat::Ubx, &options).unwrap();
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none());
            stream.close();
            stream.open(&second, 1, 0).unwrap();
            assert!(stream.next().unwrap().unwrap().is_empty());
            assert_eq!(stream.frame_origin(), Some((0, 0)));
            assert_eq!(
                stream.decoder_time(),
                Some(Time::from_gps_week(2000, 10.0).unwrap())
            );
            assert_eq!(
                match &stream.state {
                    InputState::Ubx { reader, .. } => reader.stats().bad_checksums,
                    _ => 0,
                },
                1
            );
            assert_eq!(stream.next().unwrap().unwrap().len(), 1);
            assert_eq!(stream.frame_origin(), Some((0, inner_end)));
            assert_eq!(
                match &stream.state {
                    InputState::Ubx { reader, .. } => reader.stats().frames,
                    _ => 0,
                },
                2
            );
        }
    }
}
