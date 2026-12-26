// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! The replay of an input file by its time tag file (`::T`): the read side of the file
//! stream of RTKLIB-EX. A read gives the bytes of the data file up to the position of
//! the first record whose tick is above the target tick,
//! `(tick - tick of the open) * speed + start * 1000` in ms (compared as RTKLIB-EX
//! does, with the wrap of 32 bits), and sets the clock to the time of that record. It
//! sets no time at the end tick 4294967295: at the end of the time tag file and at a
//! record with that tick.
//!
//! Known differences: KD-S9, KD-S10, KD-S11, KD-S13 and KD-S14, and KD-S4 for the
//! message at the end, in the [module documentation of `stream`](crate::stream).

use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read};

use rtklib2_core::time::Time;
use rtklib2_formats::timetag::{
    ENCODED_HEADER_LEN, PositionSize, TagHeader, TagRecord, decode_header, decode_record,
};

use crate::Error;
use crate::clock::Clock;
use crate::file::{END_TEXT, tag_name};
use crate::file_write::position_size;
use crate::path::FilePath;

/// The tick of the end of the time tag file (the largest 32-bit value).
const END_TICK: u32 = u32::MAX;

/// Most bytes of a record: the tick of 4 bytes and a position of 8 bytes.
const MAX_RECORD_LEN: usize = PositionSize::Eight.record_len();

/// Milliseconds in a second: the tick of a record and the start offset `::+` are
/// counted in ms.
const MS_PER_SECOND: f64 = 1000.0;

/// The ms of one tick unit in seconds.
const SECONDS_PER_MS: f64 = 0.001;

/// Reads the header of a time tag file from `reader`: at most 76 bytes, then the decode
/// of the header. A header that is short or bad gives an error of kind `InvalidData`
/// (KD-S11).
fn read_header(reader: &mut impl Read) -> io::Result<TagHeader> {
    let mut bytes = Vec::with_capacity(ENCODED_HEADER_LEN);
    reader
        .take(ENCODED_HEADER_LEN as u64)
        .read_to_end(&mut bytes)?;
    decode_header(&bytes).map_err(|error| io::Error::new(ErrorKind::InvalidData, error.to_string()))
}

/// Opens the time tag file `tag_name` and reads its header (see `read_header`).
pub(crate) fn read_tag_header(tag_name: &str) -> io::Result<TagHeader> {
    read_header(&mut File::open(tag_name)?)
}

/// An input file that is replayed by its time tag file.
#[derive(Debug)]
pub(crate) struct Replay {
    /// The data file.
    data: File,
    /// The time tag file after its header: one reader for the header and the records,
    /// as in RTKLIB-EX.
    tag: BufReader<File>,
    /// The size of a position in a record.
    size: PositionSize,
    /// The start offset in ms.
    start_ms: f64,
    /// The replay speed.
    speed: f64,
    /// The tick at the open.
    open_tick: u32,
    /// The tick of the next record; [`END_TICK`] after the end of the
    /// time tag file.
    tick_n: u32,
    /// The position of the next record: the limit of a read. A position of 8 bytes is
    /// taken as a signed 64-bit value, so 2^63 or more is negative (KD-S13).
    fpos_n: i64,
    /// The bytes read from the data file.
    position: u64,
    /// The end-of-file indicator of the data file.
    data_end: bool,
    /// The time tag file has ended: no record is read any more (KD-S14).
    tag_end: bool,
    /// The start time of the time tag file in UTC.
    start_utc: Time,
    clock: Clock,
    /// The status text of the last read.
    message: Option<String>,
}

impl Replay {
    /// Opens the data file `name` and its time tag file, reads the header and sets
    /// `clock` to its start time. `file` gives the start offset, the speed and the size
    /// of a position.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with `name` when the data file cannot be opened (checked first),
    /// and with the name of the time tag file when that cannot be opened or
    /// read, or has a short or bad header (KD-S11).
    pub(crate) fn open(name: &str, file: &FilePath, clock: &Clock) -> Result<Replay, Error> {
        let open_tick = clock.tick();
        let data = File::open(name).map_err(|error| Error::Open {
            path: name.to_owned(),
            error,
        })?;
        let tag_path = tag_name(name);
        let tag_error = |error| Error::Open {
            path: tag_path.clone(),
            error,
        };
        let mut tag = BufReader::new(File::open(&tag_path).map_err(tag_error)?);
        let header = read_header(&mut tag).map_err(tag_error)?;
        let start_utc = header.start.gps_to_utc();
        clock.set(start_utc);
        Ok(Replay {
            data,
            tag,
            size: position_size(file.tag_position_bytes),
            start_ms: file.start * MS_PER_SECOND,
            speed: file.speed,
            open_tick,
            tick_n: 0,
            fpos_n: 0,
            position: 0,
            data_end: false,
            tag_end: false,
            start_utc,
            clock: clock.clone(),
            message: None,
        })
    }

    /// The status text of the last read: `T<seconds>s` while records are due, `end of
    /// file` at the end of the time tag file or of the data file and at a record with
    /// the end tick 4294967295.
    pub(crate) fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Reads the bytes of the data file up to the position of the next record whose
    /// tick is above the target tick. It gives 0 bytes while no record is due.
    ///
    /// # Errors
    ///
    /// The error of a failed read of the time tag file or the data file, or of the size
    /// of the data file (KD-S9).
    pub(crate) fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // The cast cuts a value outside 0 to `u32::MAX` (KD-S10).
        let elapsed = self.clock.tick().wrapping_sub(self.open_tick);
        let target = (f64::from(elapsed) * self.speed + self.start_ms) as u32;
        // The compare of RTKLIB-EX, with the wrap of 32 bits. After the end of
        // the time tag file it holds for the end tick while the target tick is below
        // 2^31 or is `u32::MAX` (KD-S14).
        let mut ended = false;
        while (self.tick_n.wrapping_sub(target) as i32) <= 0 {
            // No record is read after the end of the time tag file (KD-S14).
            let record = if self.tag_end {
                None
            } else {
                self.next_record()?
            };
            match record {
                Some(record) => {
                    self.tick_n = record.tick;
                    // RTKLIB-EX takes a `long`, here of 64 bits (KD-S13).
                    self.fpos_n = record.position.cast_signed();
                }
                None => {
                    ended = true;
                    break;
                }
            }
        }
        if ended {
            // The limit is the size of the data file now; as the seek of RTKLIB-EX,
            // this clears the end-of-file indicator of the data file.
            self.tag_end = true;
            self.tick_n = END_TICK;
            self.fpos_n = i64::try_from(self.data.metadata()?.len()).unwrap_or(i64::MAX);
            self.data_end = false;
        }
        if self.tick_n == END_TICK {
            // Also for a record with the end tick.
            self.message = Some(END_TEXT.to_owned());
        } else {
            // The target tick as a signed 32-bit value, in seconds, as RTKLIB-EX
            // prints it.
            let seconds = f64::from(target as i32) * SECONDS_PER_MS;
            self.message = Some(format!("T{seconds:+.1}s"));
            let record_seconds = f64::from(self.tick_n as i32) * SECONDS_PER_MS;
            self.clock.set(self.start_utc + record_seconds);
        }
        // A limit before the read position gives no byte (KD-S10).
        let position = i64::try_from(self.position).unwrap_or(i64::MAX);
        let want = match u64::try_from(self.fpos_n.saturating_sub(position)) {
            Ok(want) => usize::try_from(want).map_or(buffer.len(), |want| want.min(buffer.len())),
            Err(_) => 0,
        };
        let mut count = 0;
        if want > 0 && !self.data_end {
            count = self.read_data(&mut buffer[..want])?;
            self.data_end = count < want;
        }
        if self.data_end {
            self.message = Some(END_TEXT.to_owned());
        }
        Ok(count)
    }

    /// Reads from the data file until `buffer` is full or the file ends, as the
    /// buffered read of the C library does, and counts the bytes in `position`.
    fn read_data(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut count = 0;
        while count < buffer.len() {
            match self.data.read(&mut buffer[count..]) {
                Ok(0) => break,
                Ok(read) => count += read,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => {
                    self.position += count as u64;
                    return Err(error);
                }
            }
        }
        self.position += count as u64;
        Ok(count)
    }

    /// Reads the next record of the time tag file. A missing or short
    /// record is the end of the time tag file: `None`.
    fn next_record(&mut self) -> io::Result<Option<TagRecord>> {
        let mut bytes = [0u8; MAX_RECORD_LEN];
        let bytes = &mut bytes[..self.size.record_len()];
        match self.tag.read_exact(bytes) {
            Ok(()) => decode_record(bytes, self.size)
                .map(Some)
                .map_err(io::Error::other),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use rtklib2_formats::timetag::encode_record;

    use super::*;
    use crate::path::{Direction, StreamPath, parse_file_path};
    use crate::stream::test_support::{
        Temp, copy_replay_files, log_tag_start, manual_start, stream_testdata,
    };
    use crate::stream::{ByteStream, StreamOptions, StreamState, open_stream};

    // The expected values are those of the made-up time tag file of the public log
    // `testdata/stream/ubx_20080526.ubx` (`testdata/reference/commands.txt`, section
    // 21; runs f2 and f3 replay it) and the rules of the replay of RTKLIB-EX (source,
    // read), worked by hand. The source is marked in each test: C stored run, hand
    // value from the RTKLIB-EX source.

    /// The buffer of `str2str` (RTKLIB-EX value).
    const BUFFER: usize = 32768;

    fn log() -> Vec<u8> {
        std::fs::read(stream_testdata("ubx_20080526.ubx")).expect("log")
    }

    /// The start time of the header in UTC, which a replay gives to the clock.
    fn header_utc() -> Time {
        log_tag_start().gps_to_utc()
    }

    /// A manual clock at any time and the tick `tick`.
    fn manual_clock(tick: u32) -> Clock {
        Clock::manual(manual_start(), tick)
    }

    /// Opens an input file path with its `::` options through `open_stream`.
    fn open(text: &str, clock: &Clock) -> Box<dyn ByteStream> {
        let file = parse_file_path(text).expect(text);
        let options = StreamOptions {
            clock: clock.clone(),
            ..StreamOptions::default()
        };
        open_stream(&StreamPath::File(file), Direction::Input, &options).expect(text)
    }

    /// The log path with the options, for example `::T::x10`.
    fn log_text(options: &str) -> String {
        format!("{}{options}", stream_testdata("ubx_20080526.ubx").display())
    }

    /// Reads blocks of 32768 bytes until `Ok(0)`: the sizes of the blocks and the bytes.
    fn read_blocks(stream: &mut dyn ByteStream) -> (Vec<usize>, Vec<u8>) {
        let mut sizes = Vec::new();
        let mut bytes = Vec::new();
        let mut buffer = vec![0u8; BUFFER];
        loop {
            match stream.read(&mut buffer).expect("read") {
                0 => return (sizes, bytes),
                count => {
                    sizes.push(count);
                    bytes.extend_from_slice(&buffer[..count]);
                }
            }
        }
    }

    /// Asserts that the clock is `seconds` after the start time of the header.
    fn assert_clock(clock: &Clock, seconds: f64) {
        let error = clock.now() - (header_utc() + seconds);
        assert!(error.abs() < 1e-6, "clock {error} s from {seconds} s");
    }

    // The first read at tick 0: the first record (tick 650, position 992) is above the
    // target tick 0, so its position is the limit (hand value from the RTKLIB-EX
    // source). Source: RTKLIB-EX source, read.
    #[test]
    fn first_read_gives_the_next_record() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T"), &clock);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[..992]);
    }

    // The message from the target tick, the clock from the tick of the record that
    // limits the read. Source: RTKLIB-EX source, read.
    #[test]
    fn read_sets_the_clock_to_the_record_time() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T"), &clock);
        // The open set the clock to the start time of the header.
        assert_clock(&clock, 0.0);
        read_blocks(stream.as_mut());
        assert_clock(&clock, 0.650);
        assert_eq!(stream.message().as_deref(), Some("T+0.0s"));
    }

    // A record whose tick equals the target is read (`<= 0`), so the limit is
    // the next record. Speed 10: 65 ms are 650 ticks, the tick of the first record.
    // Source: RTKLIB-EX source, read.
    #[test]
    fn read_at_a_record_tick_takes_the_next() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T::x10"), &clock);
        clock.advance(65);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(bytes, log()[..1984]);
        assert_eq!(stream.message().as_deref(), Some("T+0.7s"));
        assert_clock(&clock, 1.650);
    }

    // C run f3, file `tag_0109.ubx.tag`: the target tick is
    // `elapsed * speed + start * 1000`. At 400 ms with `::+100::x10` it is 104000, the
    // first record above it is (104650, 111995), and 70 ms later (105650, 113016).
    #[test]
    fn start_offset_reads_from_the_file_start() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T::+100::x10"), &clock);
        clock.advance(400);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [32768, 32768, 32768, 13691]);
        assert_eq!(bytes, log()[..111_995]);
        assert_eq!(stream.message().as_deref(), Some("T+104.0s"));
        assert_clock(&clock, 104.650);
        clock.advance(70);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1021]);
        assert_eq!(bytes, log()[111_995..113_016]);
    }

    // The elapsed tick is 32 bits and wraps. The tick of the open is 300 below the
    // largest value, and 1000 ms later the elapsed time is 1000, as from tick 0. The
    // wrap of the compare is held by `message_follows_the_c_format` and by the tests
    // at the target tick 2147483648. Source: RTKLIB-EX source, read.
    #[test]
    fn elapsed_tick_wraps() {
        let clock = manual_clock(u32::MAX - 300);
        let mut stream = open(&log_text("::T"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[992..1984]);
        assert_eq!(stream.message().as_deref(), Some("T+1.0s"));
    }

    // A negative speed gives a target below 0: the port cuts it to 0 (KD-S10), so the
    // replay stays at the start. RTKLIB-EX has no defined result for such a target.
    // Expected values follow the rule of rtklib2 (KD-S10 of the module documentation of
    // `crate::stream`).
    #[test]
    fn negative_speed_stays_at_the_start() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T::x-1"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        clock.advance(5000);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("T+0.0s"));
    }

    // 250 ms is 0.25 s, which the C print routine and Rust both round to even, `0.2`.
    // The start offset 3000000 s gives the target tick 3000000000, which a signed
    // 32-bit cast makes -1294967296: the message is `T-1294967.3s`, no record is due
    // (0 minus target is positive as a signed 32-bit value) and the clock stays at the
    // start. Source: RTKLIB-EX source, read.
    #[test]
    fn message_follows_the_c_format() {
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T"), &clock);
        clock.advance(250);
        read_blocks(stream.as_mut());
        assert_eq!(stream.message().as_deref(), Some("T+0.2s"));
        let clock = manual_clock(0);
        let mut stream = open(&log_text("::T::+3000000"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("T-1294967.3s"));
        assert_clock(&clock, 0.0);
    }

    /// A time tag file: the header of the stored file and the records.
    fn tag_bytes(records: &[(u32, u64)], size: PositionSize) -> Vec<u8> {
        let stored = std::fs::read(stream_testdata("ubx_20080526.ubx.tag")).expect("tag file");
        let mut bytes = stored[..ENCODED_HEADER_LEN].to_vec();
        for &(tick, position) in records {
            encode_record(TagRecord { tick, position }, size, &mut bytes).expect("record");
        }
        bytes
    }

    /// The text of the file `name` of the folder `dir` with the options `options`.
    fn text_in(dir: &Temp, name: &str, options: &str) -> String {
        format!("{}/{name}{options}", dir.text())
    }

    fn append(path: &std::path::Path, bytes: &[u8]) {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .expect("open to append");
        file.write_all(bytes).expect("append");
    }

    // At the end of the time tag file the limit is the size of the data file and the
    // message is `end of file` (RTKLIB-EX sets `end`: known difference KD-S4 of the
    // module documentation of `crate::stream`). No record is read after the end, so a
    // record that is added to the tag file is not used, and the bytes that are added to
    // the data file are read (KD-S14). The target tick 242000 is past the last record
    // (241650, 262144). At the end no time is set: the clock only moved with its
    // advance of 242 s. Source: RTKLIB-EX source, read.
    #[test]
    fn end_reads_data_that_grows() {
        let dir = Temp::new("replay-grows");
        std::fs::create_dir_all(&dir.0).unwrap();
        copy_replay_files(&dir, "ubx_20080526.ubx", "g.ubx");
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "g.ubx", "::T"), &clock);
        clock.advance(242_000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [BUFFER; 8]);
        assert_eq!(bytes, log());
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        assert_ne!(stream.state(), StreamState::Error);
        assert_clock(&clock, 242.0);
        let extra = vec![0xA5; 200];
        append(&dir.0.join("g.ubx"), &extra);
        append(
            &dir.0.join("g.ubx.tag"),
            &tag_bytes(&[(300_000, 262_244)], PositionSize::Four)[ENCODED_HEADER_LEN..],
        );
        clock.advance(10);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [200]);
        assert_eq!(bytes, extra);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
    }

    // The record (100, 0) is the write of 0 bytes of the start (C run f1): its
    // position is 0, so the read gives no byte, but the clock takes its
    // time. The next read takes the record (1100, 992).
    #[test]
    fn record_at_position_zero_gives_no_byte() {
        let dir = Temp::new("replay-zero");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("z.ubx"), &log()[..1984]).unwrap();
        let records = [(100, 0), (1100, 992), (2100, 1984)];
        std::fs::write(
            dir.0.join("z.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "z.ubx", "::T"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("T+0.0s"));
        assert_clock(&clock, 0.100);
        clock.advance(100);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[..992]);
    }

    // The data file is shorter than the position of its record. The read gives what the
    // file has and the message `end of file` (RTKLIB-EX sets `end`: known difference
    // KD-S4 of the module documentation of `crate::stream`); the indicator of the data
    // file stays set, so no byte is read until the end of the time tag file clears it
    // (a seek), when the bytes that were added are read. The first read has the limit
    // 400 (record (8000, 400)), the file has 250 bytes. Source: RTKLIB-EX source,
    // read.
    #[test]
    fn short_data_read_ends_until_the_tag_end() {
        let dir = Temp::new("replay-short");
        std::fs::create_dir_all(&dir.0).unwrap();
        copy_replay_files(&dir, "ubx_head.ubx", "s.ubx");
        let head = std::fs::read(stream_testdata("ubx_head.ubx")).unwrap();
        std::fs::write(dir.0.join("s.ubx"), &head[..250]).unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "s.ubx", "::T"), &clock);
        clock.advance(7000);
        let (sizes, mut bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [250]);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        append(&dir.0.join("s.ubx"), &head[250..]);
        clock.advance(500);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        clock.advance(1000);
        let (sizes, more) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [150]);
        bytes.extend_from_slice(&more);
        assert_eq!(bytes, head);
    }

    // `::P=8` reads the records with positions of 8 bytes. Source: RTKLIB-EX source,
    // read.
    #[test]
    fn eight_byte_positions_read_the_same() {
        let dir = Temp::new("replay-eight");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("e.ubx"), log()).unwrap();
        let records = [(650, 992), (1650, 1984), (2650, 2976)];
        std::fs::write(
            dir.0.join("e.ubx.tag"),
            tag_bytes(&records, PositionSize::Eight),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "e.ubx", "::T::P=8"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[992..1984]);
    }

    /// The error of the open of `text`.
    fn open_error(text: &str) -> Error {
        let file = parse_file_path(text).expect(text);
        let options = StreamOptions {
            clock: manual_clock(0),
            ..StreamOptions::default()
        };
        match open_stream(&StreamPath::File(file), Direction::Input, &options) {
            Err(error) => error,
            Ok(_) => panic!("{text}: opened"),
        }
    }

    // A missing data file or time tag file is an open error with its own name; with
    // both missing the data file is named, as RTKLIB-EX opens it first. A time tag file
    // of 60 bytes, or with a changed first byte, is a bad header: known difference
    // KD-S11 of the module documentation of `crate::stream`, expected values follow the
    // rule of rtklib2 (RTKLIB-EX goes on). The missing-file cases equal RTKLIB-EX.
    #[test]
    fn bad_or_missing_tag_file_is_an_open_error() {
        let dir = Temp::new("replay-open");
        std::fs::create_dir_all(&dir.0).unwrap();
        let text = text_in(&dir, "m.ubx", "::T");
        let name = text_in(&dir, "m.ubx", "");
        let tag_name = format!("{name}.tag");
        let stored = tag_bytes(&[], PositionSize::Four);
        let mut changed = stored.clone();
        changed[0] = b'X';
        let cases = [
            (None, ErrorKind::NotFound),
            (Some(stored[..60].to_vec()), ErrorKind::InvalidData),
            (Some(changed), ErrorKind::InvalidData),
        ];
        std::fs::write(&name, log()).unwrap();
        for (tag, kind) in cases {
            if let Some(tag) = tag {
                std::fs::write(&tag_name, tag).unwrap();
            }
            match open_error(&text) {
                Error::Open { path, error } => {
                    assert_eq!(path, tag_name);
                    assert_eq!(error.kind(), kind);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        std::fs::remove_file(&name).unwrap();
        std::fs::remove_file(&tag_name).unwrap();
        match open_error(&text) {
            Error::Open { path, error } => {
                assert_eq!(path, name);
                assert_eq!(error.kind(), ErrorKind::NotFound);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    // After the end of the time tag file the next tick is the end tick 4294967295. At
    // the target tick 2147483648 the compare does not hold, so the limit stays and
    // bytes added to the data file are not read; at the target tick 4294967295 it
    // holds, and the limit is the new size (KD-S14). The message `end of file` is known
    // difference KD-S4 of the module documentation of `crate::stream`: RTKLIB-EX sets
    // `end`. Source: RTKLIB-EX source, read.
    #[test]
    fn after_the_end_the_size_is_taken_only_when_the_compare_holds() {
        let dir = Temp::new("replay-compare");
        std::fs::create_dir_all(&dir.0).unwrap();
        copy_replay_files(&dir, "ubx_20080526.ubx", "e.ubx");
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "e.ubx", "::T"), &clock);
        clock.advance(242_000);
        let (_, bytes) = read_blocks(stream.as_mut());
        assert_eq!(bytes.len(), 262_144);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        let extra = vec![0u8; 200];
        append(&dir.0.join("e.ubx"), &extra);
        clock.advance(2_147_241_648);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        clock.advance(2_147_483_647);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [200]);
        assert_eq!(bytes, extra);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
    }

    // At the target tick 2147483648 the loop stops at a record with the tick
    // 4294967295, the end tick, so the message is `end of file` (RTKLIB-EX sets `end`:
    // known difference KD-S4 of the module documentation of `crate::stream`) and the
    // clock is not set. The record is not the end of the time tag file: the limit is
    // its position, not the size of the data file, which is longer. Source: RTKLIB-EX
    // source, read.
    #[test]
    fn record_with_the_end_tick_gives_end() {
        let dir = Temp::new("replay-end-tick");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("h.ubx"), &log()[..2976]).unwrap();
        let records = [(650, 992), (4_294_967_295, 1984)];
        std::fs::write(
            dir.0.join("h.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "h.ubx", "::T"), &clock);
        clock.advance(2_147_483_648);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(bytes, log()[..1984]);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        assert_clock(&clock, 2_147_483.648);
    }

    // While the target tick is below 2^31, a record with the end tick 4294967295 does
    // not stop the loop, because 4294967295 minus the target tick is negative as a
    // signed 32-bit value. The read goes on to the next record, which limits the read
    // and sets the clock. The next read meets the end of the time tag file; its message
    // `end of file` is known difference KD-S4 of the module documentation of
    // `crate::stream`: RTKLIB-EX sets `end`. Source: RTKLIB-EX source, read.
    #[test]
    fn end_tick_record_is_passed_while_the_compare_holds() {
        let dir = Temp::new("replay-pass-end-tick");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("m.ubx"), &log()[..3968]).unwrap();
        let records = [(650, 992), (4_294_967_295, 1984), (1650, 2976)];
        std::fs::write(
            dir.0.join("m.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "m.ubx", "::T"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(stream.message().as_deref(), Some("T+0.0s"));
        assert_clock(&clock, 0.650);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(bytes, log()[992..2976]);
        assert_eq!(stream.message().as_deref(), Some("T+1.0s"));
        assert_clock(&clock, 1.650);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[2976..3968]);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        // The end sets no time: 1.650 s and the 1000 ms of the manual clock.
        assert_clock(&clock, 2.650);
    }

    // At the target tick 2147483648 the loop stops at the record with the tick
    // 3000000000. Both are 2^31 or more, so a signed 32-bit cast makes them negative:
    // the message is `T-2147483.6s` and the clock goes back by 1294967.296 s. Source:
    // RTKLIB-EX source, read.
    #[test]
    fn big_record_tick_moves_the_clock_back() {
        let dir = Temp::new("replay-big-tick");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("k.ubx"), &log()[..1984]).unwrap();
        let records = [(650, 992), (3_000_000_000, 1984)];
        std::fs::write(
            dir.0.join("k.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "k.ubx", "::T"), &clock);
        clock.advance(2_147_483_648);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(stream.message().as_deref(), Some("T-2147483.6s"));
        assert_clock(&clock, -1_294_967.296);
    }

    // RTKLIB-EX takes the position as a `long`; where it has 64 bits a position of 8
    // bytes of 2^63 or more is negative, as the all-bits position -1 of a writer
    // where `long` has 32 bits (KD-S13), and the read gives no byte for it. The
    // next record gives its bytes.
    // Source: RTKLIB-EX source, read.
    #[test]
    fn eight_byte_position_with_the_top_bit_gives_no_byte() {
        let dir = Temp::new("replay-top-bit");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("e.ubx"), log()).unwrap();
        let records = [(650, u64::MAX), (1650, 1984)];
        std::fs::write(
            dir.0.join("e.ubx.tag"),
            tag_bytes(&records, PositionSize::Eight),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "e.ubx", "::T::P=8"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("T+0.0s"));
        assert_clock(&clock, 0.650);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(bytes, log()[..1984]);
        assert_eq!(stream.message().as_deref(), Some("T+1.0s"));
    }

    // A position of 4 bytes is positive in a `long` of 64 bits, so the all-bits
    // position -1 of 4 bytes is 4294967295 (KD-S13), and the read goes to the end of
    // the data file. The message `end of file` is known difference KD-S4 of the module
    // documentation of `crate::stream`: RTKLIB-EX sets `end`. Source: RTKLIB-EX source,
    // read.
    #[test]
    fn four_byte_position_of_all_bits_reads_to_the_data_end() {
        let dir = Temp::new("replay-all-bits");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("f.ubx"), &log()[..1984]).unwrap();
        let records = [(650, 4_294_967_295)];
        std::fs::write(
            dir.0.join("f.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "f.ubx", "::T"), &clock);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [1984]);
        assert_eq!(bytes, log()[..1984]);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("end of file"));
    }

    // A record position below the read position gives no byte, and the
    // next record above it gives the bytes from the read position.
    // Source: RTKLIB-EX source, read.
    #[test]
    fn falling_position_gives_no_byte() {
        let dir = Temp::new("replay-falling");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("g.ubx"), &log()[..1984]).unwrap();
        let records = [(650, 992), (1650, 500), (2650, 1984)];
        std::fs::write(
            dir.0.join("g.ubx.tag"),
            tag_bytes(&records, PositionSize::Four),
        )
        .unwrap();
        let clock = manual_clock(0);
        let mut stream = open(&text_in(&dir, "g.ubx", "::T"), &clock);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        clock.advance(1000);
        let (sizes, _) = read_blocks(stream.as_mut());
        assert!(sizes.is_empty());
        assert_eq!(stream.message().as_deref(), Some("T+1.0s"));
        assert_clock(&clock, 1.650);
        clock.advance(1000);
        let (sizes, bytes) = read_blocks(stream.as_mut());
        assert_eq!(sizes, [992]);
        assert_eq!(bytes, log()[992..1984]);
        assert_eq!(stream.message().as_deref(), Some("T+2.0s"));
    }

    // Without `::T` a file has no time tag file, and `::x` and `::+` are not
    // used: the reads give the whole file at once and do not move the clock.
    // Source: RTKLIB-EX source, read.
    #[test]
    fn options_without_time_tag_read_a_plain_file() {
        for options in ["::x10", "::+5"] {
            let clock = manual_clock(0);
            let mut stream = open(&log_text(options), &clock);
            let (_, bytes) = read_blocks(stream.as_mut());
            assert_eq!(bytes, log(), "{options}");
            assert!((clock.now() - manual_start()).abs() < 1e-6, "{options}");
        }
    }
}
