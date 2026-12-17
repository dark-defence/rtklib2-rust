//! The output side of a file stream: the file name with keywords, the folder, the
//! removal of an old time tag file, the time tag file and the swap of the file.
//!
//! Port of the write side of C `openfile_`, of `swapfile`, `swapclose` and `writefile`
//! (`src/stream.c` lines 591-676, 752-784 and 888-960): the output file swaps at the
//! interval of `::S`, and the old file gets the writes of the margin. A failed write or
//! a failed open at a swap gives `Err` and the stream keeps it. A position past 2 GiB
//! is written on every system as C writes it where `long` has 64 bits (KD-S9, KD-S12
//! and KD-S13 of [`stream`](crate::stream)).

use std::fs::File;
use std::io::{self, Write};
use std::time::Duration;

use rtklib2_core::time::Time;
use rtklib2_formats::timetag::{PositionSize, TagHeader, TagRecord, encode_header, encode_record};

use crate::Error;
use crate::clock::Clock;
use crate::file::{create_with_folder, open_name, tag_name};
use crate::path::FilePath;

/// The program name in the header of a time tag file (C `VER_RTKLIB`,
/// `src/rtklib.h` line 79).
const TAG_PROGRAM: &str = "EX";

/// The value of `::P=` that gives a 4 byte position; every other value is 8 bytes (C
/// `size_fpos`, `src/stream.c` lines 710 and 934).
const FOUR_BYTE_POSITION: u8 = 4;

/// Seconds in an hour, the unit of `::S=` (C `src/stream.c` line 905).
const SECONDS_PER_HOUR: f64 = 3600.0;

/// Seconds in a GPS week (C `src/stream.c` line 908).
const SECONDS_PER_WEEK: f64 = 604_800.0;

/// An output file that is open: its data file, its time tag file when it has one, the
/// tick of the open, and with `::S` its swap and the file before the last swap.
#[derive(Debug)]
pub(crate) struct OutputFile {
    /// The path with its keywords (C `file->path`).
    path: String,
    /// The name of the open file (C `file->openpath`).
    name: String,
    data: File,
    tag: Option<TagFile>,
    /// The size of a tag position, `None` without `::T` (C `timetag`, `size_fpos`).
    tag_size: Option<PositionSize>,
    swap: Option<Swap>,
    /// The time of the last write (C `file->wtime`, line 924); `None` before the first.
    wtime: Option<Time>,
    /// The tick at the open (C `file->tick`, `src/stream.c` line 603).
    open_tick: u32,
    /// The bytes written to the data file (C `ftell`, line 922).
    position: u64,
    old: Option<OldFile>,
    clock: Clock,
}

/// The swap of an output file, in seconds (C `swapintv` and `fswapmargin`).
#[derive(Clone, Copy, Debug)]
struct Swap {
    interval: f64,
    margin: f64,
}

/// The file before the last swap, open while the margin runs (C `fp_tmp`,
/// `fp_tag_tmp`).
#[derive(Debug)]
struct OldFile {
    data: File,
    tag: Option<TagFile>,
    position: u64,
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

/// The size of a tag position for `::P=bytes`: 4 or 8 bytes.
pub(crate) fn position_size(bytes: u8) -> PositionSize {
    if bytes == FOUR_BYTE_POSITION {
        PositionSize::Four
    } else {
        PositionSize::Eight
    }
}

/// Opens the files of the name `name`: the data file, the time tag file with its header
/// or the removal of an old one, and the tick of the open (C `openfile_`, `src/stream.c`
/// lines 602-603 and 616-674). The header takes the time and the tick of `clock`.
fn open_files(
    name: &str,
    tag_size: Option<PositionSize>,
    clock: &Clock,
) -> Result<(File, Option<TagFile>, u32), Error> {
    let header_time = clock.now().utc_to_gps();
    let open_tick = clock.tick();
    let data = create_with_folder(name).map_err(|error| Error::Open {
        path: name.to_owned(),
        error,
    })?;
    let tag_path = tag_name(name);
    let tag = if let Some(size) = tag_size {
        let tag_error = |error| Error::Open {
            path: tag_path.clone(),
            error,
        };
        let mut tag_file = File::create(&tag_path).map_err(tag_error)?;
        let header = TagHeader::new(TAG_PROGRAM.to_owned(), open_tick, header_time);
        tag_file
            .write_all(&encode_header(&header))
            .map_err(tag_error)?;
        Some(TagFile {
            file: tag_file,
            size,
        })
    } else {
        // C opens the file and removes it; a missing file is the usual case.
        let _ = std::fs::remove_file(&tag_path);
        None
    };
    Ok((data, tag, open_tick))
}

impl OutputFile {
    /// Opens the output file of `file` (C `openfile_`, `src/stream.c` lines 613-624,
    /// 669-674).
    ///
    /// The name is `file.path` with the keywords of `keyword_time` (GPS time; line 613).
    /// The folder of the file is made and the file is made or emptied. With `::T` the
    /// file `<name>.tag` is made and gets its header: the program name, the tick of
    /// `clock` and its time in GPS time (lines 602-603, 632-662). Without `::T` an old
    /// `<name>.tag` file is removed when it exists. C removes it only when it can open
    /// it for reading (lines 669-674); here it is removed also when it cannot be read,
    /// and a folder of that name stays, where C may remove an empty one.
    ///
    /// With `::S` the interval of the path and `swap_margin` give the swap of
    /// [`OutputFile::write`]; the first write makes no swap (C lines 726 and 904).
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the file name when the folder or the file cannot be made,
    /// and with the name of the tag file when that cannot be made or written (C
    /// `tag open error`, line 633).
    pub(crate) fn open(
        file: &FilePath,
        clock: &Clock,
        swap_margin: Duration,
        keyword_time: Time,
    ) -> Result<OutputFile, Error> {
        let name = open_name(&file.path, keyword_time);
        let tag_size = file
            .time_tag
            .then(|| position_size(file.tag_position_bytes));
        let (data, tag, open_tick) = open_files(&name, tag_size, clock)?;
        let swap = file.swap_hours.map(|hours| Swap {
            interval: hours * SECONDS_PER_HOUR,
            margin: swap_margin.as_secs_f64(),
        });
        Ok(OutputFile {
            path: file.path.clone(),
            name,
            data,
            tag,
            tag_size,
            swap,
            wtime: None,
            open_tick,
            position: 0,
            old: None,
            clock: clock.clone(),
        })
    }

    /// Opens the file named for `time` and keeps the current one as the old one (C
    /// `swapfile`, `src/stream.c` lines 752-775). Nothing happens while an old file is
    /// open (line 760) or when the new name is the current one (line 765).
    ///
    /// # Errors
    ///
    /// The error of the open (KD-S12); then nothing has moved.
    fn swap_open(&mut self, time: Time) -> Result<(), Error> {
        if self.old.is_some() {
            return Ok(());
        }
        let name = open_name(&self.path, time);
        if name == self.name {
            return Ok(());
        }
        let (data, tag, open_tick) = open_files(&name, self.tag_size, &self.clock)?;
        self.old = Some(OldFile {
            data: std::mem::replace(&mut self.data, data),
            tag: std::mem::replace(&mut self.tag, tag),
            position: self.position,
        });
        self.name = name;
        self.open_tick = open_tick;
        self.position = 0;
        Ok(())
    }

    /// Writes `bytes` to the data file and gives their count. With `::S` the file swaps
    /// first when the write time reaches the next interval less the margin, and the old
    /// file closes when it reaches the interval plus the margin; the old file gets the
    /// same bytes until then (C `writefile`, lines 901-930). With a time tag file it
    /// adds one record, also for 0 bytes, and the old tag file a record with the same
    /// tick (lines 931-955).
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when the open at a swap fails (KD-S12), [`Error::Io`] when a
    /// write fails. A part of the bytes may be written before it.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        // C takes the tick (line 892) and the write time (line 901) before the swap.
        let tick = self.clock.tick();
        let wtime = self.clock.now().utc_to_gps();
        if let (Some(swap), Some(last)) = (self.swap, self.wtime) {
            // Before the GPS origin (not at the start of a week) `to_gps_week` floors
            // where C truncates (K4 of `Time::to_gps_week`). When the last write is
            // there, both times of week are 604800 s higher than in C, so the steps
            // differ from C when the interval does not divide a week.
            // Lines 906-908: both times of week count from the week of the last write.
            let (week1, tow1) = last.to_gps_week();
            let (week2, tow2) = wtime.to_gps_week();
            let tow2 = tow2 + SECONDS_PER_WEEK * (f64::from(week2) - f64::from(week1));
            let step = |tow: f64| (tow / swap.interval).floor();
            if step(tow1 + swap.margin) < step(tow2 + swap.margin) {
                self.swap_open(wtime + swap.margin)?; // lines 911-912
            }
            if step(tow1 - swap.margin) < step(tow2 - swap.margin) {
                self.old = None; // `swapclose`, lines 915-916 and 777-784
            }
        }
        self.data.write_all(bytes)?;
        self.position += bytes.len() as u64;
        self.wtime = Some(wtime); // line 924
        if let Some(old) = &mut self.old {
            // Lines 926-930: the old file gets the same bytes while the margin runs.
            old.data.write_all(bytes)?;
            old.position += bytes.len() as u64;
        }
        let tick = tick.wrapping_sub(self.open_tick);
        if let Some(tag) = &mut self.tag {
            tag.record(tick, self.position)?;
        }
        if let Some(old) = &mut self.old
            && let Some(tag) = &mut old.tag
        {
            // C writes the tick of the new file to the old tag file too (`src/stream.c`
            // lines 932 and 945).
            tag.record(tick, old.position)?;
        }
        Ok(bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rtklib2_formats::timetag::{ENCODED_HEADER_LEN, decode_header, decode_record};

    use super::*;
    use crate::file::{END_TEXT, FileStream};
    use crate::path::{Direction, parse_file_path};
    use crate::server::{DEFAULT_CYCLE, START_WAIT};
    use crate::stream::test_support::{Temp, log_tag_start, stream_testdata};
    use crate::stream::{ByteStream, StreamOptions};

    /// The public UBX log of the C runs of `str2str` (`testdata/reference/commands.txt`,
    /// section 21, run f1).
    fn log() -> Vec<u8> {
        std::fs::read(stream_testdata("ubx_20080526.ubx")).expect("log")
    }

    /// A manual clock whose GPS time is `gps()`, and its tick.
    fn clock(tick: u32) -> Clock {
        Clock::manual(gps().gps_to_utc(), tick)
    }

    /// The start time of the made-up time tag file of the log, which runs f2 and f3
    /// replay.
    fn gps() -> Time {
        log_tag_start()
    }

    /// Opens `<folder>/<text>`, a file path with its `::` options.
    fn try_open(folder: &Path, text: &str, clock: &Clock) -> Result<OutputFile, Error> {
        let file = parse_file_path(&format!("{}/{text}", folder.display()))?;
        OutputFile::open(&file, clock, Duration::ZERO, gps())
    }

    /// Opens the file, or fails with its path text.
    fn open(folder: &Path, text: &str, clock: &Clock) -> OutputFile {
        try_open(folder, text, clock).expect(text)
    }

    /// The records of a time tag file after its header: tick and position.
    fn records(tag: &[u8], size: PositionSize) -> Vec<(u32, u64)> {
        tag[ENCODED_HEADER_LEN..]
            .chunks(size.record_len())
            .map(|bytes| {
                let record = decode_record(bytes, size).expect("record");
                (record.tick, record.position)
            })
            .collect()
    }

    // Run f1 (`str2str` with two outputs `::T` and `::T::P=8`, input `ubx_20080526.ubx`):
    // tag files of 148 and 184 bytes (a header of 76 bytes and 9 records of 8 or 12
    // bytes), the header text and zero bytes up to byte 59, the positions 0, 32768 ...
    // 262144 (the first record is the write of 0 bytes at the start, C
    // `src/streamsvr.c` lines 703-708), the data equal to the log. The start tick and
    // the start time are the tick and the GPS time of the clock at the open (C
    // `src/stream.c` lines 602-603, 657-659).
    #[test]
    fn tag_header_and_records_equal_c_run_f1() {
        let log = log();
        let folder = Temp::new("f1");
        std::fs::create_dir_all(&folder.0).unwrap();
        let cases = [
            (
                "out4.ubx::T",
                ["out4.ubx", "out4.ubx.tag"],
                PositionSize::Four,
                148,
            ),
            (
                "out8.ubx::T::P=8",
                ["out8.ubx", "out8.ubx.tag"],
                PositionSize::Eight,
                184,
            ),
        ];
        let mut expected_names = Vec::new();
        for (text, names, size, tag_len) in cases {
            let clock = clock(1000);
            let output = try_open(&folder.0, text, &clock);
            expected_names.extend(names);
            expected_names.sort_unstable();
            let mut actual_names: Vec<_> = std::fs::read_dir(&folder.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            actual_names.sort_unstable();
            assert_eq!(
                actual_names,
                expected_names,
                "{text}: {:?}",
                output.as_ref().err()
            );
            let mut output = output.expect(text);
            let initial_count = output.write(&[]).unwrap();
            clock.advance(100);
            let counts: Vec<_> = log
                .chunks(32768)
                .map(|block| (output.write(block).unwrap(), block.len()))
                .collect();
            let name = names[0];
            assert_eq!(std::fs::read(folder.0.join(name)).unwrap(), log, "{text}");
            assert_eq!(initial_count, 0);
            for (count, len) in counts {
                assert_eq!(count, len);
            }
            let tag = std::fs::read(folder.0.join(names[1])).unwrap();
            assert_eq!(tag.len(), tag_len, "{text}");
            let mut text_bytes = [0u8; 60];
            text_bytes[..17].copy_from_slice(b"TIMETAG RTKLIB EX");
            assert_eq!(tag[..60], text_bytes, "{text}");
            assert_eq!(tag[60..64], 1000u32.to_le_bytes(), "{text}");
            assert_eq!(
                tag[64..68],
                u32::try_from(gps().secs()).unwrap().to_le_bytes(),
                "{text}"
            );
            // The clock holds UTC: the fraction 0.599 goes through `gps_to_utc` and
            // `utc_to_gps` (14 s in 2008), so its last bits may move.
            let header = decode_header(&tag).expect("header");
            assert!((header.start.frac() - gps().frac()).abs() < 1e-9, "{text}");
            let positions: Vec<u64> = records(&tag, size).iter().map(|r| r.1).collect();
            let expected: Vec<u64> = (0..=8).map(|k| k * 32768).collect();
            assert_eq!(positions, expected, "{text}");
            // Ticks count from the open: 0 at the first write, 100 after the advance.
            assert_eq!(records(&tag, size)[0].0, 0, "{text}");
            assert_eq!(records(&tag, size)[8].0, 100, "{text}");
        }
    }

    // C `writefile` lines 921-942: a write of 0 bytes writes no byte and adds a record.
    #[test]
    fn zero_byte_write_adds_a_record() {
        let folder = Temp::new("zero");
        let mut output = open(&folder.0, "z.ubx::T", &clock(0));
        assert_eq!(output.write(&[]).unwrap(), 0);
        assert_eq!(std::fs::metadata(folder.0.join("z.ubx")).unwrap().len(), 0);
        let tag = std::fs::read(folder.0.join("z.ubx.tag")).unwrap();
        assert_eq!(records(&tag, PositionSize::Four), [(0, 0)]);
    }

    // C `tick-=file->tick` with `uint32_t` ticks (lines 892, 932): the difference wraps.
    // The tick of the open is 10 below the largest value; 20 ms later the clock has
    // wrapped to 9, and the record holds 9 - (2^32 - 11) mod 2^32 = 20.
    #[test]
    fn record_tick_wraps() {
        let folder = Temp::new("wrap");
        let clock = clock(u32::MAX - 10);
        let mut output = open(&folder.0, "w.ubx::T", &clock);
        clock.advance(20);
        output.write(&[1]).unwrap();
        let tag = std::fs::read(folder.0.join("w.ubx.tag")).unwrap();
        assert_eq!(records(&tag, PositionSize::Four), [(20, 1)]);
    }

    // C `fpos_4B=(uint32_t)fpos` (line 935): a position past 4 GiB is cut; 0x1_0000_0005
    // keeps its low 32 bits, 5. A position of 8 bytes stays.
    #[test]
    fn position_cut_to_four_bytes() {
        assert_eq!(tag_position(0x1_0000_0005, PositionSize::Four), 5);
        assert_eq!(
            tag_position(0x1_0000_0005, PositionSize::Eight),
            0x1_0000_0005
        );
    }

    // Run f4: the output `x.ubx` has no `::T`, so an old `x.ubx.tag` is removed (C lines
    // 669-674); `y.ubx.tag` is another name and stays.
    #[test]
    fn old_tag_file_is_removed() {
        let folder = Temp::new("old-tag");
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.0.join("x.ubx.tag"), b"abc").unwrap();
        std::fs::write(folder.0.join("y.ubx.tag"), b"abc").unwrap();
        let mut output = open(&folder.0, "x.ubx", &clock(0));
        output.write(&[1]).unwrap();
        assert!(!folder.0.join("x.ubx.tag").exists());
        assert_eq!(std::fs::read(folder.0.join("y.ubx.tag")).unwrap(), b"abc");
        // With `::T` the old tag file is emptied and gets a new header (`wb`, line 632).
        let _output = open(&folder.0, "y.ubx::T", &clock(0));
        let tag = std::fs::read(folder.0.join("y.ubx.tag")).unwrap();
        assert_eq!(tag.len(), ENCODED_HEADER_LEN);
    }

    // Run f4: the keywords of the output name take the time of the open (lines 613,
    // 616-618) and the folders are made. C writes the time of the clock into the tag
    // header (line 602), not the keyword time (line 613); the two differ at a swap
    // (line 912). Here the keyword time is one hour after the clock (GPS time
    // 2008/05/26 05:59:24.599): name 06:59:24, header 05:59:24.
    #[test]
    fn keyword_name_and_folders() {
        let folder = Temp::new("keywords");
        let text = "sub/dir/y_%Y%m%d_%h%M%S.ubx::T";
        let file = parse_file_path(&format!("{}/{text}", folder.0.display())).expect(text);
        let mut output =
            OutputFile::open(&file, &clock(0), Duration::ZERO, gps() + 3600.0).expect(text);
        output.write(&[7]).unwrap();
        let name = folder.0.join("sub/dir/y_20080526_065924.ubx");
        assert_eq!(std::fs::read(&name).unwrap(), [7]);
        let tag = std::fs::read(folder.0.join("sub/dir/y_20080526_065924.ubx.tag")).unwrap();
        assert_eq!(
            tag[64..68],
            u32::try_from(gps().secs()).unwrap().to_le_bytes()
        );
    }

    // C `tag open error: <tagpath>` (line 633): a folder with the name of the tag file
    // makes the open fail with that path.
    #[test]
    fn tag_open_error_names_the_tag_file() {
        let folder = Temp::new("tag-error");
        std::fs::create_dir_all(folder.0.join("e.ubx.tag")).unwrap();
        let file = parse_file_path(&format!("{}/e.ubx::T", folder.0.display())).unwrap();
        match OutputFile::open(&file, &clock(0), Duration::ZERO, gps()) {
            Err(Error::Open { path, .. }) => {
                assert_eq!(path, format!("{}/e.ubx.tag", folder.0.display()));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Runs the C server of runs f2, f3 and f5 on the manual clock (`src/streamsvr.c`
    /// lines 500-553 and 703-708; `app/consapp/str2str/str2str.c` lines 295 and 416): the
    /// input `input`, a file of `testdata/stream` with its options, is opened as a
    /// replay and shares `clock`. The server waits 100 ms after the input, after each
    /// output, which gets a write of 0 bytes, and once more. Then each cycle of 10 ms
    /// reads blocks of at most 32768 bytes (the buffer of `str2str`) from the replay
    /// and writes each to every output. The run ends when the replay is at its end and
    /// has no more bytes.
    fn replay_writes(outputs: &mut [OutputFile], clock: &Clock, input: &str) {
        let wait = u64::try_from(START_WAIT.as_millis()).expect("wait");
        let cycle = u64::try_from(DEFAULT_CYCLE.as_millis()).expect("cycle");
        let text = stream_testdata(input).display().to_string();
        let file = parse_file_path(&text).expect(input);
        let options = StreamOptions {
            clock: clock.clone(),
            ..StreamOptions::default()
        };
        let time = clock.now().utc_to_gps();
        let mut stream =
            FileStream::open_with(&file, Direction::Input, &options, time).expect(input);
        clock.advance(wait);
        for output in outputs.iter_mut() {
            output.write(&[]).unwrap();
            clock.advance(wait);
        }
        clock.advance(wait);
        let mut buffer = vec![0u8; options.buffer_size];
        loop {
            loop {
                let count = stream.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                for output in outputs.iter_mut() {
                    output.write(&buffer[..count]).unwrap();
                }
            }
            if stream.message().as_deref() == Some(END_TEXT) {
                break;
            }
            clock.advance(cycle);
        }
    }

    /// Opens the outputs of `texts` in `folder` at the start time of the log tag file.
    fn open_all(folder: &Path, texts: &[&str], clock: &Clock, margin: u64) -> Vec<OutputFile> {
        texts
            .iter()
            .map(|text| {
                let file = parse_file_path(&format!("{}/{text}", folder.display())).expect(text);
                OutputFile::open(&file, clock, Duration::from_secs(margin), gps()).expect(text)
            })
            .collect()
    }

    /// The number of files and folders in `folder`.
    fn count_files(folder: &Path) -> usize {
        std::fs::read_dir(folder).unwrap().count()
    }

    // Run f2 (C `src/stream.c` lines 892-955 and 752-784): swap each 36 s with the
    // margin 3 s. Each file holds the log bytes of its range; a file with `::T` equals
    // the file without it of the same time; `same_%h` swaps at no write (line 765).
    // The first tag record is the write of 0 bytes. The swap at the record with the tick
    // 32650 (05:59:57.249 GPST) takes the header time of the clock (line 602), 05:59:57,
    // not the time of the name, 06:00:00.
    #[test]
    fn swap_files_equal_c_run_f2() {
        let log = log();
        let folder = Temp::new("swap-f2");
        let clock = clock(0);
        let texts = [
            "swap_%h%M%S.ubx::S=0.01",
            "same_%h.ubx::S=0.01",
            "tag_%M%S.ubx::T::S=0.01",
        ];
        let mut outputs = open_all(&folder.0, &texts, &clock, 3);
        replay_writes(&mut outputs, &clock, "ubx_20080526.ubx::T::x10");
        let files = [
            (
                "swap_055924.ubx",
                0,
                40387,
                "tag_5924",
                34,
                [0, 6404],
                [39395, 40387],
            ),
            (
                "swap_060000.ubx",
                33985,
                78796,
                "tag_0000",
                42,
                [992, 1984],
                [43818, 44811],
            ),
            (
                "swap_060036.ubx",
                72388,
                117552,
                "tag_0036",
                42,
                [993, 1986],
                [44143, 45164],
            ),
            (
                "swap_060112.ubx",
                110974,
                157015,
                "tag_0112",
                42,
                [1021, 2042],
                [45021, 46041],
            ),
            (
                "swap_060148.ubx",
                150442,
                196449,
                "tag_0148",
                42,
                [1021, 2042],
                [44987, 46007],
            ),
            (
                "swap_060224.ubx",
                189878,
                235901,
                "tag_0224",
                42,
                [1021, 2041],
                [45001, 46023],
            ),
            (
                "swap_060300.ubx",
                229320,
                262144,
                "tag_0300",
                30,
                [1021, 2043],
                [31885, 32824],
            ),
        ];
        for (name, first, end, tag, count, head, last) in files {
            let data = std::fs::read(folder.0.join(name)).unwrap();
            assert_eq!(data, log[first..end], "{name}");
            let same = std::fs::read(folder.0.join(format!("{tag}.ubx"))).unwrap();
            assert_eq!(same, data, "{tag}");
            let bytes = std::fs::read(folder.0.join(format!("{tag}.ubx.tag"))).unwrap();
            let positions: Vec<u64> = records(&bytes, PositionSize::Four)
                .iter()
                .map(|r| r.1)
                .collect();
            assert_eq!(positions.len(), count, "{tag}");
            assert_eq!(positions[..2], head, "{tag}");
            assert_eq!(positions[count - 2..], last, "{tag}");
        }
        let same = [("same_05.ubx", 0, 40387), ("same_06.ubx", 33985, 262144)];
        for (name, first, end) in same {
            let data = std::fs::read(folder.0.join(name)).unwrap();
            assert_eq!(data, log[first..end], "{name}");
        }
        assert_eq!(count_files(&folder.0), 23);
        let tag = std::fs::read(folder.0.join("tag_0000.ubx.tag")).unwrap();
        assert_eq!(tag[64..68], 1_211_781_597u32.to_le_bytes());
    }

    // C lines 892, 603, 932 and 945: the old tag file gets the tick of the new file, so
    // the last six ticks of `tag_5924.ubx.tag` are the first six of `tag_0000.ubx.tag`
    // (run f2). The blocks here are 100 ms apart.
    #[test]
    fn old_tag_gets_ticks_of_the_new_file() {
        let folder = Temp::new("swap-ticks");
        let clock = clock(0);
        let mut outputs = open_all(&folder.0, &["tag_%M%S.ubx::T::S=0.01"], &clock, 3);
        replay_writes(&mut outputs, &clock, "ubx_20080526.ubx::T::x10");
        let ticks = |name: &str| -> Vec<u32> {
            let bytes = std::fs::read(folder.0.join(name)).unwrap();
            records(&bytes, PositionSize::Four)
                .iter()
                .map(|r| r.0)
                .collect()
        };
        let old = ticks("tag_5924.ubx.tag");
        let new = ticks("tag_0000.ubx.tag");
        assert_eq!(old[old.len() - 6..], new[..6]);
        assert_eq!(new[..6], [0, 100, 200, 300, 400, 500]);
    }

    /// The positions of the records of a time tag file in the folder.
    fn positions(folder: &Path, name: &str, size: PositionSize) -> Vec<u64> {
        let bytes = std::fs::read(folder.join(name)).unwrap();
        records(&bytes, size)
            .iter()
            .map(|record| record.1)
            .collect()
    }

    // Run f3 (C lines 911-917): the margin 0 swaps and closes in one write, so the file
    // opened at the start stays empty, and the first data write of the replay (the
    // record with the tick 104650) opens `start_060109.ubx` with all bytes up to it.
    #[test]
    fn swap_with_margin_zero_equals_c_run_f3() {
        let log = log();
        let folder = Temp::new("swap-f3");
        let clock = clock(0);
        let texts = ["start_%h%M%S.ubx::S=0.01", "tag_%M%S.ubx::T::S=0.01::P=8"];
        let mut outputs = open_all(&folder.0, &texts, &clock, 0);
        replay_writes(&mut outputs, &clock, "ubx_20080526.ubx::T::+100::x10");
        let files = [
            ("start_055924.ubx", "tag_5924", 0, 0),
            ("start_060109.ubx", "tag_0109", 0, 114037),
            ("start_060112.ubx", "tag_0112", 114037, 153505),
            ("start_060148.ubx", "tag_0148", 153505, 192939),
            ("start_060224.ubx", "tag_0224", 192939, 232385),
            ("start_060300.ubx", "tag_0300", 232385, 262144),
        ];
        for (name, tag, first, end) in files {
            let data = std::fs::read(folder.0.join(name)).unwrap();
            assert_eq!(data, log[first..end], "{name}");
            let same = std::fs::read(folder.0.join(format!("{tag}.ubx"))).unwrap();
            assert_eq!(same, data, "{tag}");
        }
        let eight = PositionSize::Eight;
        let first = std::fs::read(folder.0.join("tag_5924.ubx.tag")).unwrap();
        assert_eq!(first.len(), ENCODED_HEADER_LEN + 12);
        assert_eq!(positions(&folder.0, "tag_5924.ubx.tag", eight), [0]);
        let tag = |name| positions(&folder.0, name, eight);
        assert_eq!(
            tag("tag_0109.ubx.tag"),
            [32768, 65536, 98304, 111995, 113016, 114037]
        );
        let rest = [
            ("tag_0112.ubx.tag", 36, [1472, 2494], [38447, 39468]),
            ("tag_0148.ubx.tag", 36, [1470, 2490], [38414, 39434]),
            ("tag_0224.ubx.tag", 36, [1470, 2490], [38424, 39446]),
            ("tag_0300.ubx.tag", 27, [1472, 2494], [28820, 29759]),
        ];
        for (name, count, head, last) in rest {
            let positions = tag(name);
            assert_eq!(positions.len(), count, "{name}");
            assert_eq!(positions[..2], head, "{name}");
            assert_eq!(positions[count - 2..], last, "{name}");
        }
        assert_eq!(count_files(&folder.0), 18);
    }

    // Run f5 (C lines 760 and 911-917): the first swap is at 3.0 s. At 7.0 s the next
    // one is due, but the old file is still open, so C makes no file (line 760) and
    // then closes the old one. The old tag file gets the tick 0 of the new file (line
    // 945). The data and the tag records are those of `testdata/stream/ubx_head.ubx`.
    #[test]
    fn old_swap_file_blocks_a_new_swap() {
        let data = std::fs::read(stream_testdata("ubx_head.ubx")).unwrap();
        let folder = Temp::new("swap-f5");
        let start = Time::from_parts(1_211_781_600, 0.0).expect("time");
        let clock = Clock::manual(start.gps_to_utc(), 0);
        let texts = ["b_%M%S.ubx::S=0.001", "t_%M%S.ubx::T::S=0.001"];
        let file = |text: &str| parse_file_path(&format!("{}/{text}", folder.0.display())).unwrap();
        let margin = Duration::from_secs(1);
        let mut outputs: Vec<OutputFile> = texts
            .iter()
            .map(|text| OutputFile::open(&file(text), &clock, margin, start).unwrap())
            .collect();
        replay_writes(&mut outputs, &clock, "ubx_head.ubx::T");
        let read = |name: &str| std::fs::read(folder.0.join(name)).unwrap();
        for prefix in ["b", "t"] {
            assert_eq!(read(&format!("{prefix}_0000.ubx")), data[..200], "{prefix}");
            assert_eq!(read(&format!("{prefix}_0004.ubx")), data[100..], "{prefix}");
        }
        assert_eq!(count_files(&folder.0), 6);
        let four = PositionSize::Four;
        assert_eq!(positions(&folder.0, "t_0000.ubx.tag", four), [0, 100, 200]);
        let old = read("t_0000.ubx.tag");
        assert_eq!(records(&old, four).last().unwrap().0, 0);
        assert_eq!(
            positions(&folder.0, "t_0004.ubx.tag", four),
            [100, 200, 300]
        );
        assert_eq!(
            read("t_0004.ubx.tag")[64..68],
            1_211_781_603u32.to_le_bytes()
        );
    }

    // A write makes the swap check only after an earlier write (C `src/stream.c` lines
    // 726, 904 and 924). The first write, 5 s after the open, is past a step of 3.6 s
    // and goes to the file of the open; the next one, 0.1 s later, is in the same step.
    #[test]
    fn first_write_does_not_swap() {
        let folder = Temp::new("swap-first");
        let start = Time::from_parts(1_211_781_600, 0.0).expect("time");
        let clock = Clock::manual(start.gps_to_utc(), 0);
        let text = format!("{}/f_%M%S.ubx::S=0.001", folder.0.display());
        let file = parse_file_path(&text).unwrap();
        let mut output = OutputFile::open(&file, &clock, Duration::ZERO, start).unwrap();
        clock.advance(5000);
        output.write(&[1]).unwrap();
        clock.advance(100);
        output.write(&[2]).unwrap();
        assert_eq!(std::fs::read(folder.0.join("f_0000.ubx")).unwrap(), [1, 2]);
        assert_eq!(count_files(&folder.0), 1);
    }

    // C lines 906-908 and 911-916: the times of week count from the week of the last
    // write. A write at Saturday 23:59:59.5 GPST and one at Sunday 00:00:00.5 are 1 s
    // apart; with the week term the second time of week is 604800.5, the hour step
    // grows from 167 to 168, and the file swaps. Without it the second time of week is
    // 0.5 and nothing swaps.
    #[test]
    fn swap_across_the_gps_week() {
        let folder = Temp::new("swap-week");
        let saturday = Time::from_parts(1_211_673_599, 0.0).expect("time");
        let clock = Clock::manual(saturday.gps_to_utc(), 0);
        let text = format!("{}/w_%h%M%S.ubx::S=1", folder.0.display());
        let file = parse_file_path(&text).unwrap();
        let mut output = OutputFile::open(&file, &clock, Duration::ZERO, saturday).unwrap();
        clock.advance(500);
        output.write(&[1]).unwrap();
        let sunday = Time::from_parts(1_211_673_600, 0.5).expect("time");
        clock.set(sunday.gps_to_utc());
        output.write(&[2]).unwrap();
        assert_eq!(std::fs::read(folder.0.join("w_235959.ubx")).unwrap(), [1]);
        assert_eq!(std::fs::read(folder.0.join("w_000000.ubx")).unwrap(), [2]);
    }
}
