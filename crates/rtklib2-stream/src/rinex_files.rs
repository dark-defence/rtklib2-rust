// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The output files of a conversion of receiver data to RINEX: names, opening, writing,
//! counting and removal.
//!
//! The converter of `rtklib2_formats::convert` writes to any writer. This module puts its
//! output into files. A conversion has up to nine of them, see [`RINEX_FILES`]: the
//! observation file, seven navigation files and the SBAS message log. [`default_names`]
//! gives the names that belong to an input, [`RinexFileSet::create`] opens the files and
//! [`RinexFileSet::write`] writes them.
//!
//! RTKLIB-EX writes into the output files at once and removes an empty one by the text of
//! its name. Here no file is changed before the check that the files are distinct, and an
//! empty one is removed by the name that was opened: known differences `KD-CB5` and
//! `KD-CB6` of `crates/rtklib2-cli/src/convbin/mod.rs`.
//!
//! # Convert into files
//!
//! A made-up RTCM 1002 packet with one GPS satellite (the packet of the module
//! documentation of `rtklib2_formats::convert`) gives an observation file.
//!
//! ```
//! use std::io::{self, Cursor, Read};
//! use rtklib2_core::time::Time;
//! use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
//! use rtklib2_formats::convert::scan::scan;
//! use rtklib2_stream::rinex_files::{RinexFileSet, default_names};
//!
//! struct Bytes(Vec<u8>);
//! impl ConvertInput for Bytes {
//!     fn name(&self) -> &str { "memory.rtcm3" }
//!     fn open(&self) -> io::Result<Box<dyn Read + '_>> {
//!         Ok(Box::new(Cursor::new(&self.0)))
//!     }
//! }
//! let input = Bytes(vec![
//!     0xd3, 0x00, 0x12, 0x3e, 0xa0, 0x07, 0x00, 0x00, 0x00, 0x00, 0x10, 0x0d,
//!     0x31, 0x2d, 0x00, 0x00, 0xfa, 0x01, 0x50, 0xad, 0x00, 0x8a, 0xb5, 0x42,
//! ]);
//! let folder = std::env::temp_dir().join(format!("rtklib2-rinex-doc-{}", std::process::id()));
//! std::fs::create_dir_all(&folder)?;
//! let path = folder.join("memory.rtcm3");
//! std::fs::write(&path, &input.0)?;
//! let path = path.to_str().ok_or("the temporary folder is not UTF-8 text")?;
//!
//! let mut options = ConvertOptions::default();
//! options.rtcm_time = Some(Time::from_gps_week(2300, 0.0)?);
//! let names = default_names(path, options.version);
//! let names = names.each_ref().map(|name| name.as_deref().unwrap_or(""));
//! let files = RinexFileSet::create(&[path], &names)?;
//! let inputs: [&dyn ConvertInput; 1] = [&input];
//! let scanned = scan(&inputs, InputFormat::Rtcm3, &options)?;
//! let written = files.write(&inputs, &scanned)?;
//! assert_eq!(written.records[0], 1);
//! assert!(folder.join("memory.obs").exists());
//! // No navigation record: the file is removed.
//! assert!(!folder.join("memory.nav").exists());
//! std::fs::remove_dir_all(&folder)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Write};

use rtklib2_core::time::Time;
use rtklib2_formats::convert::options::ConvertInput;
use rtklib2_formats::convert::scan::ScanResult;
use rtklib2_formats::convert::write::{RinexOutputs, WriteCounts, write_rinex};
use rtklib2_formats::rinex::NavFileKind;

use crate::file::{OutputError, create_distinct_outputs};

/// Last RINEX version, times 100, with a navigation file of its own for each system in
/// the default names (RTKLIB-EX value).
const SEPARATE_NAV_VERSION: u16 = 299;

/// One file of a conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RinexFile {
    /// The observation file.
    Observation,
    /// A navigation file.
    Navigation(NavFileKind),
    /// The log of the SBAS messages.
    SbasLog,
}

/// The files of a conversion, in the order of the output options of the program
/// `convbin`. Every array of this module with one item for each file has this order.
pub const RINEX_FILES: [RinexFile; 9] = [
    RinexFile::Observation,
    RinexFile::Navigation(NavFileKind::Mixed),
    RinexFile::Navigation(NavFileKind::Glonass),
    RinexFile::Navigation(NavFileKind::Sbas),
    RinexFile::Navigation(NavFileKind::Qzss),
    RinexFile::Navigation(NavFileKind::Galileo),
    RinexFile::Navigation(NavFileKind::BeiDou),
    RinexFile::Navigation(NavFileKind::NavIc),
    RinexFile::SbasLog,
];

impl RinexFile {
    /// The extension of the default name, without the dot (RTKLIB-EX values).
    pub fn extension(self) -> &'static str {
        match self {
            RinexFile::Observation => "obs",
            RinexFile::Navigation(NavFileKind::Glonass) => "gnav",
            RinexFile::Navigation(NavFileKind::Sbas) => "hnav",
            RinexFile::Navigation(NavFileKind::Qzss) => "qnav",
            RinexFile::Navigation(NavFileKind::Galileo) => "lnav",
            RinexFile::Navigation(NavFileKind::BeiDou) => "cnav",
            RinexFile::Navigation(NavFileKind::NavIc) => "inav",
            // The mixed file. The type of the kinds is open to new ones.
            RinexFile::Navigation(_) => "nav",
            RinexFile::SbasLog => "sbs",
        }
    }
}

/// The default names of the files of a conversion of `input`, in the order of
/// [`RINEX_FILES`]: `<stem>.<extension>`, or `None` when the RINEX version (times 100, for
/// example 304) has no such file. Navigation files of one system exist only up to
/// version 2.99.
///
/// The stem is `input` up to its last dot, with each `*` of a file pattern read as `0`.
/// The rule is that of RTKLIB-EX and looks at the whole text: a dot in a folder name ends
/// the stem when the file name has none (`a.b/log` gives `a.obs`). Give a file name
/// without folders to avoid this.
pub fn default_names(input: &str, version: u16) -> [Option<String>; 9] {
    let input = input.replace('*', "0");
    let stem = input
        .rsplit_once('.')
        .map_or(input.as_str(), |(stem, _)| stem);
    RINEX_FILES.map(|file| {
        let separate = matches!(file, RinexFile::Navigation(kind) if kind != NavFileKind::Mixed);
        (!separate || version <= SEPARATE_NAV_VERSION)
            .then(|| format!("{stem}.{}", file.extension()))
    })
}

/// The open files of a conversion. [`RinexFileSet::write`] writes and closes them.
#[derive(Debug)]
pub struct RinexFileSet {
    names: [String; RINEX_FILES.len()],
    files: [Option<BufWriter<File>>; RINEX_FILES.len()],
}

impl RinexFileSet {
    /// Opens the files with the given names, in the order of [`RINEX_FILES`]. An empty
    /// name means that there is no such file. `inputs` are the paths of the input files,
    /// which no output may name; they are not opened here.
    ///
    /// The files are opened by [`create_distinct_outputs`], with its rules for existing
    /// files and missing folders. When this call succeeds, an existing file with a given
    /// name has lost its old content; a set that is dropped without
    /// [`RinexFileSet::write`] leaves its files empty. The call can come before or after
    /// [`scan`](rtklib2_formats::convert::scan::scan) of the inputs; with the call after
    /// the scan, a failed scan changes no file.
    ///
    /// `write` removes a file by the name given here: with a relative name the working
    /// folder must stay the same until then.
    ///
    /// # Errors
    ///
    /// The error of [`create_distinct_outputs`]; the slots of the error are positions in
    /// `inputs` and `names`.
    ///
    /// ```
    /// use rtklib2_stream::rinex_files::RinexFileSet;
    ///
    /// let folder = std::env::temp_dir().join(format!("rtklib2-rinex-set-{}", std::process::id()));
    /// let path = folder.join("log.obs");
    /// let path = path.to_str().ok_or("the temporary folder is not UTF-8 text")?;
    /// let mut names = [""; 9];
    /// names[0] = path;
    /// let files = RinexFileSet::create(&[], &names)?;
    /// assert!(folder.join("log.obs").exists());
    /// drop(files);
    /// std::fs::remove_dir_all(&folder)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn create(inputs: &[&str], names: &[&str; 9]) -> Result<RinexFileSet, OutputError> {
        let mut files = create_distinct_outputs(inputs, names)?
            .into_iter()
            .map(|file| file.map(BufWriter::new));
        Ok(RinexFileSet {
            names: names.map(str::to_owned),
            files: std::array::from_fn(|_| files.next().flatten()),
        })
    }

    /// Writes the records of the inputs into the files ([`write_rinex`]), flushes them in
    /// the order of [`RINEX_FILES`], closes them and removes each one that got no record.
    /// A failed removal is no error, see [`Written::not_removed`]. `inputs` and `scanned`
    /// are those of [`scan`](rtklib2_formats::convert::scan::scan).
    ///
    /// # Errors
    ///
    /// [`RinexFilesError::Convert`] when the conversion fails, for example because an
    /// input cannot be read or a file cannot be written (a full disk); such an error does
    /// not name the file. [`RinexFilesError::Flush`] when a file cannot be flushed after
    /// that. The files are closed and stay as they are: removing them is the work of the
    /// caller.
    ///
    /// The example of the [module documentation](self) calls this.
    pub fn write(
        mut self,
        inputs: &[&dyn ConvertInput],
        scanned: &ScanResult,
    ) -> Result<Written, RinexFilesError> {
        let open: [bool; RINEX_FILES.len()] =
            std::array::from_fn(|index| self.files[index].is_some());
        let counts = {
            let mut outputs = RinexOutputs::new();
            for (kind, file) in RINEX_FILES.iter().zip(&mut self.files) {
                let Some(file) = file else { continue };
                match kind {
                    RinexFile::Observation => outputs.observation = Some(file),
                    RinexFile::Navigation(kind) => outputs.navigation.push((*kind, file)),
                    RinexFile::SbasLog => outputs.sbas_log = Some(file),
                }
            }
            write_rinex(inputs, scanned, &mut outputs).map_err(RinexFilesError::Convert)?
        };
        for (index, file) in self.files.iter_mut().enumerate() {
            if let Some(Err(error)) = file.as_mut().map(Write::flush) {
                return Err(RinexFilesError::Flush { file: index, error });
            }
        }
        // Closes the files before they are removed.
        drop(self.files);
        let records = counts_by_output(&counts, &open);
        // Only opened files are removed, by the name that was opened.
        let mut not_removed = Vec::new();
        for (index, name) in self.names.iter().enumerate() {
            if open[index] && records[index] == 0 && std::fs::remove_file(name).is_err() {
                not_removed.push(index);
            }
        }
        let span = (open[0] && records[0] > 0)
            .then_some((scanned.obs_header.first, scanned.obs_header.last));
        let time_marks = if open[0] { counts.time_marks } else { 0 };
        Ok(Written {
            records,
            time_marks,
            span,
            not_removed,
        })
    }
}

/// What [`RinexFileSet::write`] wrote.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// The records of each file, in the order of [`RINEX_FILES`]: epochs for the
    /// observation file, lines for the SBAS message log. A file that was not opened has
    /// 0. An opened file with 0 was removed, unless `not_removed` names it.
    pub records: [usize; 9],
    /// The time marks of the observation file.
    pub time_marks: usize,
    /// The first and the last time of the observations; `None` when the observation file
    /// got no record.
    pub span: Option<(Time, Time)>,
    /// The positions in [`RINEX_FILES`] of the empty files that could not be removed.
    pub not_removed: Vec<usize>,
}

/// Why [`RinexFileSet::write`] failed.
#[non_exhaustive]
#[derive(Debug)]
pub enum RinexFilesError {
    /// The conversion failed, for example because an input could not be read or a file
    /// could not be written. The text of `rtklib2_formats::Error::Io` is `read error: ...`
    /// for both.
    Convert(rtklib2_formats::Error),
    /// A file could not be flushed after the conversion. The converter flushes each file
    /// itself, so a failed write is a [`RinexFilesError::Convert`].
    Flush {
        /// Position of the file in [`RINEX_FILES`].
        file: usize,
        /// Operating system error.
        error: io::Error,
    },
}

impl fmt::Display for RinexFilesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RinexFilesError::Convert(error) => error.fmt(f),
            RinexFilesError::Flush { file, error } => {
                write!(f, "output {file} write error: {error}")
            }
        }
    }
}

impl std::error::Error for RinexFilesError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RinexFilesError::Convert(error) => error.source(),
            RinexFilesError::Flush { error, .. } => Some(error),
        }
    }
}

/// The records written to each output, in the order of the outputs. An output that is
/// not open has 0.
fn counts_by_output(counts: &WriteCounts, open: &[bool]) -> [usize; RINEX_FILES.len()] {
    let mut result = [0; RINEX_FILES.len()];
    let mut navigation = counts.navigation.iter();
    for (index, is_open) in open.iter().enumerate() {
        if !is_open {
            continue;
        }
        result[index] = match index {
            0 => counts.observation,
            1..=7 => navigation.next().copied().unwrap_or(0),
            _ => counts.sbas_log,
        };
    }
    result
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{Cursor, Read};
    use std::path::Path;

    use rtklib2_formats::convert::obstypes::ObsKinds;
    use rtklib2_formats::convert::options::{ConvertOptions, InputFormat};
    use rtklib2_formats::convert::scan::scan;

    use super::*;
    use crate::stream::test_support::Temp;

    /// The records of the public log in the runs of RTKLIB-EX `convbin` with the options
    /// `-od -os -oi` and `-d`, versions 3.04 and 2.11: status lines of the runs `dn1`
    /// and `dn2` (section 27 of `testdata/reference/commands.txt`).
    const RECORDS_304: [usize; 9] = [242, 22, 0, 0, 0, 0, 0, 0, 482];
    const RECORDS_211: [usize; 9] = [242, 18, 0, 4, 0, 0, 0, 0, 482];

    /// Bytes before the read error of [`Log::fail`].
    const BYTES_BEFORE_ERROR: u64 = 20_000;

    /// The public log, held in memory.
    struct Log {
        bytes: Vec<u8>,
        /// When set, a read ends with an error after some bytes.
        fail: Cell<bool>,
    }

    struct Broken<R>(R);

    impl<R: Read> Read for Broken<R> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            match self.0.read(buffer)? {
                0 => Err(io::Error::other("made-up read error")),
                count => Ok(count),
            }
        }
    }

    impl ConvertInput for Log {
        fn name(&self) -> &str {
            "ubx_20080526.ubx"
        }

        fn open(&self) -> io::Result<Box<dyn Read + '_>> {
            let bytes = Cursor::new(&self.bytes);
            Ok(if self.fail.get() {
                Box::new(Broken(bytes.take(BYTES_BEFORE_ERROR)))
            } else {
                Box::new(bytes)
            })
        }
    }

    fn public_log() -> Log {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/raw/ubx_20080526.ubx");
        Log {
            bytes: std::fs::read(path).expect("public log"),
            fail: Cell::new(false),
        }
    }

    fn options(version: u16) -> ConvertOptions {
        let mut options = ConvertOptions::default();
        options.version = version;
        options.kinds = ObsKinds::new(true, true, true, true);
        options.ionosphere = true;
        options
    }

    /// The default names of the log in `folder`.
    fn names_in(folder: &Temp, version: u16) -> [String; 9] {
        std::fs::create_dir_all(&folder.0).expect("folder");
        default_names("log.ubx", version).map(|name| {
            name.map_or_else(String::new, |name| {
                folder.0.join(name).to_str().expect("path text").to_owned()
            })
        })
    }

    fn open_set(names: &[String; 9]) -> RinexFileSet {
        RinexFileSet::create(&[], &names.each_ref().map(String::as_str)).expect("files")
    }

    fn convert(log: &Log, version: u16, names: &[String; 9]) -> Written {
        let inputs: [&dyn ConvertInput; 1] = [log];
        let files = open_set(names);
        let scanned = scan(&inputs, InputFormat::Ubx, &options(version)).expect("scan");
        files.write(&inputs, &scanned).expect("write")
    }

    fn exists(names: &[String; 9]) -> [bool; 9] {
        names
            .each_ref()
            .map(|name| !name.is_empty() && Path::new(name).exists())
    }

    /// Expected names: those of the runs of RTKLIB-EX `convbin` with `-d` (section 27 of
    /// `testdata/reference/commands.txt`); the names of the files that those runs remove
    /// follow the output rule of RTKLIB-EX (source, read).
    #[test]
    fn default_names_follow_the_version() {
        let name = |text: &str| Some(text.to_owned());
        assert_eq!(
            default_names("a/log.ubx", 304),
            [
                name("a/log.obs"),
                name("a/log.nav"),
                None,
                None,
                None,
                None,
                None,
                None,
                name("a/log.sbs"),
            ]
        );
        assert_eq!(
            default_names("a/log.ubx", 211),
            [
                "obs", "nav", "gnav", "hnav", "qnav", "lnav", "cnav", "inav", "sbs"
            ]
            .map(|extension| Some(format!("a/log.{extension}")))
        );
        for (input, expected) in [
            ("a.b.ubx", "a.b.obs"),
            ("log", "log.obs"),
            ("a.b/log", "a.obs"),
            ("x*y.ubx", "x0y.obs"),
        ] {
            assert_eq!(default_names(input, 304)[0].as_deref(), Some(expected));
        }
    }

    #[test]
    fn writes_the_records_of_c() {
        let log = public_log();
        for (version, records) in [(304, RECORDS_304), (211, RECORDS_211)] {
            let folder = Temp::new("records");
            let names = names_in(&folder, version);
            let written = convert(&log, version, &names);
            assert_eq!(written.records, records, "{version}");
            assert_eq!(written.time_marks, 0, "{version}");
            let span = written
                .span
                .map(|(first, last)| (first.format(0), last.format(0)));
            assert_eq!(
                span,
                Some((
                    "2008/05/26 05:59:25".to_owned(),
                    "2008/05/26 06:03:26".to_owned()
                )),
                "{version}"
            );
        }
    }

    /// A file with no record is removed; a file with the name of one that was not opened
    /// stays.
    #[test]
    fn removes_the_opened_files_with_no_record() {
        let log = public_log();
        for (version, records) in [(304, RECORDS_304), (211, RECORDS_211)] {
            let folder = Temp::new("remove");
            let names = names_in(&folder, version);
            // Version 3.04 opens no GLONASS file.
            let other = folder.0.join("log.gnav");
            std::fs::write(&other, "old").expect("old file");
            let written = convert(&log, version, &names);
            assert!(written.not_removed.is_empty(), "{version}");
            assert_eq!(exists(&names), records.map(|count| count > 0), "{version}");
            assert_eq!(other.exists(), version == 304, "{version}");
        }
    }

    /// Only the observation file, the SBAS navigation file and the SBAS log are open:
    /// each count stays at the position of its file.
    #[test]
    fn counts_stay_at_the_position_of_the_file() {
        let folder = Temp::new("positions");
        let mut names = names_in(&folder, 211);
        for (index, name) in names.iter_mut().enumerate() {
            if ![0, 3, 8].contains(&index) {
                name.clear();
            }
        }
        let written = convert(&public_log(), 211, &names);
        assert_eq!(written.records, [242, 0, 0, 4, 0, 0, 0, 0, 482]);
        assert_eq!(RINEX_FILES[3], RinexFile::Navigation(NavFileKind::Sbas));
    }

    #[test]
    fn a_read_error_of_the_second_pass_leaves_the_files() {
        let folder = Temp::new("error");
        let names = names_in(&folder, 304);
        let log = public_log();
        let inputs: [&dyn ConvertInput; 1] = [&log];
        let files = open_set(&names);
        let scanned = scan(&inputs, InputFormat::Ubx, &options(304)).expect("scan");
        log.fail.set(true);
        let Err(error) = files.write(&inputs, &scanned) else {
            panic!("no error");
        };
        assert!(matches!(error, RinexFilesError::Convert(_)), "{error:?}");
        // The text is that of the converter, with nothing added.
        assert_eq!(error.to_string(), "read error: made-up read error");
        // The files stay: removing them is the work of the caller.
        for name in names.iter().filter(|name| !name.is_empty()) {
            std::fs::remove_file(name).expect("remove");
        }
    }

    #[test]
    fn counts_follow_the_open_outputs() {
        let mut counts = WriteCounts::default();
        counts.observation = 5;
        counts.navigation = vec![7, 9];
        counts.sbas_log = 3;
        let open = [true, true, false, false, false, true, false, false, true];
        assert_eq!(
            counts_by_output(&counts, &open),
            [5, 7, 0, 0, 0, 9, 0, 0, 3]
        );
    }
}
