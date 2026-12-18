// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The input of the converter: one decoder over the bytes of the inputs, one message at a
//! time.
//!
//! C: the stream file of the converter, `gen_strfile` (`src/convrnx.c:165`),
//! `input_strfile` (`src/convrnx.c:260`), `open_strfile` (`src/convrnx.c:306`) and
//! `close_strfile` (`src/convrnx.c:340`), for the UBX format. The decoder and the frame
//! reader live from the first input to the last, as the raw data of C do, so the state of
//! the decoder passes from one input to the next.
//! Byte framing across files differs: KD-CI2 of [`crate::convert`].
//!
//! One call of [`InputStream::next`] reads one frame and gives the events that it makes,
//! as one call of C `input_strfile` decodes one message. The caller can stop after a frame
//! and the decoder holds no later one.
//!
//! Known difference from C:
//!
//! - KD-CI1. C sets the stream time after each message of type 1 or more
//!   (`src/convrnx.c:283-284`). This stream sets it after a frame that gives an epoch
//!   event, or a navigation event while the decoder had a time. The TRK frames aside,
//!   which this library does not read (C takes epochs, navigation data and the time from
//!   them, `src/rcv/ublox.c:722`, `837`, `1385-1387`), the two rules differ only at these
//!   frames. C counts them and they give no event here: the UTC values of GLONASS
//!   string 5 (KG3 of [`crate::navmsg::glonass`]); the UTC page 102 of a BeiDou
//!   GEO satellite (KB3 of [`crate::navmsg::beidou`]); a new F/NAV ephemeris of Galileo
//!   (KE2 of [`crate::navmsg::galileo_inav`]); an ephemeris that C gives again with the
//!   receiver option `-EPHALL` (`src/rcv/ublox.c:861`, `985`, `1100`, `1152`), which the
//!   UBX decoder does not read; a malformed RAWX or RXM-RAW frame that C still takes (K3
//!   of [`crate::ubx::rawx`], KD-U6-1 of [`crate::ubx::rxm_raw`]). They give an event
//!   here and C does not count them: an I/NAV ephemeris of Galileo with the receiver
//!   option `-GALFNAV` (`src/rcv/ublox.c:928`); a BeiDou record or D1 ionosphere that C
//!   loses after the page 102 of a GEO satellite (KB3). The two times differ only from
//!   such a frame to the next frame that sets the time on both sides, and only when a
//!   NAV-SOL or NAV-TIMEGPS message moved the decoder time after the last such frame. A
//!   frame that gives data on both sides sets the time on both sides, so inside one input
//!   the time screens (`-ts`, `-te`) take the same data, for times that only go forward.
//!   Output bytes can differ in two cases. First, an input ends while the times differ:
//!   the next input starts the decoder with another time (`src/convrnx.c:322`), so its
//!   SBAS messages and GLONASS records before its first epoch or NAV message get other
//!   times (time of week of the SBAS log line, `tof` of the SBAS and GLONASS records,
//!   and, through the screen of `convsbs` (`src/convrnx.c:1204`), the SBAS records
//!   that the approximate position uses); with `-ts` or `-te`, whether an input is
//!   read at all can differ too (C `mask`, `src/convrnx.c:777`, `1399`: its data and
//!   its `log:` comment line). Second, the first time of the stream (`str->tstart`,
//!   `src/convrnx.c:298-300`) differs, because its frame on one side is such a frame:
//!   pass 2 starts the decoder with it (`src/convrnx.c:1357`), with the same effect on
//!   the messages before the first epoch or NAV message, and the time keywords of the
//!   output paths take it (`src/convrnx.c:1343`). With `-ts` the stream starts at
//!   `ts` - 1 s on both sides (`src/convrnx.c:1325`) and the first message sets the
//!   first time the same way on both sides, so the second case needs no `-ts`.

use std::io::{self, Read};

use rtklib2_core::time::Time;

use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;

use super::options::{ConvertInput, ConvertOptions, InputFormat};
use crate::raw::RawEvent;
use crate::ubx::FrameReader;
use crate::ubx::decoder::UbxDecoder;
use crate::ubx::rawx::{CodeChoice, sig_idx};

/// Bytes that one read of a source asks for.
const READ_CHUNK_BYTES: usize = 1 << 16;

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
/// decoder gives the signal (UBX: `sig_idx`, `src/rcv/ublox.c:284-300`). `None`: the
/// decoder drops the signal.
pub(crate) fn slot(format: InputFormat, system: System, code: Code) -> Option<usize> {
    match format {
        InputFormat::Ubx => sig_idx(system, code),
    }
}

/// The decoder, the reader and the open source of the converter input.
pub(crate) struct InputStream<'a> {
    reader: FrameReader,
    decoder: UbxDecoder,
    source: Option<Box<dyn Read + 'a>>,
    starts: Vec<SourceStart>,
    pushed: u64,
    /// End of preceding parser frame, also one with no events; not current sync.
    search_start: u64,
    frame_origin: Option<(usize, u64)>,
    last_input: Option<usize>,
    /// The time of the stream (C `str->time`): see [`InputStream::next`]; `None` is C time 0.
    time: Option<Time>,
    /// The first time that the stream had after a read (C `str->tstart`).
    first_time: Option<Time>,
}

impl<'a> InputStream<'a> {
    /// A stream with no input open and no time. The decoder takes the code choice of the
    /// receiver options (`-MULTICODE`) and the slot rule of C: one signal for each slot of
    /// `sig_idx`, the last one, in slot order (`src/rcv/ublox.c:534-541`), and the lock state
    /// of each slot (`src/rcv/ublox.c:503-516`), so every pass sees the codes, values and
    /// LLI of the epochs of C (K1 of `crate::ubx::rawx`).
    pub(crate) fn new(format: InputFormat, options: &ConvertOptions) -> InputStream<'a> {
        let choice = CodeChoice::from_options(&options.receiver_options);
        let decoder = match format {
            InputFormat::Ubx => UbxDecoder::with_slot_rule(choice),
        };
        InputStream {
            reader: FrameReader::new(),
            decoder,
            source: None,
            starts: Vec::new(),
            pushed: 0,
            search_start: 0,
            frame_origin: None,
            last_input: None,
            time: None,
            first_time: None,
        }
    }

    /// Sets the time of the stream (C `str->time=...`, `src/convrnx.c:1325`, `1357`).
    pub(crate) fn set_time(&mut self, time: Option<Time>) {
        self.time = time;
    }

    /// The time of the stream (see [`InputStream::next`]), or the time that was set.
    pub(crate) fn time(&self) -> Option<Time> {
        self.time
    }

    /// The first time that the stream had after a call of [`InputStream::next`], also a
    /// time that was set before it (C `str->tstart`, `src/convrnx.c:298-300`).
    pub(crate) fn first_time(&self) -> Option<Time> {
        self.first_time
    }

    /// The decoder, for the values that it keeps (the GLONASS channels, the Galileo
    /// ionosphere).
    pub(crate) fn decoder(&self) -> &UbxDecoder {
        &self.decoder
    }

    /// Opens an input at original byte offset; an input that is open is closed first.
    /// Discarded prefix is never decoded. A short prefix is an I/O error. An input that
    /// cannot be opened is an error (KD-CS1 of [`crate::convert::scan::scan`]). The decoder
    /// takes the time of the stream, when it has one, as the time of the messages until the
    /// next epoch or NAV-SOL or NAV-TIMEGPS message with a valid time (C
    /// `str->raw.time=str->time`, `src/convrnx.c:322`).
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
        if offset != 0 || self.last_input.and_then(|i| i.checked_add(1)) != Some(index) {
            self.reset_framing();
        }
        self.starts.push(SourceStart {
            index,
            pushed: self.pushed,
            offset,
        });
        self.last_input = Some(index);
        self.source = Some(source);
        if let Some(time) = self.time {
            self.decoder.set_time(time); // src/convrnx.c:322
        }
        Ok(())
    }

    /// Closes the input that is open.
    pub(crate) fn close(&mut self) {
        self.source = None;
    }

    /// Stops the input at the end time: closes it and drops every byte that the reader
    /// holds. C reads a message at a time and no byte of a stopped input
    /// (`src/convrnx.c:1408`, `1423`), so the next input starts at its own first byte.
    /// [`InputStream::close`] at natural EOF keeps partial framing: KD-CI2 of
    /// [`crate::convert`].
    pub(crate) fn stop(&mut self) {
        self.source = None;
        self.reset_framing();
    }

    fn reset_framing(&mut self) {
        self.reader = FrameReader::new();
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

    /// Reads the next frame and gives the events that its decoding makes (no event for a
    /// message that gives none), or `None` at the end of the input. After a frame that
    /// gives an epoch event, or a navigation event while the decoder had a time before the
    /// frame, the time of the stream is the time of the decoder: C sets `str->time` to
    /// `raw->time` after each message of type 1 or more (`src/convrnx.c:283-284`); a
    /// message that waits for the first time has the C time 0 there, so it sets none
    /// (KD-CI1, module doc). A read error is an error (KD-CS1 of
    /// [`crate::convert::scan::scan`]).
    pub(crate) fn next(&mut self) -> io::Result<Option<Vec<RawEvent>>> {
        let had_time = self.decoder.time().is_some();
        let frame = loop {
            if let Some(frame) = self.reader.next_frame() {
                // Rejected outer candidate can reveal earlier buffered inner frame.
                // Retain full search span to preserve discovery input on replay.
                let unread =
                    u64::try_from(self.reader.unread_len()).map_err(|_| coordinate_error())?;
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
                break Some(frame);
            }
            if !self.read_chunk()? {
                break None;
            }
        };
        let events = frame.map(|frame| {
            let mut events = Vec::new();
            self.decoder.push_frame(&frame, &mut events);
            events
        });
        let sets_time = |event: &RawEvent| match event {
            RawEvent::Epoch(_) => true,
            RawEvent::Navigation(_) => had_time,
            // C type 0 (src/rcv/ublox.c:1363): no stream time.
            RawEvent::TimeMark(_) | RawEvent::Station(_) => false,
        };
        if events.iter().flatten().any(sets_time) {
            self.time = self.decoder.time();
        }
        if self.first_time.is_none() {
            self.first_time = self.time;
        }
        Ok(events)
    }

    /// Reads bytes of the source into the frame reader; `false` at the end of the input or
    /// when no input is open.
    fn read_chunk(&mut self) -> io::Result<bool> {
        let Some(source) = self.source.as_mut() else {
            return Ok(false);
        };
        let mut chunk = vec![0; READ_CHUNK_BYTES];
        loop {
            match source.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(count) => {
                    self.pushed = self
                        .pushed
                        .checked_add(u64::try_from(count).map_err(|_| coordinate_error())?)
                        .ok_or_else(coordinate_error)?;
                    self.reader.push(&chunk[..count]);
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

    #[test]
    fn a_stopped_input_gives_no_more_frames() {
        // C reads one message at a time and no byte after the stop (`src/convrnx.c:1408`,
        // `1423`): the second frame of the stopped input never reaches the next input.
        let options = ConvertOptions::default();
        let first = Bytes([epoch_frame(), epoch_frame()].concat());
        let second = Bytes(Vec::new());
        let mut stream = InputStream::new(InputFormat::Ubx, &options);
        stream.open(&first, 0, 0).unwrap();
        assert!(stream.next().unwrap().is_some());
        stream.stop();
        stream.open(&second, 1, 0).unwrap();
        assert!(stream.next().unwrap().is_none());

        // Natural EOF retains split frame: KD-CI2 of `crate::convert`. C input_ubxf
        // does not resume a short read at old offset (src/rcv/ublox.c:1480-1489).
        let frame = epoch_frame();
        let (head, tail) = frame.split_at(frame.len() / 2);
        let first = Bytes([epoch_frame(), head.to_vec()].concat());
        let second = Bytes(tail.to_vec());
        let mut stream = InputStream::new(InputFormat::Ubx, &options);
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

    #[test]
    fn natural_eof_keeps_header_body_and_checksum_fragments() {
        let frame = epoch_frame();
        let options = ConvertOptions::default();
        for cut in 1..frame.len() {
            let first = Bytes(frame[..cut].to_vec());
            let second = Bytes(frame[cut..].to_vec());
            let mut stream = InputStream::new(InputFormat::Ubx, &options);
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none(), "cut {cut}");
            stream.close();
            stream.open(&second, 1, 0).unwrap();
            assert_eq!(stream.next().unwrap().unwrap().len(), 1, "cut {cut}");
            assert_eq!(stream.frame_origin(), Some((0, 0)), "cut {cut}");
        }
        let pieces: Vec<_> = frame.iter().map(|b| Bytes(vec![*b])).collect();
        let mut stream = InputStream::new(InputFormat::Ubx, &options);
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
            let mut stream = InputStream::new(InputFormat::Ubx, &options);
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
        let mut stream = InputStream::new(InputFormat::Ubx, &options);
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
            let mut stream = InputStream::new(InputFormat::Ubx, &options);
            assert_eq!(stream.open(&short, 0, 3).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn byte_coordinate_overflow_is_an_io_error() {
        let input = Bytes(vec![0]);
        let options = ConvertOptions::default();
        let mut stream = InputStream::new(InputFormat::Ubx, &options);
        stream.open(&input, 0, 0).unwrap();
        stream.pushed = u64::MAX;
        assert_eq!(stream.next().unwrap_err().kind(), io::ErrorKind::Other);
    }

    #[test]
    fn zero_event_frame_advances_suffix_without_replaying_nav_time() {
        // NAV-TIMEGPS flags 3 set raw->time with return 0 (src/rcv/ublox.c:581-584).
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
        let mut scan = InputStream::new(InputFormat::Ubx, &options);
        scan.set_time(Some(seed));
        scan.open(&first, 0, 0).unwrap();
        assert!(scan.next().unwrap().unwrap().is_empty());
        assert_eq!(scan.decoder.time(), Some(seed + 5.0));
        assert!(scan.next().unwrap().is_none());
        scan.close();
        scan.open(&tail, 1, 0).unwrap();
        assert_eq!(scan.next().unwrap().unwrap().len(), 1);
        assert_eq!(scan.frame_origin(), Some((0, nav.len() as u64)));
        let mut replay = InputStream::new(InputFormat::Ubx, &options);
        replay.set_time(Some(seed));
        replay.open(&first, 0, nav.len() as u64).unwrap();
        assert!(replay.next().unwrap().is_none());
        assert_eq!(
            replay.decoder.time(),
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

    #[test]
    fn rejected_candidate_across_eof_keeps_search_causality() {
        let options = ConvertOptions::default();
        let (outer, inner_end) = rejected_candidate();
        for chunk in [1, READ_CHUNK_BYTES] {
            let cut = outer.len() - 1;
            let first = read_input(outer[..cut].to_vec(), chunk);
            let second = read_input(outer[cut..].to_vec(), chunk);
            let mut stream = InputStream::new(InputFormat::Ubx, &options);
            stream.open(&first, 0, 0).unwrap();
            assert!(stream.next().unwrap().is_none());
            stream.close();
            stream.open(&second, 1, 0).unwrap();
            assert!(stream.next().unwrap().unwrap().is_empty());
            assert_eq!(stream.frame_origin(), Some((0, 0)));
            assert_eq!(
                stream.decoder.time(),
                Some(Time::from_gps_week(2000, 10.0).unwrap())
            );
            assert_eq!(stream.reader.stats().bad_checksums, 1);
            assert_eq!(stream.next().unwrap().unwrap().len(), 1);
            assert_eq!(stream.frame_origin(), Some((0, inner_end)));
            assert_eq!(stream.reader.stats().frames, 2);
        }
    }
}
