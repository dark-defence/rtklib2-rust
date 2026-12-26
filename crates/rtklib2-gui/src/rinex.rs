//! Makes RINEX files from a recording of a u-blox receiver. No drawing.
//!
//! [`plan`] looks at the names, [`run`] does the work. The files are those of
//! `rtklib2 convbin -od -os -oi` run in the folder of the recording, with the chosen
//! version, signal strength and Doppler.
//!
//! The work writes into part files (`<final name>.part-<process id>`) beside the final
//! names and puts them in place only when all of them are complete. Every other way out
//! removes the part files, and the old files stay as they are. Only a rename that fails
//! leaves the files before it new; its text names them. A part file of a program that
//! crashed stays in the folder. Another program can change the folder between the last
//! look at the final names and the rename.
//!
//! A file name that is the recording itself, by name or as a file (for example when the
//! recording is a link), gets `_` at its end. This is checked again before the renames.
//! Nothing is renamed then when the recording is no longer at its path; another file
//! that was put at that path during the run is taken for the recording.
//!
//! No text of this module holds a folder: only names of files.

use std::cell::{Cell, RefCell};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::convert::obstypes::ObsKinds;
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::rinex::run_date_text;
use rtklib2_stream::clock::system_time;
use rtklib2_stream::file::{OutputFailure, names_one_file};
use rtklib2_stream::rinex_files::{
    RINEX_FILES, RinexFile, RinexFileSet, RinexFilesError, default_names,
};

use crate::job::Progress;

/// Every text of the window of RINEX files, in one place.
pub(crate) mod text {
    use rtklib2_core::time::Time;
    use rtklib2_formats::rinex::NavFileKind;
    use rtklib2_stream::rinex_files::RinexFile;

    use crate::solution_file::grouped;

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
    /// The button that opens the window, at a recording.
    pub(crate) const BUTTON: &str = "Make RINEX...";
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
    pub(crate) const MOVED: &str = "The recording was moved or removed while the files \
        were made. No file was changed.";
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

    /// The size of a file of `bytes` bytes, in millions of bytes with one decimal.
    pub(crate) fn size(bytes: u64) -> String {
        let tenths = bytes.saturating_add(50_000) / 100_000;
        let millions = usize::try_from(tenths / 10).unwrap_or(usize::MAX);
        format!("{}.{} MB", grouped(millions), tenths % 10)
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
        format!("Time marks: {}", grouped(count))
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

    /// The recording became the file of this name during the run.
    pub(crate) fn in_the_way(name: &str) -> String {
        format!(
            "The recording was in the way of {name}. No file was changed, and the \
             recording is kept."
        )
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

/// How often the input is read at most: the scan, the approximate position and the
/// writing.
const PASSES: u64 = 3;

/// The RINEX version of the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    V304,
    V211,
}

impl Version {
    /// The version times 100, as the converter takes it.
    pub(crate) fn number(self) -> u16 {
        match self {
            Version::V304 => 304,
            Version::V211 => 211,
        }
    }
}

/// What the user chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choices {
    pub(crate) version: Version,
    /// Signal strength observations.
    pub(crate) strength: bool,
    /// Doppler observations.
    pub(crate) doppler: bool,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            version: Version::V304,
            strength: true,
            doppler: true,
        }
    }
}

/// The options of a conversion with these choices; the rest is that of `convbin`.
pub(crate) fn options(choices: Choices) -> ConvertOptions {
    let mut options = ConvertOptions::default();
    options.version = choices.version.number();
    options.kinds = ObsKinds::new(true, true, choices.doppler, choices.strength);
    options.ionosphere = true;
    options.program = format!("rtklib2 {}", env!("CARGO_PKG_VERSION"));
    options.date = run_date_text(system_time());
    options
}

/// Why no files were made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The user stopped the work.
    Cancelled,
    /// The text for the user.
    Message(String),
}

/// What the run will read and make. It holds paths, so it has no `Debug`.
#[derive(Clone)]
pub(crate) struct Plan {
    /// The absolute path of the recording.
    input: String,
    name: String,
    choices: Choices,
    /// The name and the absolute path of each file, in the order of [`RINEX_FILES`];
    /// empty where the version has no such file.
    names: [String; RINEX_FILES.len()],
    finals: [String; RINEX_FILES.len()],
    /// Whether something had the final name when the plan was made.
    existing: [bool; RINEX_FILES.len()],
}

impl Plan {
    /// The name of the recording.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn choices(&self) -> Choices {
        self.choices
    }

    /// Changes the signal strength and the Doppler. The names follow the version, so
    /// another version needs a new plan.
    pub(crate) fn set_choices(&mut self, choices: Choices) {
        debug_assert_eq!(choices.version, self.choices.version);
        self.choices = choices;
    }

    /// The files that this conversion can make: the file, its name and whether
    /// something has that name.
    pub(crate) fn files(&self) -> impl Iterator<Item = (RinexFile, &str, bool)> {
        RINEX_FILES
            .into_iter()
            .zip(&self.names)
            .zip(self.existing)
            .filter(|((_, name), _)| !name.is_empty())
            .map(|((file, name), existing)| (file, name.as_str(), existing))
    }

    /// How many of the files are there already.
    pub(crate) fn replaced(&self) -> usize {
        self.files().filter(|(_, _, existing)| *existing).count()
    }
}

/// The words for an error of the system. The text of the error is not used: it can hold
/// a path.
fn words(error: &io::Error) -> String {
    use io::ErrorKind;
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".to_owned(),
        ErrorKind::PermissionDenied => "no permission".to_owned(),
        ErrorKind::ReadOnlyFilesystem => "the disk is read-only".to_owned(),
        ErrorKind::NotFound => "it is not there any more".to_owned(),
        _ => error.raw_os_error().map_or_else(
            || "unknown error".to_owned(),
            |number| format!("system error {number}"),
        ),
    }
}

/// Whether something, also a link with no target, has this path.
fn taken(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The names of the files beside the recording `input` in `folder`; empty where the
/// version has no such file. None of them is the recording.
fn output_names(
    input: &str,
    folder: &Path,
    name: &str,
    version: Version,
) -> [String; RINEX_FILES.len()] {
    let defaults = default_names(name, version.number());
    let one_file = |first: &str, second: &str| {
        let second = folder.join(second);
        second
            .to_str()
            .is_some_and(|second| names_one_file(first, second))
    };
    defaults.each_ref().map(|default| {
        let Some(default) = default else {
            return String::new();
        };
        let mut file = default.clone();
        let mut marked = false;
        // With `_` the name can be a link to another output, which is checked too.
        while file.eq_ignore_ascii_case(name)
            || one_file(input, &file)
            || (marked
                && defaults.iter().flatten().any(|other| {
                    other != default
                        && folder
                            .join(&file)
                            .to_str()
                            .is_some_and(|file| one_file(file, other))
                }))
        {
            file.push('_');
            marked = true;
        }
        file
    })
}

/// The plan for the recording at `path`. A relative path is made absolute, so a later
/// change of the working folder does not matter.
pub(crate) fn plan(path: &Path, choices: Choices) -> Result<Plan, Failure> {
    let not_utf8 = || Failure::Message(text::NOT_UTF8.to_owned());
    let input = std::path::absolute(path)
        .map_err(|error| Failure::Message(text::unreadable(&words(&error))))?;
    let name = input.file_name().and_then(|name| name.to_str());
    let name = name.ok_or_else(not_utf8)?.to_owned();
    let folder: PathBuf = input.parent().map(Path::to_path_buf).unwrap_or_default();
    let input = input.to_str().ok_or_else(not_utf8)?.to_owned();
    let names = output_names(&input, &folder, &name, choices.version);
    let mut finals: [String; RINEX_FILES.len()] = Default::default();
    for (path, file) in finals.iter_mut().zip(&names) {
        if !file.is_empty() {
            folder
                .join(file)
                .to_str()
                .ok_or_else(not_utf8)?
                .clone_into(path);
        }
    }
    let existing = finals
        .each_ref()
        .map(|path| !path.is_empty() && taken(path));
    Ok(Plan {
        input,
        name,
        choices,
        names,
        finals,
        existing,
    })
}

/// What became of one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    /// The file is new, with this many records.
    Records(usize),
    /// No record, and no file of this name.
    NoData,
    /// No record, so the file that was there stays.
    OldStays,
}

/// One row of the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) file: RinexFile,
    pub(crate) count: Count,
}

/// The result of a run.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Made {
    pub(crate) rows: Vec<Row>,
    pub(crate) time_marks: usize,
    /// The first and the last time of the observations.
    pub(crate) span: Option<(Time, Time)>,
    /// The names of the part files that could not be removed.
    pub(crate) left: Vec<String>,
}

/// Why the reader of the recording ended with an error. The converter gives one error
/// for reading and for writing, so this note tells them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Note {
    Cancelled,
    /// The words for the failed read.
    ReadFailed(String),
}

/// What went wrong in a run.
enum Cause<'a> {
    /// The size of the recording could not be read.
    Size(&'a io::Error),
    Open(&'a OutputFailure),
    Scan(&'a Error),
    Write(&'a RinexFilesError),
    /// The recording is no longer at its path.
    Moved,
    /// The recording became the file of this name during the run.
    InTheWay(&'a str),
    /// A file of this name was made by somebody else during the run.
    Appeared(&'a str),
    Rename {
        name: &'a str,
        error: &'a io::Error,
        placed: &'a [&'a str],
    },
    NoMeasurements,
}

/// The failure for the user. `names` are the final names of the files.
fn failure(cause: Cause<'_>, note: Option<&Note>, names: &[String; RINEX_FILES.len()]) -> Failure {
    let name = |file: usize| names.get(file).map_or("", String::as_str);
    let unreadable = match note {
        Some(Note::Cancelled) => return Failure::Cancelled,
        Some(Note::ReadFailed(words)) => Some(text::unreadable(words)),
        None => None,
    };
    let not_converted =
        |error: &Error| format!("{}: {error}. {}", text::NOT_CONVERTED, text::UNCHANGED);
    Failure::Message(match cause {
        Cause::Size(error) => text::unreadable(&words(error)),
        Cause::Open(OutputFailure::Open { output, error }) => {
            text::file_refused(name(*output), &words(error))
        }
        Cause::Open(_) => format!("{} {}", text::FOLDER_REFUSES, text::UNCHANGED),
        Cause::Scan(Error::Io(error)) => {
            unreadable.unwrap_or_else(|| text::unreadable(&words(error)))
        }
        Cause::Scan(error) => not_converted(error),
        Cause::Write(RinexFilesError::Convert(Error::Io(error))) => {
            unreadable.unwrap_or_else(|| text::unwritable(&words(error)))
        }
        Cause::Write(RinexFilesError::Convert(error)) => not_converted(error),
        Cause::Write(RinexFilesError::Flush { file, error }) => {
            text::file_unwritable(name(*file), &words(error))
        }
        Cause::Write(_) => format!("{}. {}", text::NOT_CONVERTED, text::UNCHANGED),
        Cause::Moved => text::MOVED.to_owned(),
        Cause::InTheWay(name) => text::in_the_way(name),
        Cause::Appeared(name) => text::appeared(name),
        Cause::Rename {
            name,
            error,
            placed,
        } => text::not_placed(name, &words(error), placed),
        Cause::NoMeasurements => text::NO_MEASUREMENTS.to_owned(),
    })
}

/// How the recording is opened. A test gives its own.
pub(crate) type Opener<'a> = dyn Fn(&Path) -> io::Result<Box<dyn Read>> + 'a;

/// The recording as the input of the converter: only its first `len` bytes, so a
/// recording that still grows gives the same bytes in every pass.
struct Recording<'a> {
    path: &'a Path,
    name: &'a str,
    len: u64,
    progress: &'a Progress,
    opener: &'a Opener<'a>,
    /// The passes that have started.
    passes: Cell<u64>,
    note: RefCell<Option<Note>>,
}

impl Recording<'_> {
    /// Keeps the first reason.
    fn note(&self, note: Note) {
        self.note.borrow_mut().get_or_insert(note);
    }

    fn noted(&self) -> Option<Note> {
        self.note.borrow().clone()
    }

    /// Shows that `done` bytes of all passes are read. It never goes back, and the
    /// total is left for the end of the run.
    fn advance(&self, done: u64) {
        let done = done.min((PASSES * self.len).saturating_sub(1));
        self.progress
            .add_done(done.saturating_sub(self.progress.done()));
    }

    /// The first part of the work is over: the writing reads the last pass.
    fn scanned(&self) {
        self.passes.set(PASSES - 1);
        self.advance((PASSES - 1) * self.len);
    }

    /// The error that stops the converter after a cancel.
    fn check_cancel(&self) -> io::Result<()> {
        if self.progress.is_cancelled() {
            self.note(Note::Cancelled);
            return Err(io::Error::other("cancelled"));
        }
        Ok(())
    }
}

impl ConvertInput for Recording<'_> {
    fn name(&self) -> &str {
        self.name
    }

    fn open(&self) -> io::Result<Box<dyn Read + '_>> {
        self.check_cancel()?;
        let pass = self.passes.get();
        self.passes.set(pass + 1);
        match (self.opener)(self.path) {
            Ok(source) => Ok(Box::new(Counted {
                recording: self,
                source: source.take(self.len),
                at: pass.min(PASSES - 1) * self.len,
            })),
            Err(error) => {
                self.note(Note::ReadFailed(words(&error)));
                Err(error)
            }
        }
    }
}

/// One pass over the recording.
struct Counted<'a> {
    recording: &'a Recording<'a>,
    source: io::Take<Box<dyn Read>>,
    /// The bytes of all passes up to here.
    at: u64,
}

impl Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // The end reads nothing, so it needs no look at the cancel flag.
        if self.source.limit() == 0 {
            return Ok(0);
        }
        self.recording.check_cancel()?;
        match self.source.read(buffer) {
            Ok(count) => {
                self.at += count as u64;
                self.recording.advance(self.at);
                Ok(count)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::Interrupted {
                    self.recording.note(Note::ReadFailed(words(&error)));
                }
                Err(error)
            }
        }
    }
}

/// The part files of one run. Each one that is still there is removed when this is
/// cleared or dropped. It is made before the files are, so it also covers a failed
/// opening.
struct Parts {
    /// The absolute paths, in the order of [`RINEX_FILES`]; empty where there is none.
    paths: [String; RINEX_FILES.len()],
}

impl Parts {
    /// Free part names for the final paths.
    fn new(finals: &[String; RINEX_FILES.len()]) -> Parts {
        let id = std::process::id();
        Parts {
            paths: finals.each_ref().map(|path| {
                if path.is_empty() {
                    return String::new();
                }
                let mut part = format!("{path}.part-{id}");
                // The name of a file that is there is not ours: opening would empty
                // it and the clean-up would remove it.
                let mut next = 2;
                while taken(&part) {
                    part = format!("{path}.part-{id}-{next}");
                    next += 1;
                }
                part
            }),
        }
    }

    /// Removes the part files and gives the names of those that stay.
    fn clear(&mut self) -> Vec<String> {
        let mut left = Vec::new();
        for path in &mut self.paths {
            let path = std::mem::take(path);
            if !path.is_empty() && std::fs::remove_file(&path).is_err() && taken(&path) {
                let name = Path::new(&path).file_name();
                left.push(name.map_or_else(String::new, |n| n.to_string_lossy().into()));
            }
        }
        left
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Makes the files of the plan. `progress` shows the bytes of all passes and stops the
/// work.
pub(crate) fn run(plan: &Plan, progress: &Progress) -> Result<Made, Failure> {
    run_with(plan, progress, &|path| Ok(Box::new(File::open(path)?)))
}

/// [`run`] with another way to open the recording.
pub(crate) fn run_with(
    plan: &Plan,
    progress: &Progress,
    opener: &Opener<'_>,
) -> Result<Made, Failure> {
    // First: a folder that somebody has removed is not made again.
    let len = std::fs::metadata(&plan.input)
        .map_err(|error| failure(Cause::Size(&error), None, &plan.names))?
        .len();
    progress.set_total(PASSES * len);
    let recording = Recording {
        path: Path::new(&plan.input),
        name: &plan.name,
        len,
        progress,
        opener,
        passes: Cell::new(0),
        note: RefCell::new(None),
    };
    let mut parts = Parts::new(&plan.finals);
    // `convert` owns the set of files, so the files are closed before they are
    // removed: Windows may keep an open file.
    let result = convert(plan, &recording, &parts);
    let left = parts.clear();
    match result {
        Ok(made) => {
            progress.add_done((PASSES * len).saturating_sub(progress.done()));
            Ok(Made { left, ..made })
        }
        Err(failure) if left.is_empty() => Err(failure),
        Err(failure) => {
            let mut message = match failure {
                Failure::Cancelled => text::CANCELLED.to_owned(),
                Failure::Message(message) => message,
            };
            for part in &left {
                message.push(' ');
                message.push_str(&text::not_removed(part));
            }
            Err(Failure::Message(message))
        }
    }
}

/// Writes the file at `path` through to the disk.
fn sync(path: &str) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Writes the part files and renames them to the final names.
fn convert(plan: &Plan, recording: &Recording<'_>, parts: &Parts) -> Result<Made, Failure> {
    let names = &plan.names;
    let fail = |cause: Cause<'_>| failure(cause, recording.noted().as_ref(), names);
    // Stops the run when the user wants it, or when a read error was passed over.
    let check = || -> Result<(), Failure> {
        if recording.progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        match recording.noted() {
            Some(Note::ReadFailed(words)) => Err(Failure::Message(text::unreadable(&words))),
            Some(Note::Cancelled) => Err(Failure::Cancelled),
            None => Ok(()),
        }
    };

    let part_names = parts.paths.each_ref().map(String::as_str);
    let files = RinexFileSet::create(&[&plan.input], &part_names)
        .map_err(|error| fail(Cause::Open(&error.failure)))?;
    let inputs: [&dyn ConvertInput; 1] = [recording];
    let scanned = scan(&inputs, InputFormat::Ubx, &options(plan.choices))
        .map_err(|error| fail(Cause::Scan(&error)))?;
    check()?;
    recording.scanned();
    let written = files
        .write(&inputs, &scanned)
        .map_err(|error| fail(Cause::Write(&error)))?;
    check()?;
    if written.records[0] == 0 {
        return Err(fail(Cause::NoMeasurements));
    }
    // Every part file is on the disk before the first rename: a late write error (a
    // network folder) or a power loss must not leave a short file where the old one was.
    for (index, part) in parts.paths.iter().enumerate() {
        if part.is_empty() || written.records[index] == 0 {
            continue;
        }
        sync(part)
            .map_err(|error| fail(Cause::Write(&RinexFilesError::Flush { file: index, error })))?;
    }
    check()?;
    // A recording that was renamed onto an output name is not found by its old path.
    // Another file at that path is not told apart from the recording.
    if !Path::new(&plan.input).is_file() {
        return Err(fail(Cause::Moved));
    }
    // A rename replaces what the name leads to, so no rename when one is the recording.
    for (path, name) in plan.finals.iter().zip(names) {
        if !path.is_empty() && names_one_file(&plan.input, path) {
            return Err(fail(Cause::InTheWay(name)));
        }
    }
    for ((path, name), existing) in plan.finals.iter().zip(names).zip(plan.existing) {
        if !path.is_empty() && !existing && taken(path) {
            return Err(fail(Cause::Appeared(name)));
        }
    }
    let mut placed: Vec<&str> = Vec::new();
    let mut rows = Vec::new();
    for (index, file) in RINEX_FILES.into_iter().enumerate() {
        let name = &names[index];
        if name.is_empty() {
            continue;
        }
        let records = written.records[index];
        let count = if records > 0 {
            std::fs::rename(&parts.paths[index], &plan.finals[index]).map_err(|error| {
                fail(Cause::Rename {
                    name,
                    error: &error,
                    placed: &placed,
                })
            })?;
            placed.push(name);
            Count::Records(records)
        } else if plan.existing[index] {
            Count::OldStays
        } else {
            Count::NoData
        };
        rows.push(Row {
            name: name.clone(),
            file,
            count,
        });
    }
    Ok(Made {
        rows,
        time_marks: written.time_marks,
        span: written.span,
        left: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
