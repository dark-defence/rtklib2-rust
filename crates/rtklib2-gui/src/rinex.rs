//! Makes RINEX files from a recording of a u-blox receiver. No drawing.
//!
//! [`plan`] looks at the names, [`run`] does the work. The files are those of
//! `rtklib2 convbin -od -os -oi` run in the folder of the recording, with the chosen
//! version, signal strength and Doppler.
//!
//! The work writes into part files (`<final name>.part-<process id>`) beside the final
//! names and puts them in place only when all of them are complete. Every other way out
//! removes the part files, so an old file stays as it is. A part file of a program that
//! crashed stays in the folder. Another program can change the folder between the last
//! look at the final names and the rename.
//!
//! No text of this module holds a folder: only names of files.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::convert::obstypes::ObsKinds;
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::rinex::run_date_text;
use rtklib2_stream::clock::system_time;
use rtklib2_stream::file::OutputFailure;
use rtklib2_stream::rinex_files::{
    RINEX_FILES, RinexFile, RinexFileSet, RinexFilesError, default_names,
};

use crate::job::Progress;

/// Every text of the window of RINEX files, in one place.
pub(crate) mod text {
    use rtklib2_core::time::Time;
    use rtklib2_formats::rinex::NavFileKind;
    use rtklib2_stream::rinex_files::RinexFile;

    pub(crate) const TITLE: &str = "Make RINEX files";
    pub(crate) const FROM: &str = "From";
    pub(crate) const VERSION: &str = "Version";
    pub(crate) const VERSION_304: &str = "3.04";
    pub(crate) const VERSION_211: &str = "2.11";
    pub(crate) const STRENGTH: &str = "Signal strength";
    pub(crate) const STRENGTH_HOVER: &str = "Needed for the weight by signal strength.";
    pub(crate) const DOPPLER: &str = "Doppler";
    pub(crate) const FILES_HEADING: &str = "Files in the folder of the recording:";
    pub(crate) const REPLACED: &str = "is there, will be replaced";
    pub(crate) const NOTE: &str = "A file with no data is not made. The recording stays as it is.";
    pub(crate) const MAKE: &str = "Make RINEX";
    pub(crate) const CLOSE: &str = "Close";
    pub(crate) const CANCEL: &str = "Cancel";
    pub(crate) const TRY_AGAIN: &str = "Try again";
    pub(crate) const WORKING: &str =
        "You can go on working. Old files stay as they are until the new ones are complete.";
    pub(crate) const BUSY: &str = "RINEX files are being made.";
    pub(crate) const IN_FOLDER: &str = "The files are in the folder of the recording.";
    pub(crate) const EPOCHS: &str = "epochs";
    pub(crate) const NAV_RECORDS: &str = "navigation records";
    pub(crate) const SBAS_MESSAGES: &str = "SBAS messages";
    pub(crate) const NOT_MADE: &str = "no data, not made";
    pub(crate) const OLD_STAYS: &str = "no data, old file stays";
    pub(crate) const CANCELLED: &str = "Cancelled. No file was changed.";
    pub(crate) const UNCHANGED: &str = "No file was changed.";
    pub(crate) const NOT_UTF8: &str = "The name or the folder of this recording is not \
        UTF-8 text. Rename it first.";
    pub(crate) const NO_MEASUREMENTS: &str = "No measurements in this recording, so no \
        file was made. Turn on raw measurements in RAM before you record.";
    pub(crate) const FOLDER_REFUSES: &str =
        "The files cannot be made in the folder of the recording.";
    pub(crate) const NOT_CONVERTED: &str = "The recording cannot be converted";
    pub(crate) const STOPPED: &str = "Making the files stopped with an error.";

    /// The button that replaces `files` files and makes the RINEX files.
    pub(crate) fn replace_and_make(files: usize) -> String {
        let noun = if files == 1 { "file" } else { "files" };
        format!("Replace {files} {noun} and make RINEX")
    }

    /// What a file of the list holds. Version 2.11 has a file of its own for each
    /// system beside the GPS one (`separate`).
    pub(crate) fn holds(file: RinexFile, separate: bool) -> &'static str {
        match file {
            RinexFile::Observation => "observations",
            RinexFile::SbasLog => SBAS_MESSAGES,
            RinexFile::Navigation(NavFileKind::Glonass) => "navigation, GLONASS",
            RinexFile::Navigation(NavFileKind::Sbas) => "navigation, SBAS",
            RinexFile::Navigation(NavFileKind::Qzss) => "navigation, QZSS",
            RinexFile::Navigation(NavFileKind::Galileo) => "navigation, Galileo",
            RinexFile::Navigation(NavFileKind::BeiDou) => "navigation, BeiDou",
            RinexFile::Navigation(NavFileKind::NavIc) => "navigation, NavIC",
            RinexFile::Navigation(_) if separate => "navigation, GPS",
            RinexFile::Navigation(_) => "navigation, all systems",
        }
    }

    pub(crate) fn time_marks(count: usize) -> String {
        format!("Time marks: {count}")
    }

    /// The first and the last time of the observations, both in GPST. The date of the
    /// last one shows only when it is another day.
    pub(crate) fn span(first: Time, last: Time) -> String {
        let (first, last) = (first.format(0), last.format(0));
        let parts = |time: &str| {
            let (date, clock) = time.split_once(' ').unwrap_or((time, ""));
            (date.replace('/', "-"), clock.to_owned())
        };
        let (first_date, first_clock) = parts(&first);
        let (last_date, last_clock) = parts(&last);
        let last_date = if last_date == first_date {
            String::new()
        } else {
            format!("{last_date}, ")
        };
        format!("{first_date}, {first_clock} to {last_date}{last_clock} GPST")
    }

    pub(crate) fn unreadable(words: &str) -> String {
        format!("The recording cannot be read: {words}. {UNCHANGED}")
    }

    pub(crate) fn unwritable(words: &str) -> String {
        format!("The files cannot be written: {words}. {UNCHANGED}")
    }

    pub(crate) fn file_unwritable(name: &str, words: &str) -> String {
        format!("{name} cannot be written: {words}. {UNCHANGED}")
    }

    pub(crate) fn file_refused(name: &str, words: &str) -> String {
        format!("{name} cannot be made: {words}. {UNCHANGED}")
    }

    pub(crate) fn appeared(name: &str) -> String {
        format!("{name} appeared meanwhile. {UNCHANGED}")
    }

    /// A rename failed; `placed` are the files that are new already.
    pub(crate) fn not_placed(name: &str, words: &str, placed: &[&str]) -> String {
        let mut text = format!("{name} cannot be put in place: {words}.");
        if !placed.is_empty() {
            text.push_str(&format!(" Already new: {}.", placed.join(", ")));
        }
        text
    }

    pub(crate) fn not_removed(part: &str) -> String {
        format!("{part} could not be removed.")
    }
}
