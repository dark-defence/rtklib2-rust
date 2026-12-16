//! The output side of a file stream: the file name with keywords, the folder, the
//! removal of an old time tag file and the time tag file.
//!
//! Port of the write side of C `openfile_` and of `writefile` (`src/stream.c` lines
//! 591-676 and 888-960). C also swaps the output file at an interval; the port does
//! not (the path option `::S` is refused by [`open_stream`](crate::stream::open_stream)).
//! A failed write gives `Err` and the stream keeps it (KD-S9 of
//! [`stream`](crate::stream)).

use std::fs::File;
use std::io::{self, Write};

use rtklib2_core::time::Time;
use rtklib2_formats::timetag::{PositionSize, TagHeader, TagRecord, encode_header, encode_record};

use crate::Error;
use crate::clock::Clock;
use crate::file::{create_with_folder, open_name};
use crate::path::FilePath;

/// The program name in the header of a time tag file (C `VER_RTKLIB`,
/// `src/rtklib.h` line 79).
const TAG_PROGRAM: &str = "EX";

/// The value of `::P=` that gives a 4 byte position; every other value is 8 bytes (C
/// `size_fpos`, `src/stream.c` lines 710 and 934).
const FOUR_BYTE_POSITION: u8 = 4;

/// An output file that is open: its data file, its time tag file when it has one, and
/// the tick of the open.
#[derive(Debug)]
pub(crate) struct OutputFile {
    data: File,
    tag: Option<TagFile>,
    /// The tick at the open (C `file->tick`, `src/stream.c` line 603).
    open_tick: u32,
    /// The bytes written to the data file (C `ftell`, line 922).
    position: u64,
    clock: Clock,
}

/// The time tag file of an output file.
#[derive(Debug)]
struct TagFile {
    file: File,
    size: PositionSize,
}

impl TagFile {
    /// Writes the record of one write: the tick since the open and the position after
    /// the write (C lines 932-942).
    fn record(&mut self, tick: u32, position: u64) -> io::Result<()> {
        let record = TagRecord {
            tick,
            position: tag_position(position, self.size),
        };
        let mut bytes = Vec::with_capacity(self.size.record_len());
        // The position fits `size` after the cut, so there is no error.
        encode_record(record, self.size, &mut bytes).map_err(io::Error::other)?;
        self.file.write_all(&bytes)
    }
}

/// The position as a record holds it: C cuts it to 4 bytes with a cast (`src/stream.c`
/// line 935), also past 4 GiB.
fn tag_position(position: u64, size: PositionSize) -> u64 {
    match size {
        PositionSize::Four => u64::from(position as u32),
        PositionSize::Eight => position,
    }
}

impl OutputFile {
    /// Opens the output file of `file` (C `openfile_`, `src/stream.c` lines 613-624,
    /// 669-674).
    ///
    /// The name is `file.path` with the keywords of `keyword_time` (GPS time; line 613).
    /// The folder of the file is made and the file is made or emptied. With `::T` the
    /// file `<name>.tag` is made and gets its header: the program name, the tick of
    /// `clock` and its time in GPS time (lines 602-603, 632-662). Without `::T` an old
    /// `<name>.tag` file is removed when it exists.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the file name when the name cannot be made, or the folder or
    /// the file cannot be made, and with the name of the tag file when that cannot be
    /// made or written (C `tag open error`, line 633).
    pub(crate) fn open(
        file: &FilePath,
        clock: &Clock,
        keyword_time: Time,
    ) -> Result<OutputFile, Error> {
        let header_time = clock.now().utc_to_gps();
        let open_tick = clock.tick();
        let name = open_name(&file.path, keyword_time)?;
        let data = create_with_folder(&name).map_err(|error| Error::Open {
            path: name.clone(),
            error,
        })?;
        let tag_path = format!("{name}.tag");
        let tag = if file.time_tag {
            let tag_error = |error| Error::Open {
                path: tag_path.clone(),
                error,
            };
            let mut tag_file = File::create(&tag_path).map_err(tag_error)?;
            let header = TagHeader::new(TAG_PROGRAM.to_owned(), open_tick, header_time);
            tag_file
                .write_all(&encode_header(&header))
                .map_err(tag_error)?;
            let size = if file.tag_position_bytes == FOUR_BYTE_POSITION {
                PositionSize::Four
            } else {
                PositionSize::Eight
            };
            Some(TagFile {
                file: tag_file,
                size,
            })
        } else {
            // C opens the file and removes it; a missing file is the usual case.
            let _ = std::fs::remove_file(&tag_path);
            None
        };
        Ok(OutputFile {
            data,
            tag,
            open_tick,
            position: 0,
            clock: clock.clone(),
        })
    }

    /// Writes `bytes` to the data file and gives their count. With a time tag file it
    /// adds one record, also for 0 bytes (C `writefile`, lines 921-942).
    ///
    /// # Errors
    ///
    /// The error of the data file or of the tag file. A part of the bytes may be written
    /// before it.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // C takes the tick before the write (line 892).
        let tick = self.clock.tick();
        self.data.write_all(bytes)?;
        self.position += bytes.len() as u64;
        if let Some(tag) = &mut self.tag {
            tag.record(tick.wrapping_sub(self.open_tick), self.position)?;
        }
        Ok(bytes.len())
    }
}
