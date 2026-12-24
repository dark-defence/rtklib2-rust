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
    /// files and missing folders. The call can come before or after
    /// [`scan`](rtklib2_formats::convert::scan::scan) of the inputs.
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

    /// Writes the records of the inputs into the files
    /// ([`write_rinex`]), flushes them in the order of [`RINEX_FILES`], closes them and
    /// removes each one that got no record. `inputs` and `scanned` are those of
    /// [`scan`](rtklib2_formats::convert::scan::scan).
    ///
    /// # Errors
    ///
    /// [`RinexFilesError::Convert`] when the conversion fails and
    /// [`RinexFilesError::Flush`] when a file cannot be flushed. The files are closed and
    /// stay as they are: removing them is the work of the caller.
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
    /// 0; an opened file with 0 was removed.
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
    /// The conversion failed, for example at a read or a write error.
    Convert(rtklib2_formats::Error),
    /// The last text of a file could not be written.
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
    use super::*;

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
