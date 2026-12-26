//! Tests of the work that makes RINEX files. No window, no network and no receiver.
//! The expected files are the stored output of the C program `convbin` for the public
//! log (`testdata/reference/commands.txt`, "Public UBX log and convbin runs").

use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::Duration;

use super::*;
use crate::common;
use crate::convbin;
use crate::job::Job;

/// The public log, and the start of the names of its stored files.
const LOG: &str = "ubx_20080526.ubx";

/// Width of the program field of a header line.
const PROGRAM_WIDTH: usize = 20;

/// The text of an old file.
const OLD: &str = "old";

/// A folder of its own for one test, removed at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let path =
            std::env::temp_dir().join(format!("rtklib2-gui-rinex-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("folder");
        Temp(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.file(name);
        fs::write(&path, bytes).expect("test file");
        path
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.file(name)).expect("file")
    }

    /// The names in the folder, in order.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .expect("folder")
            .map(|entry| entry.expect("entry").file_name())
            .map(|name| name.into_string().expect("name text"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn log_bytes() -> Vec<u8> {
    common::read_bytes("raw/ubx_20080526.ubx")
}

fn version(version: Version) -> Choices {
    Choices {
        version,
        ..Choices::default()
    }
}

fn planned(path: &Path, choices: Choices) -> Plan {
    plan(path, choices).expect("a plan")
}

/// A folder with the public log and its plan.
fn with_log(name: &str, choices: Choices) -> (Temp, Plan) {
    let folder = Temp::new(name);
    let plan = planned(&folder.put(LOG, log_bytes()), choices);
    (folder, plan)
}

/// What a test does after a read of the recording: the number of the opening, from 0,
/// and the bytes read in it.
type Hook = Rc<dyn Fn(usize, u64) -> io::Result<()>>;

struct Hooked {
    file: File,
    pass: usize,
    at: u64,
    hook: Hook,
}

impl Read for Hooked {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buffer)?;
        self.at += count as u64;
        (self.hook)(self.pass, self.at)?;
        Ok(count)
    }
}

fn run_hooked(plan: &Plan, progress: &Progress, hook: Hook) -> Result<Made, Failure> {
    let opens = Cell::new(0);
    run_with(plan, progress, &move |path| {
        let pass = opens.replace(opens.get() + 1);
        Ok(Box::new(Hooked {
            file: File::open(path)?,
            pass,
            at: 0,
            hook: Rc::clone(&hook),
        }))
    })
}

fn made(plan: &Plan) -> Made {
    run(plan, &Progress::default()).expect("files")
}

fn message(result: Result<Made, Failure>) -> String {
    match result {
        Err(Failure::Message(message)) => message,
        other => panic!("no message: {other:?}"),
    }
}

/// A written file with the program field of the stored files.
fn as_c_program(text: &str) -> String {
    let ours = format!("rtklib2 {}", env!("CARGO_PKG_VERSION"));
    let ours = format!("{ours:<PROGRAM_WIDTH$}");
    let c = format!("{:<PROGRAM_WIDTH$}", "CONVBIN EX 2.5.1");
    text.split_inclusive('\n')
        .map(|line| {
            if convbin::is_program_line(line) {
                assert_eq!(line.get(..PROGRAM_WIDTH), Some(ours.as_str()));
                line.replacen(&ours, &c, 1)
            } else {
                line.to_owned()
            }
        })
        .collect()
}

/// The stored C file with the input line of a recording of this name.
fn stored(reference: &str) -> String {
    convbin::with_input_comments(&convbin::stored_text(reference), &[LOG])
}

fn assert_obs(folder: &Temp, reference: &str) {
    let written = as_c_program(&folder.text("ubx_20080526.obs"));
    assert_eq!(
        convbin::obs_file_difference(&written, &stored(reference)),
        None
    );
}

fn assert_nav(folder: &Temp, name: &str, reference: &str) {
    let written = as_c_program(&folder.text(name));
    assert_eq!(
        convbin::nav_file_difference(&written, &stored(reference)),
        None,
        "{name}"
    );
}

fn assert_sbas_log(folder: &Temp) {
    let written = folder.text("ubx_20080526.sbs");
    let c = convbin::stored_text("ubx_20080526.sbs");
    assert_eq!(convbin::log_difference(&written, &c), None);
}

/// The files of version 3.04 are those of the runs u1 and u5.
fn assert_files_304(folder: &Temp) {
    assert_obs(folder, "ubx_20080526_304.obs");
    assert_nav(folder, "ubx_20080526.nav", "ubx_20080526_304.nav");
    assert_sbas_log(folder);
}

/// The name and the count of each row.
fn counts(made: &Made) -> Vec<(&str, Count)> {
    made.rows
        .iter()
        .map(|row| (row.name.as_str(), row.count))
        .collect()
}

/// The first and the last time of the status lines of the runs u1, u5 and u6.
const SPAN: &str = "2008-05-26, 05:59:25 to 06:03:26 GPST";

fn span_text(made: &Made) -> String {
    let (first, last) = made.span.expect("a span");
    text::span(first, last)
}

/// Version 3.04. The counts are those of the status lines of the runs u1
/// (`O=242 N=22`) and u5 (`S=482`).
#[test]
fn version_304_equals_the_stored_files() {
    let (folder, plan) = with_log("version-304", Choices::default());
    let made = made(&plan);
    assert_files_304(&folder);
    assert_eq!(
        counts(&made),
        [
            ("ubx_20080526.obs", Count::Records(242)),
            ("ubx_20080526.nav", Count::Records(22)),
            ("ubx_20080526.sbs", Count::Records(482)),
        ]
    );
    assert_eq!(span_text(&made), SPAN);
    assert_eq!((made.time_marks, made.left.len()), (0, 0));
    assert_eq!(
        folder.names(),
        [
            "ubx_20080526.nav",
            "ubx_20080526.obs",
            "ubx_20080526.sbs",
            LOG
        ]
    );
}

/// Version 2.11. The counts are those of the status line of the run u6
/// (`O=242 N=18 H=4 S=482`).
#[test]
fn version_211_equals_the_stored_files() {
    let (folder, plan) = with_log("version-211", version(Version::V211));
    let made = made(&plan);
    assert_obs(&folder, "ubx_20080526_211.obs");
    assert_nav(&folder, "ubx_20080526.nav", "ubx_20080526_211.nav");
    assert_nav(&folder, "ubx_20080526.hnav", "ubx_20080526_211.hnav");
    assert_sbas_log(&folder);
    assert_eq!(
        counts(&made),
        [
            ("ubx_20080526.obs", Count::Records(242)),
            ("ubx_20080526.nav", Count::Records(18)),
            ("ubx_20080526.gnav", Count::NoData),
            ("ubx_20080526.hnav", Count::Records(4)),
            ("ubx_20080526.qnav", Count::NoData),
            ("ubx_20080526.lnav", Count::NoData),
            ("ubx_20080526.cnav", Count::NoData),
            ("ubx_20080526.inav", Count::NoData),
            ("ubx_20080526.sbs", Count::Records(482)),
        ]
    );
    assert_eq!(span_text(&made), SPAN);
    assert_eq!(
        folder.names(),
        [
            "ubx_20080526.hnav",
            "ubx_20080526.nav",
            "ubx_20080526.obs",
            "ubx_20080526.sbs",
            LOG
        ]
    );
}

/// The observation types of the header of a written file.
fn types(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.contains("OBS TYPES") || line.contains("TYPES OF OBSERV"))
        .flat_map(|line| line[..convbin::LABEL_AT].split_whitespace())
        .collect()
}

/// The options of each of the 8 choices, and no signal strength type in the header
/// when it is off.
#[test]
fn options_follow_the_choices() {
    for chosen in [Version::V304, Version::V211] {
        for strength in [true, false] {
            for doppler in [true, false] {
                let options = options(Choices {
                    version: chosen,
                    strength,
                    doppler,
                });
                let mut expected = ConvertOptions::default();
                expected.version = if chosen == Version::V304 { 304 } else { 211 };
                expected.kinds = ObsKinds::new(true, true, doppler, strength);
                expected.ionosphere = true;
                expected.program = concat!("rtklib2 ", env!("CARGO_PKG_VERSION")).to_owned();
                let form: String = options
                    .date
                    .trim_end()
                    .chars()
                    .map(|c| if c.is_ascii_digit() { '0' } else { c })
                    .collect();
                assert_eq!(form, "00000000 000000 UTC");
                expected.date = options.date.clone();
                assert_eq!(options, expected);
            }
        }
        for strength in [true, false] {
            let choices = Choices {
                strength,
                ..version(chosen)
            };
            let (folder, plan) = with_log("options", choices);
            made(&plan);
            let header = folder.text("ubx_20080526.obs");
            let header = header.split("END OF HEADER").next().expect("a header");
            // A system letter is one character; a type has two or three.
            let has = types(header)
                .iter()
                .any(|kind| kind.len() > 1 && kind.starts_with('S'));
            assert_eq!(has, strength, "{chosen:?}");
        }
    }
}

/// The folder of the tests of a run that does not end well: the log and old files at
/// the three names.
fn with_old_files(name: &str) -> (Temp, Plan) {
    let folder = Temp::new(name);
    let path = folder.put(LOG, log_bytes());
    for extension in ["obs", "nav", "sbs"] {
        folder.put(&format!("ubx_20080526.{extension}"), OLD);
    }
    (folder, planned(&path, Choices::default()))
}

fn assert_old_files(folder: &Temp, names: &[String]) {
    assert_eq!(folder.names(), names);
    for extension in ["obs", "nav", "sbs"] {
        assert_eq!(folder.text(&format!("ubx_20080526.{extension}")), OLD);
    }
}

/// A run that ends well replaces the old files.
#[test]
fn a_done_run_replaces_the_old_files() {
    let (folder, plan) = with_old_files("done");
    assert_eq!(plan.replaced(), 3);
    let names = folder.names();
    let made = made(&plan);
    assert_files_304(&folder);
    assert_eq!(made.rows.len(), 3);
    assert_eq!(folder.names(), names);
}

/// A cancel at each place of the run leaves the folder as it was.
#[test]
fn a_cancelled_run_changes_nothing() {
    let len = log_bytes().len() as u64;
    let (folder, plan) = with_old_files("cancel");
    let names = folder.names();

    let progress = Progress::default();
    progress.cancel();
    assert_eq!(run(&plan, &progress), Err(Failure::Cancelled));
    assert_old_files(&folder, &names);

    // In the scan, in the approximate position, in the writing and after its last
    // bytes, where only the look before the rename can see it.
    let places: [(usize, u64); 4] = [(0, 1), (1, 1), (2, 1), (2, len)];
    for (pass, after) in places {
        let progress = Rc::new(Progress::default());
        let cancel = Rc::clone(&progress);
        let seen = Rc::new(Cell::new(false));
        let reached = Rc::clone(&seen);
        let hook: Hook = Rc::new(move |now, at| {
            if now == pass && at >= after {
                cancel.cancel();
                reached.set(true);
            }
            Ok(())
        });
        let result = run_hooked(&plan, &progress, hook);
        assert!(seen.get(), "the run did not get to {pass} {after}");
        assert_eq!(result, Err(Failure::Cancelled), "{pass} {after}");
        assert_old_files(&folder, &names);
    }
}

/// An error of the reader in each pass, also as a panic.
#[test]
fn a_failed_read_changes_nothing() {
    let (folder, plan) = with_old_files("read");
    let names = folder.names();
    for pass in 0..3 {
        let hook: Hook = Rc::new(move |now, _| {
            if now == pass {
                Err(ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        });
        let result = run_hooked(&plan, &Progress::default(), hook);
        assert_eq!(
            message(result),
            "The recording cannot be read: no permission. No file was changed.",
            "{pass}"
        );
        assert_old_files(&folder, &names);
    }
    for pass in [0, 2] {
        let hook: Hook = Rc::new(move |now, _| {
            assert!(now != pass, "made-up panic");
            Ok(())
        });
        let progress = Progress::default();
        let run = std::panic::AssertUnwindSafe(|| run_hooked(&plan, &progress, hook));
        assert!(std::panic::catch_unwind(run).is_err(), "{pass}");
        assert_old_files(&folder, &names);
    }
}

/// A name so long that some part names are over the 255 bytes that file systems
/// allow, so the files cannot be made.
#[test]
fn a_part_name_that_is_too_long_leaves_no_file() {
    let folder = Temp::new("long");
    // `<stem>.obs.part-<id>` has 255 bytes, `<stem>.gnav.part-<id>` one more.
    let digits = std::process::id().to_string().len();
    let stem = "a".repeat(255 - ".obs.part-".len() - digits);
    let path = folder.put(&format!("{stem}.ubx"), log_bytes());
    let plan = planned(&path, version(Version::V211));
    let text = message(run(&plan, &Progress::default()));
    assert!(text.ends_with("No file was changed."), "{text}");
    assert_eq!(folder.names(), [format!("{stem}.ubx")]);
}

/// The guard alone removes each part file that is there.
#[test]
fn the_guard_removes_its_files() {
    let folder = Temp::new("guard");
    let mut paths: [String; 9] = Default::default();
    for (path, name) in paths.iter_mut().zip(["a", "b", "c"]) {
        folder.file(name).to_str().expect("text").clone_into(path);
    }
    folder.put("a", OLD);
    folder.put("c", OLD);
    folder.put("other", OLD);
    drop(Parts { paths });
    assert_eq!(folder.names(), ["other"]);
}

/// A file of a final name that is made after the plan stays.
#[test]
fn a_file_that_appears_meanwhile_stays() {
    let (folder, plan) = with_log("appeared", Choices::default());
    folder.put("ubx_20080526.sbs", OLD);
    assert_eq!(
        message(run(&plan, &Progress::default())),
        "ubx_20080526.sbs appeared meanwhile. No file was changed."
    );
    assert_eq!(folder.text("ubx_20080526.sbs"), OLD);
    assert_eq!(folder.names(), ["ubx_20080526.sbs", LOG]);
}

/// A folder has the second final name.
#[test]
fn a_failed_rename_names_what_is_new_already() {
    let folder = Temp::new("rename");
    let path = folder.put(LOG, log_bytes());
    fs::create_dir(folder.file("ubx_20080526.nav")).expect("folder");
    let plan = planned(&path, Choices::default());
    let text = message(run(&plan, &Progress::default()));
    let start = "ubx_20080526.nav cannot be put in place: ";
    assert!(text.starts_with(start), "{text}");
    assert!(text.ends_with(". Already new: ubx_20080526.obs."), "{text}");
    assert_obs(&folder, "ubx_20080526_304.obs");
    assert_eq!(
        folder.names(),
        ["ubx_20080526.nav", "ubx_20080526.obs", LOG]
    );
}

/// The recording grows after the run has taken its size. The bytes that come are
/// the log again, so a run that read them would give other counts.
#[test]
fn a_recording_that_grows_gives_the_files_of_its_size_at_the_start() {
    let (folder, plan) = with_log("grows", Choices::default());
    let path = folder.file(LOG);
    let grown = Cell::new(false);
    let result = run_with(&plan, &Progress::default(), &|source| {
        if !grown.replace(true) {
            let mut bytes = fs::read(&path)?;
            bytes.extend(log_bytes());
            fs::write(&path, bytes)?;
        }
        Ok(Box::new(File::open(source)?))
    });
    result.expect("files");
    assert!(grown.get());
    assert_files_304(&folder);
}

/// The names beside recordings of several forms; the recording keeps its bytes.
#[test]
fn no_file_gets_the_name_of_the_recording() {
    for (recording, observation) in [
        ("a.b.ubx", "a.b.obs"),
        ("log", "log.obs"),
        ("log.OBS", "log.obs_"),
        ("log.obs", "log.obs_"),
    ] {
        let folder = Temp::new("names");
        let path = folder.put(recording, log_bytes());
        let plan = planned(&path, Choices::default());
        let first = plan.files().next().expect("a file");
        assert_eq!((first.1, first.2), (observation, false), "{recording}");
        let made = made(&plan);
        assert_eq!(counts(&made)[0], (observation, Count::Records(242)));
        assert_eq!(fs::read(&path).expect("recording"), log_bytes());
    }
}

/// `*` is a character of a file name on these systems only. The names are those of
/// the library.
#[cfg(unix)]
#[test]
fn a_star_in_the_name() {
    let folder = Temp::new("star");
    let path = folder.put("a*b.ubx", log_bytes());
    let plan = planned(&path, Choices::default());
    let names: Vec<_> = plan.files().map(|(_, name, _)| name.to_owned()).collect();
    let library: Vec<_> = default_names("a*b.ubx", 304)
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(names, library);
    made(&plan);
    assert_eq!(folder.names(), ["a*b.ubx", "a0b.nav", "a0b.obs", "a0b.sbs"]);
}

/// The frames of the log without its measurements (class 0x02, id 0x10).
fn without_measurements(log: &[u8]) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut at = 0;
    while at + 8 <= log.len() {
        if log[at..at + 2] != [0xb5, 0x62] {
            at += 1;
            continue;
        }
        let length = usize::from(u16::from_le_bytes([log[at + 4], log[at + 5]]));
        let end = (at + 8 + length).min(log.len());
        if log[at + 2..at + 4] != [0x02, 0x10] {
            kept.extend_from_slice(&log[at..end]);
        }
        at = end;
    }
    kept
}

/// A made-up recording with no measurement makes no file.
#[test]
fn no_measurement_no_file() {
    let folder = Temp::new("navigation-only");
    let bytes = without_measurements(&log_bytes());
    assert!(!bytes.is_empty());
    let plan = planned(&folder.put(LOG, bytes), Choices::default());
    assert_eq!(
        message(run(&plan, &Progress::default())),
        text::NO_MEASUREMENTS
    );
    assert_eq!(folder.names(), [LOG]);
}

/// An old file whose new run has no record stays, and its row says so.
#[test]
fn an_old_file_with_no_new_data_stays() {
    let folder = Temp::new("old-stays");
    let path = folder.put(LOG, log_bytes());
    folder.put("ubx_20080526.gnav", OLD);
    let plan = planned(&path, version(Version::V211));
    let made = made(&plan);
    assert_eq!(counts(&made)[2], ("ubx_20080526.gnav", Count::OldStays));
    assert_eq!(folder.text("ubx_20080526.gnav"), OLD);
}

/// The progress at each read rises and ends at three times the size.
#[test]
fn progress_rises_to_three_times_the_size() {
    let len = log_bytes().len() as u64;
    let (_folder, plan) = with_log("progress", Choices::default());
    let progress = Rc::new(Progress::default());
    let watched = Rc::clone(&progress);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let notes = Rc::clone(&seen);
    let hook: Hook = Rc::new(move |pass, _| {
        notes.borrow_mut().push((pass as u64, watched.done()));
        Ok(())
    });
    run_hooked(&plan, &progress, hook).expect("files");
    let seen = seen.borrow();
    assert!(seen.windows(2).all(|pair| pair[0].1 <= pair[1].1));
    assert!(seen.iter().all(|&(_, done)| done < 3 * len));
    // The note is taken before the read is counted, so the first read of a pass shows
    // the end of the passes before it, or less.
    for pass in 1..3 {
        let last = seen.iter().rev().find(|note| note.0 == pass);
        assert!(last.expect("a pass").1 >= pass * len, "{pass}");
    }
    assert_eq!((progress.done(), progress.total()), (3 * len, 3 * len));
}

/// No text of a failure and no header line holds a folder.
#[test]
fn no_folder_in_a_text() {
    const SECRET: &str = "secret_folder";
    let folder = Temp::new("folder");
    let inside = folder.file(SECRET);
    fs::create_dir(&inside).expect("folder");
    let path = inside.join(LOG);
    let mut texts = Vec::new();

    fs::write(&path, log_bytes()).expect("log");
    let plan = planned(&path, Choices::default());
    made(&plan);
    for name in ["ubx_20080526.obs", "ubx_20080526.nav"] {
        let written = fs::read_to_string(inside.join(name)).expect("file");
        assert!(written.contains(&format!("log: {LOG} ")), "{name}");
        assert!(!written.contains(SECRET), "{name}");
    }
    // The files of that run appeared meanwhile for the old plan.
    texts.push(message(run(&plan, &Progress::default())));
    let hook: Hook = Rc::new(|_, _| Err(io::Error::other(SECRET)));
    let again = planned(&path, Choices::default());
    texts.push(message(run_hooked(&again, &Progress::default(), hook)));
    fs::remove_file(inside.join("ubx_20080526.nav")).expect("file");
    fs::create_dir(inside.join("ubx_20080526.nav")).expect("folder");
    let folder_at_name = planned(&path, Choices::default());
    texts.push(message(run(&folder_at_name, &Progress::default())));
    fs::write(&path, without_measurements(&log_bytes())).expect("log");
    texts.push(message(run(&again, &Progress::default())));
    fs::remove_file(&path).expect("log");
    texts.push(message(run(&again, &Progress::default())));

    // The failures that a test cannot cause, made by hand.
    let secret = || io::Error::other(SECRET);
    let file = inside.join("x").to_str().expect("text").to_owned();
    let mut slots = [""; 9];
    (slots[0], slots[1]) = (&file, &file);
    let clash = RinexFileSet::create(&[], &slots).expect_err("one file twice");
    let open = [
        OutputFailure::Identity {
            path: inside.clone(),
            error: secret(),
        },
        OutputFailure::Open {
            output: 0,
            error: secret(),
        },
        clash.failure,
    ];
    let names = plan.names.clone();
    for failed in &open {
        let Failure::Message(text) = failure(Cause::Open(failed), None, &names) else {
            panic!("no message");
        };
        texts.push(text);
    }
    let write = [
        RinexFilesError::Convert(Error::Io(secret())),
        RinexFilesError::Flush {
            file: 0,
            error: secret(),
        },
    ];
    for failed in &write {
        let Failure::Message(text) = failure(Cause::Write(failed), None, &names) else {
            panic!("no message");
        };
        texts.push(text);
    }
    assert_eq!(texts.len(), 10);
    for text in texts {
        assert!(!text.contains(SECRET), "{text}");
    }
}

/// The end of the program does not wait for a held reader, and the part files go
/// when it goes on.
#[test]
fn stop_returns_and_the_part_files_go() {
    let (folder, plan) = with_log("stop", Choices::default());
    let (reading, held) = channel::<()>();
    let (go, wait) = channel::<()>();
    let mut job = Job::start(
        "test",
        move |progress| {
            let first = Cell::new(true);
            let hook: Hook = Rc::new(move |_, _| {
                if first.replace(false) {
                    reading.send(()).expect("the test waits");
                    wait.recv().expect("the test says go");
                }
                Ok(())
            });
            run_hooked(&plan, progress, hook)
        },
        || {},
    );
    held.recv().expect("the reader is held");
    assert!(!job.stop(Duration::from_millis(50)));
    assert!(folder.names().iter().any(|name| name.contains(".part-")));
    go.send(()).expect("the reader waits");
    assert!(job.stop(Duration::from_secs(60)));
    assert_eq!(folder.names(), [LOG]);
}

/// The text for each kind of error, in reading and in writing.
#[test]
fn the_texts_tell_reading_from_writing() {
    let names: [String; 9] = Default::default();
    let note = Note::ReadFailed("no permission".to_owned());
    for (kind, words) in [
        (ErrorKind::StorageFull, "the disk is full"),
        (ErrorKind::QuotaExceeded, "the disk is full"),
        (ErrorKind::PermissionDenied, "no permission"),
        (ErrorKind::ReadOnlyFilesystem, "the disk is read-only"),
        (ErrorKind::NotFound, "it is not there any more"),
        (ErrorKind::Other, "unknown error"),
    ] {
        let error = RinexFilesError::Convert(Error::Io(kind.into()));
        let expected = format!("The files cannot be written: {words}. No file was changed.");
        assert_eq!(
            failure(Cause::Write(&error), None, &names),
            Failure::Message(expected)
        );
        assert_eq!(
            failure(Cause::Write(&error), Some(&note), &names),
            Failure::Message(
                "The recording cannot be read: no permission. No file was changed.".to_owned()
            )
        );
        assert_eq!(
            failure(Cause::Write(&error), Some(&Note::Cancelled), &names),
            Failure::Cancelled
        );
    }
    let full = io::Error::from(ErrorKind::StorageFull);
    let text = text::unwritable(&super::words(&full));
    assert!(text.contains("the disk is full") && !text.contains("read"));
    // A number with no kind on any system, so the text gives the number.
    assert_eq!(
        super::words(&io::Error::from_raw_os_error(9999)),
        "system error 9999"
    );
}

/// A relative path gives a plan with absolute paths.
#[test]
fn the_paths_of_a_plan_are_absolute() {
    let plan = planned(Path::new("no_such_folder/log.ubx"), Choices::default());
    assert!(Path::new(&plan.input).is_absolute());
    let finals: Vec<_> = plan.finals.iter().filter(|path| !path.is_empty()).collect();
    assert_eq!(finals.len(), 3);
    assert!(finals.iter().all(|path| Path::new(path).is_absolute()));
}

/// A file that has a part name is not ours.
#[test]
fn a_file_with_a_part_name_stays() {
    let (folder, plan) = with_log("part-name", Choices::default());
    let id = std::process::id();
    let mine = format!("ubx_20080526.obs.part-{id}");
    folder.put(&mine, OLD);
    let second = folder.file(&format!("{mine}-2"));
    let seen = Rc::new(Cell::new(false));
    let used = Rc::clone(&seen);
    let hook: Hook = Rc::new(move |_, _| {
        used.set(used.get() || second.exists());
        Ok(())
    });
    run_hooked(&plan, &Progress::default(), hook).expect("files");
    assert!(seen.get(), "the second part name was not used");
    assert_eq!(folder.text(&mine), OLD);
    assert!(!folder.names().contains(&format!("{mine}-2")));
    assert_files_304(&folder);
}

/// Runs the plan of `recording` and checks that its bytes are those of the log after it.
/// Gives the names of the files that the run made.
#[cfg(unix)]
fn run_keeps(recording: &Path) -> Vec<String> {
    let made = made(&planned(recording, Choices::default()));
    assert_eq!(fs::read(recording).expect("recording"), log_bytes());
    counts(&made)
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

/// A link `name` in `folder` to `target`.
#[cfg(unix)]
fn link(folder: &Temp, target: &str, name: &str) -> PathBuf {
    let path = folder.file(name);
    std::os::unix::fs::symlink(target, &path).expect("link");
    path
}

#[cfg(unix)]
#[test]
fn a_recording_behind_a_link_to_an_output_name_is_kept() {
    for (taken, names) in [
        ("x.obs", ["x.obs_", "x.nav", "x.sbs"]),
        ("x.nav", ["x.obs", "x.nav_", "x.sbs"]),
    ] {
        let folder = Temp::new("behind-link");
        folder.put(taken, log_bytes());
        let recording = link(&folder, taken, "x.ubx");
        assert_eq!(run_keeps(&recording), names, "{taken}");
    }
}

/// The name with `_` is a link to another output, so it is no free name either.
#[cfg(unix)]
#[test]
fn a_name_with_a_mark_that_is_another_output_gets_one_more() {
    let folder = Temp::new("mark-clash");
    folder.put("x.obs", log_bytes());
    let recording = link(&folder, "x.obs", "x.ubx");
    link(&folder, "x.nav", "x.obs_");
    assert_eq!(run_keeps(&recording)[0], "x.obs__");
}

#[cfg(unix)]
#[test]
fn a_hard_link_of_the_recording_with_an_output_name_is_kept() {
    let folder = Temp::new("hard-link");
    let recording = folder.put("x.ubx", log_bytes());
    fs::hard_link(&recording, folder.file("x.obs")).expect("hard link");
    assert_eq!(run_keeps(&recording)[0], "x.obs_");
    assert_eq!(fs::read(folder.file("x.obs")).expect("link"), log_bytes());
}

/// A link in one folder to a file of another: the files are made beside the link.
#[cfg(unix)]
#[test]
fn a_link_from_another_folder_keeps_the_recording() {
    let folder = Temp::new("other-folder");
    fs::create_dir(folder.file("this")).expect("folder");
    fs::create_dir(folder.file("other")).expect("folder");
    folder.put("this/x.obs", log_bytes());
    let recording = link(&folder, "../this/x.obs", "other/x.ubx");
    assert_eq!(run_keeps(&recording), ["x.obs", "x.nav", "x.sbs"]);
    assert_eq!(
        fs::read(folder.file("this/x.obs")).expect("file"),
        log_bytes()
    );
}

/// The folder is reached by a link, and the recording is a link to an output name.
#[cfg(unix)]
#[test]
fn a_recording_in_a_linked_folder_is_kept() {
    let folder = Temp::new("linked-folder");
    fs::create_dir(folder.file("this")).expect("folder");
    folder.put("this/x.obs", log_bytes());
    link(&folder, "x.obs", "this/x.ubx");
    link(&folder, "this", "other");
    assert_eq!(run_keeps(&folder.file("other/x.ubx"))[0], "x.obs_");
}

/// An output name becomes the recording after the plan: nothing is renamed.
#[cfg(unix)]
#[test]
fn an_output_name_that_becomes_the_recording_stops_every_rename() {
    let folder = Temp::new("becomes");
    let recording = folder.put("x.ubx", log_bytes());
    let plan = planned(&recording, Choices::default());
    let target = folder.file("x.obs");
    let from = recording.clone();
    let hook: Hook = Rc::new(move |_, _| {
        if !target.exists() {
            fs::rename(&from, &target)?;
            std::os::unix::fs::symlink(&target, &from)?;
        }
        Ok(())
    });
    let text = message(run_hooked(&plan, &Progress::default(), hook));
    assert_eq!(
        text,
        "The recording was in the way of x.obs. No file was changed, and the recording \
         is kept."
    );
    assert_eq!(fs::read(&recording).expect("recording"), log_bytes());
    assert_eq!(folder.names(), ["x.obs", "x.ubx"]);
}

/// A part file that cannot be written through to the disk is a failed write.
#[cfg(unix)]
#[test]
fn a_part_file_that_cannot_be_synced_leaves_the_old_files() {
    let (folder, plan) = with_old_files("sync");
    let names = folder.names();
    let part = folder.file(&format!("ubx_20080526.obs.part-{}", std::process::id()));
    let hook: Hook = Rc::new(move |pass, _| {
        if pass == 2 && part.exists() {
            fs::remove_file(&part)?;
        }
        Ok(())
    });
    assert_eq!(
        message(run_hooked(&plan, &Progress::default(), hook)),
        "ubx_20080526.obs cannot be written: it is not there any more. No file was changed."
    );
    assert_old_files(&folder, &names);
}

/// The last part file cannot be written through, so the files before it are not put in
/// place: every part is on the disk before the first rename.
#[cfg(unix)]
#[test]
fn no_file_is_put_in_place_before_the_last_part_is_synced() {
    let (folder, plan) = with_old_files("sync-last");
    let names = folder.names();
    let part = folder.file(&format!("ubx_20080526.sbs.part-{}", std::process::id()));
    let hook: Hook = Rc::new(move |pass, _| {
        if pass == 2 && part.exists() {
            fs::remove_file(&part)?;
        }
        Ok(())
    });
    assert_eq!(
        message(run_hooked(&plan, &Progress::default(), hook)),
        "ubx_20080526.sbs cannot be written: it is not there any more. No file was changed."
    );
    assert_old_files(&folder, &names);
}

/// Runs the plan and calls `act` once, at the first read of the opening `pass`.
#[cfg(unix)]
fn run_acting(
    plan: &Plan,
    pass: usize,
    act: impl Fn() -> io::Result<()> + 'static,
) -> Result<Made, Failure> {
    let done = Cell::new(false);
    let hook: Hook = Rc::new(move |now, _| {
        if now == pass && !done.replace(true) {
            act()?;
        }
        Ok(())
    });
    run_hooked(plan, &Progress::default(), hook)
}

/// The recording gets the name of an old output while the files are written, and no
/// link is left at its path.
#[cfg(unix)]
#[test]
fn a_recording_moved_onto_an_old_output_is_kept() {
    let (folder, plan) = with_old_files("moved-onto");
    let (from, to) = (folder.file(LOG), folder.file("ubx_20080526.obs"));
    let target = to.clone();
    let result = run_acting(&plan, 2, move || fs::rename(&from, &target));
    assert_eq!(message(result), text::MOVED);
    assert_eq!(fs::read(&to).expect("recording"), log_bytes());
    assert_eq!(folder.text("ubx_20080526.nav"), OLD);
    assert_eq!(folder.text("ubx_20080526.sbs"), OLD);
    assert_eq!(
        folder.names(),
        ["ubx_20080526.nav", "ubx_20080526.obs", "ubx_20080526.sbs"]
    );
}

#[cfg(unix)]
#[test]
fn a_recording_moved_to_another_folder_stops_every_rename() {
    let (folder, plan) = with_old_files("moved-away");
    let away = Temp::new("moved-away-to");
    let (from, to) = (folder.file(LOG), away.file(LOG));
    let target = to.clone();
    let result = run_acting(&plan, 2, move || fs::rename(&from, &target));
    assert_eq!(message(result), text::MOVED);
    assert_eq!(fs::read(&to).expect("recording"), log_bytes());
    for extension in ["obs", "nav", "sbs"] {
        assert_eq!(folder.text(&format!("ubx_20080526.{extension}")), OLD);
    }
    assert_eq!(folder.names().len(), 3, "{:?}", folder.names());
}

/// An old output that was there at the plan becomes the recording, which a link keeps
/// at its path: only the look at the file itself sees it.
#[cfg(unix)]
#[test]
fn an_old_output_that_becomes_the_recording_stops_every_rename() {
    let (folder, plan) = with_old_files("old-becomes");
    let (path, to) = (folder.file(LOG), folder.file("ubx_20080526.obs"));
    let (from, target) = (path.clone(), to.clone());
    let result = run_acting(&plan, 0, move || {
        fs::rename(&from, &target)?;
        std::os::unix::fs::symlink(&target, &from)
    });
    assert_eq!(message(result), text::in_the_way("ubx_20080526.obs"));
    assert_eq!(fs::read(&path).expect("recording"), log_bytes());
    assert_eq!(folder.text("ubx_20080526.nav"), OLD);
    assert_eq!(folder.names().len(), 4, "{:?}", folder.names());
}
