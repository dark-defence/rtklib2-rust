//! The replay of an input file by its time tag file (`::T`): the read side of C
//! `openfile_` and `readfile` (`src/stream.c` lines 602-605, 628-654 and 841-883). A
//! read gives the bytes of the data file up to the position of the first record whose
//! tick is above the target tick, `(tick - tick of the open) * speed + start * 1000` in
//! ms (compared as C does, with the wrap of 32 bits), and sets the clock to the time of
//! that record. Known differences from C: KD-S9, KD-S10, KD-S11, KD-S13 and KD-S14 in
//! the [module documentation of `stream`](crate::stream).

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

/// The tick of the end of the time tag file (C `(uint32_t)(-1)`, `src/stream.c` line
/// 857).
const END_TICK: u32 = u32::MAX;

/// Most bytes of a record: the tick of 4 bytes and a position of 8 bytes (C lines
/// 854-856).
const MAX_RECORD_LEN: usize = PositionSize::Eight.record_len();

/// Milliseconds in a second: the tick of a record and the start offset `::+` are
/// counted in ms (C lines 848 and 870-872).
const MS_PER_SECOND: f64 = 1000.0;

/// The ms of one tick unit in seconds (C `*0.001`, lines 870 and 872).
const SECONDS_PER_MS: f64 = 0.001;

/// Reads the header of a time tag file from `reader`: at most 76 bytes, then the decode
/// (C `openfile_`, `src/stream.c` lines 641-651). A header that is short or bad gives
/// an error of kind `InvalidData` (KD-S11).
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
    /// The data file (C `file->fp`).
    data: File,
    /// The time tag file after its header, one reader for the header and the records
    /// (C `file->fp_tag`).
    tag: BufReader<File>,
    /// The size of a position in a record (C `size_fpos`).
    size: PositionSize,
    /// The start offset in ms (C `file->start * 1000.0`, line 848).
    start_ms: f64,
    /// The replay speed (C `file->speed`).
    speed: f64,
    /// The tick at the open (C `file->tick`, line 603).
    open_tick: u32,
    /// The tick of the next record (C `file->tick_n`); [`END_TICK`] after the end of the
    /// time tag file.
    tick_n: u32,
    /// The position of the next record: the limit of a read (C `file->fpos_n`).
    fpos_n: u64,
    /// The bytes read from the data file (C `ftell(file->fp)`).
    position: u64,
    /// The end-of-file indicator of the data file (C `feof(file->fp)`).
    data_end: bool,
    /// The time tag file has ended: no record is read any more (KD-S14).
    tag_end: bool,
    /// The start time of the time tag file in UTC (C `gpst2utc(file->time)`, line 872).
    start_utc: Time,
    clock: Clock,
    /// The status text of the last read (C `msg`).
    message: Option<String>,
}

impl Replay {
    /// Opens the data file `name` and its time tag file, reads the header and sets
    /// `clock` to its start time (C `openfile_`, `src/stream.c` lines 602-605 and
    /// 621-654). `file` gives the start offset, the speed and the size of a position.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with `name` when the data file cannot be opened (checked first,
    /// line 621), and with the name of the time tag file when that cannot be opened or
    /// has a short or bad header (KD-S11).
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
    /// file` at the end of the time tag file or of the data file.
    pub(crate) fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Reads the bytes of the data file up to the position of the next record whose
    /// tick is above the target tick (C `readfile`, `src/stream.c` lines 841-883). It
    /// gives 0 bytes while no record is due.
    ///
    /// # Errors
    ///
    /// The error of a failed read of the time tag file or the data file, or of the size
    /// of the data file (KD-S9).
    pub(crate) fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // Line 848: the cast cuts a value outside 0 to `u32::MAX` (KD-S10).
        let elapsed = self.clock.tick().wrapping_sub(self.open_tick);
        let target = (f64::from(elapsed) * self.speed + self.start_ms) as u32;
        // Lines 852-864; the compare is the one of C, with the wrap of 32 bits.
        let mut ended = self.tag_end;
        while !ended && (self.tick_n.wrapping_sub(target) as i32) <= 0 {
            match self.next_record()? {
                Some(record) => {
                    self.tick_n = record.tick;
                    self.fpos_n = record.position;
                }
                None => ended = true,
            }
        }
        if ended {
            // Lines 857-861: the limit is the size of the data file now; the `fseek`
            // clears the end-of-file indicator of the data file.
            self.tag_end = true;
            self.tick_n = END_TICK;
            self.fpos_n = self.data.metadata()?.len();
            self.data_end = false;
            self.message = Some(END_TEXT.to_owned());
        } else {
            // Lines 870 and 872: `(int)t*0.001` and `(int)tick_n*0.001`.
            let seconds = f64::from(target as i32) * SECONDS_PER_MS;
            self.message = Some(format!("T{seconds:+.1}s"));
            let record_seconds = f64::from(self.tick_n as i32) * SECONDS_PER_MS;
            self.clock.set(self.start_utc + record_seconds);
        }
        // Lines 874-879: a position before the read position gives no byte (KD-S10).
        let want = self.fpos_n.saturating_sub(self.position);
        let want = usize::try_from(want).map_or(buffer.len(), |want| want.min(buffer.len()));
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

    /// Reads from the data file until `buffer` is full or the file ends, as `fread`
    /// does (C line 879), and counts the bytes in `position`.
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

    /// Reads the next record of the time tag file (C lines 854-856). A missing or short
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
