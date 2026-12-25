//! The files that are open: solution files, KML files and recordings of a u-blox
//! receiver. The ones that wait, the one that is read in a thread of its own, the open
//! ones and those that were not read stand in the order in which they were added. It has
//! no drawing code. A path lives only here and in the thread that reads the file: it goes
//! into no name, text or log. The files can come from the "open file" dialog of the
//! system.

use std::future::Future;
use std::io::{self, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use eframe::egui;
use rtklib2_formats::ubx::FrameReader;

use crate::compare;
use crate::cursor::FileEpochs;
use crate::job::{Job, Polled, Progress};
use crate::kml;
use crate::kmz::{self, Unpacked};
use crate::layers::kind_name;
use crate::map::shapes::{self, Prepared};
use crate::series::{self, Others, Series};
use crate::solution_file::{
    self, BadLines, Counting, Failure, Heights, Limits, POINTS_MAX, Places, SolutionFile, Values,
    message, unreadable,
};
use crate::track::{Points, SolutionKind, Track, TrackOrigin, TrackPoint};

#[cfg(test)]
pub(crate) mod tests;

/// Said of a file whose reading ended without a result.
const FAILED_TEXT: &str = "The file was not read: an error in the program.";

/// The first bytes of a file that are searched for a message of a receiver.
const RECORDING_HEAD_BYTES: usize = 64 * 1024;

/// Said of a file that is named like a recording, holds no message and is no other
/// file that the program reads.
const NO_FRAME_TEXT: &str = "No UBX message in the first 64 kB of this file.";

/// The ending of the name of a recording, and those of the names of KML files.
const RECORDING_ENDINGS: [&str; 1] = ["ubx"];
const KML_ENDINGS: [&str; 2] = ["kml", "kmz"];

/// The title of the dialog.
const DIALOG_TITLE: &str = "Open files";

/// Said on Linux when the dialog gave no file: a dialog that cannot start gives the same
/// as one that the user closed.
pub(crate) const NO_DIALOG_TEXT: &str = "No file chosen. If no window opened, install \
    xdg-desktop-portal with a backend for your desktop, or zenity, or start the program \
    with the file name.";

/// The time to the next frame while a file is read, for the progress bar.
pub(crate) const REPAINT_PERIOD: Duration = Duration::from_millis(100);

/// One solution file that was read.
pub(crate) struct OpenFile {
    number: u64,
    name: String,
    file: Arc<SolutionFile>,
    series: Arc<Series>,
    others: Others,
    kinds: String,
    /// The points on the map; `None` for a file whose points have no place.
    track: Option<Track>,
}

impl OpenFile {
    /// The number of the file, which no other file of the program ever gets.
    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    /// The name of the file without its folder, with ` (2)` and so on when an open file
    /// has the same one.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The points and values of the file.
    pub(crate) fn file(&self) -> &SolutionFile {
        &self.file
    }

    /// East, north and up of the points about their mean.
    pub(crate) fn series(&self) -> &Series {
        &self.series
    }

    /// What the heights of the points are measured from; `None` for a file with vectors
    /// from a base station.
    pub(crate) fn heights(&self) -> Option<Heights> {
        match self.file.places {
            Places::Earth { heights, .. } => Some(heights),
            Places::FromBase(_) => None,
        }
    }

    /// The file as a layer of epochs.
    pub(crate) fn epochs(&self) -> FileEpochs<'_> {
        FileEpochs {
            midnight: self.series.midnight,
            times: &self.series.times,
            step_s: self.file.step_s,
        }
    }

    /// [`OpenFile::series`], for a thread that works on it.
    pub(crate) fn shared_series(&self) -> Arc<Series> {
        Arc::clone(&self.series)
    }

    /// The values of the points beside their places, for the plots over time.
    pub(crate) fn others(&self) -> &Others {
        &self.others
    }

    /// The track of the file, for the map.
    pub(crate) fn track(&self) -> Option<&Track> {
        self.track.as_ref()
    }

    /// The share of each kind of solution, for example `fix 98 %, float 2 %`.
    pub(crate) fn kinds(&self) -> &str {
        &self.kinds
    }

    /// The points of `track` of a recording as a file, for the plots: it is in no list
    /// of files. A point without a time has no place in a plot and is left out. `None`
    /// without a point that has one.
    pub(crate) fn of_track(number: u64, name: String, track: &Track) -> Option<OpenFile> {
        let all = track.weak_points().upgrade()?;
        let mut points = if all.points().all(|point| point.time().is_some()) {
            all
        } else {
            let mut timed = Points::default();
            all.points()
                .filter(|point| point.time().is_some())
                .for_each(|point| timed.push(*point));
            Arc::new(timed)
        };
        let ecef: Vec<[f64; 3]> = points.points().map(TrackPoint::ecef).collect();
        let spread_m = compare::horizontal_95(&ecef);
        let times = points.points().filter_map(TrackPoint::time);
        let step_s = solution_file::median_step(times);
        // A copy of points that stay shares their blocks.
        Arc::make_mut(&mut points).set_step(step_s);
        let values = vec![Values::NONE; points.len()];
        let places = Places::Earth {
            points,
            heights: Heights::Ellipsoid,
        };
        let series = Series::of(&places)?;
        let others = series::others(&values);
        let kinds = shares(places.kind_counts());
        Some(OpenFile {
            number,
            kinds,
            file: Arc::new(SolutionFile {
                name: name.clone(),
                places,
                values,
                base: None,
                step_s,
                spread_m,
                bad: BadLines::default(),
                note: None,
            }),
            name,
            series: Arc::new(series),
            others,
            track: None,
        })
    }

    pub(crate) fn rename(&mut self, name: String) {
        self.name = name;
    }
}

/// One KML file that was read. No `Debug`: it holds names of the file.
pub(crate) struct OpenKml {
    number: u64,
    name: String,
    prepared: Prepared,
    /// The tracks with times: those of the first tracks of `prepared`.
    tracks: Vec<Track>,
}

impl OpenKml {
    /// The number of the file, which no other file of the program ever gets.
    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    /// The name of the file, as [`OpenFile::name`].
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The tracks with times, in the order of the file.
    pub(crate) fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// The shapes and notes of the file.
    pub(crate) fn prepared(&self) -> &Prepared {
        &self.prepared
    }
}

/// One file of the list, as the list shows it.
pub(crate) enum Row<'a> {
    Waiting {
        number: u64,
        name: &'a str,
    },
    /// `done` of `total` bytes are read; `total` is 0 while it is not known.
    Reading {
        number: u64,
        name: &'a str,
        done: u64,
        total: u64,
    },
    Open(&'a OpenFile),
    Kml(&'a OpenKml),
    Failed {
        number: u64,
        name: &'a str,
        text: &'a str,
    },
}

/// What a file holds.
pub(crate) enum Content {
    Solution(Box<(SolutionFile, Series, Others)>),
    Kml(Prepared),
    /// A recording of a u-blox receiver: it is not read further here. It goes to the
    /// list of receivers.
    Recording,
}

/// The tracks with times of the KML file `number`.
fn tracks_of(number: u64, prepared: &Prepared) -> Vec<Track> {
    let timed = prepared.tracks.iter().filter_map(|one| one.timed.as_ref());
    let tracks = (0..).zip(timed).map(|(part, points)| {
        let origin = TrackOrigin::Part { file: number, part };
        Track::of_points(origin, Arc::clone(points))
    });
    tracks.collect()
}

/// What the thread that reads a file gives.
type Loaded = Result<Content, Failure>;

/// The answer of the dialog: the chosen paths, or `None`.
pub(crate) type Answer = Pin<Box<dyn Future<Output = Option<Vec<PathBuf>>> + Send>>;

/// Draws the next frame of the program when a future can go on.
struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

/// Reads one file.
type Reader = Arc<dyn Fn(&Path, Limits, &Progress) -> Loaded + Send + Sync>;

// No `Debug`: a state can hold a path.
enum State {
    Waiting(PathBuf),
    Reading(Job<Loaded>, PathBuf),
    Open(OpenFile),
    Kml(OpenKml),
    /// A recording: its entry leaves this list in the same poll.
    Recording,
    Failed(String),
}

struct Entry {
    number: u64,
    name: String,
    state: State,
}

/// The list of files.
pub(crate) struct Files {
    entries: Vec<Entry>,
    /// The number of the next file.
    next: u64,
    reader: Reader,
    /// The dialog that is open.
    dialog: Option<Answer>,
    /// The last dialog gave no file, on Linux.
    nothing_chosen: bool,
    /// The most points of all open files together.
    points_max: usize,
    /// What the names of the files that were added last say.
    added: Added,
    /// The recordings that the list of receivers has not taken.
    recordings: Vec<PathBuf>,
}

impl Default for Files {
    fn default() -> Files {
        Files {
            entries: Vec::new(),
            next: 0,
            reader: Arc::new(read_file),
            dialog: None,
            nothing_chosen: false,
            points_max: POINTS_MAX,
            added: Added::Other,
            recordings: Vec::new(),
        }
    }
}

impl Files {
    /// Puts the files at `paths` at the end of the list. They are read one at a time, in
    /// [`Files::poll`].
    pub(crate) fn add(&mut self, paths: Vec<PathBuf>) {
        self.added = Added::by_names(&paths);
        self.nothing_chosen = false;
        for path in paths {
            let name = self.free_name(solution_file::file_name(&path));
            self.entries.push(Entry {
                number: self.next,
                name,
                state: State::Waiting(path),
            });
            self.next += 1;
        }
    }

    /// Opens the dialog of the system over the window `parent`; the files that the user
    /// chooses join the list in [`Files::poll`]. Call it on the main thread. While a
    /// dialog is open it does nothing. There is no filter of endings: the content of a
    /// file says what it is.
    pub(crate) fn ask(&mut self, parent: &eframe::Frame) {
        if self.asking() {
            return;
        }
        let chosen = rfd::AsyncFileDialog::new()
            .set_title(DIALOG_TITLE)
            .set_parent(parent)
            .pick_files();
        self.wait_for(Box::pin(async move {
            let files = chosen.await?;
            Some(files.iter().map(|file| file.path().to_path_buf()).collect())
        }));
    }

    /// Takes the answer of a dialog in [`Files::poll`].
    pub(crate) fn wait_for(&mut self, answer: Answer) {
        self.nothing_chosen = false;
        self.dialog = Some(answer);
    }

    /// Whether a dialog is open: then no other one can be opened.
    pub(crate) fn asking(&self) -> bool {
        self.dialog.is_some()
    }

    /// [`NO_DIALOG_TEXT`] when it is to be said.
    pub(crate) fn note(&self) -> Option<&'static str> {
        self.nothing_chosen.then_some(NO_DIALOG_TEXT)
    }

    /// Takes the answer of the dialog when it is there, and says whether it gave files.
    /// `linux` says on which system the program runs.
    fn poll_dialog(&mut self, ctx: &egui::Context, linux: bool) -> bool {
        let Some(answer) = &mut self.dialog else {
            return false;
        };
        let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
        let Poll::Ready(chosen) = answer.as_mut().poll(&mut Context::from_waker(&waker)) else {
            return false;
        };
        self.dialog = None;
        match chosen.filter(|paths| !paths.is_empty()) {
            Some(paths) => {
                self.add(paths);
                true
            }
            None => {
                self.nothing_chosen = linux;
                false
            }
        }
    }

    /// `name`, or `name (2)` and so on when the list has it.
    fn free_name(&self, name: String) -> String {
        let used = |name: &str| self.entries.iter().any(|entry| entry.name == name);
        if !used(&name) {
            return name;
        }
        let mut count = 2_usize;
        loop {
            let numbered = format!("{name} ({count})");
            if !used(&numbered) {
                return numbered;
            }
            count += 1;
        }
    }

    /// Takes the answer of the dialog and the result of the file that was read, and
    /// starts the next one. It never waits. While a file is read, `ctx` draws again soon.
    /// True: the user chose files in the dialog.
    pub(crate) fn poll(&mut self, ctx: &egui::Context) -> bool {
        let chosen = self.poll_dialog(ctx, cfg!(target_os = "linux"));
        for entry in &mut self.entries {
            let State::Reading(job, path) = &mut entry.state else {
                continue;
            };
            let next = match job.poll() {
                Polled::Running => continue,
                Polled::Done(Ok(Content::Solution(read))) => {
                    let (file, series, others) = *read;
                    State::Open(OpenFile {
                        number: entry.number,
                        name: entry.name.clone(),
                        kinds: shares(file.places.kind_counts()),
                        track: match &file.places {
                            Places::Earth { points, .. } => Some(Track::of_points(
                                TrackOrigin::File(entry.number),
                                Arc::clone(points),
                            )),
                            Places::FromBase(_) => None,
                        },
                        file: Arc::new(file),
                        series: Arc::new(series),
                        others,
                    })
                }
                Polled::Done(Ok(Content::Kml(prepared))) => State::Kml(OpenKml {
                    number: entry.number,
                    name: entry.name.clone(),
                    tracks: tracks_of(entry.number, &prepared),
                    prepared,
                }),
                Polled::Done(Ok(Content::Recording)) => {
                    let absolute = std::path::absolute(&*path);
                    self.recordings
                        .push(absolute.unwrap_or_else(|_| path.clone()));
                    State::Recording
                }
                Polled::Done(Err(Failure::Message(text))) => State::Failed(text),
                // A cancelled job is dropped with its entry, so this comes from a fault.
                Polled::Done(Err(Failure::Cancelled)) | Polled::Failed => {
                    State::Failed(FAILED_TEXT.to_owned())
                }
            };
            entry.state = next;
        }
        self.entries
            .retain(|entry| !matches!(entry.state, State::Recording));
        self.start_next(ctx);
        if self.entries.iter().any(Entry::is_reading) {
            ctx.request_repaint_after(REPAINT_PERIOD);
        }
        chosen
    }

    /// Starts to read the first file that waits, when none is read.
    fn start_next(&mut self, ctx: &egui::Context) {
        if self.entries.iter().any(Entry::is_reading) {
            return;
        }
        let limits = Limits {
            points: self.points_max,
            open: self.points(),
        };
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| matches!(entry.state, State::Waiting(_)))
        else {
            return;
        };
        let State::Waiting(path) = &entry.state else {
            return;
        };
        let path = path.clone();
        let read = path.clone();
        let reader = Arc::clone(&self.reader);
        let ctx = ctx.clone();
        let job = Job::start(
            "open-file",
            move |progress| reader(&read, limits, progress),
            move || ctx.request_repaint(),
        );
        entry.state = State::Reading(job, path);
    }

    /// Takes the file `number` out of the list: stops a file that waits or is read, and
    /// removes one that is open or was not read. The work is not waited for.
    pub(crate) fn stop(&mut self, number: u64) {
        self.entries.retain(|entry| entry.number != number);
    }

    /// The recordings that were found since the last call, in the order of the list,
    /// with absolute paths.
    pub(crate) fn take_recordings(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.recordings)
    }

    /// What the names of the files that were added last say. A name says nothing of
    /// what a file is read as; it says which view is to be shown.
    pub(crate) fn added(&self) -> Added {
        self.added
    }

    /// The points of all open files, the coordinates of KML files among them.
    pub(crate) fn points(&self) -> usize {
        let solutions = self.open_files().map(|open| open.file.places.len());
        let kml = self.kml_files().map(|open| open.prepared.coordinates);
        solutions.chain(kml).sum()
    }

    /// The number of open files of both kinds.
    pub(crate) fn open_count(&self) -> usize {
        self.open_files().count() + self.kml_files().count()
    }

    /// The open KML file with `number`.
    pub(crate) fn kml_file(&self, number: u64) -> Option<&OpenKml> {
        self.kml_files().find(|open| open.number == number)
    }

    /// The open KML files, in the order of the list.
    pub(crate) fn kml_files(&self) -> impl Iterator<Item = &OpenKml> {
        self.entries.iter().filter_map(|entry| match &entry.state {
            State::Kml(open) => Some(open),
            _ => None,
        })
    }

    /// The open file with `number`.
    pub(crate) fn open_file(&self, number: u64) -> Option<&OpenFile> {
        self.open_files().find(|open| open.number == number)
    }

    /// The open solution files, in the order of the list.
    pub(crate) fn open_files(&self) -> impl Iterator<Item = &OpenFile> {
        self.entries.iter().filter_map(|entry| match &entry.state {
            State::Open(open) => Some(open),
            _ => None,
        })
    }

    /// Every file of the list, in its order.
    pub(crate) fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.entries.iter().map(|entry| {
            let (number, name) = (entry.number, entry.name.as_str());
            match &entry.state {
                State::Waiting(_) => Row::Waiting { number, name },
                State::Reading(job, _) => Row::Reading {
                    number,
                    name,
                    done: job.progress().done(),
                    total: job.progress().total(),
                },
                State::Open(open) => Row::Open(open),
                State::Kml(open) => Row::Kml(open),
                // [`Files::poll`] takes it out of the list.
                State::Recording => Row::Waiting { number, name },
                State::Failed(text) => Row::Failed { number, name, text },
            }
        })
    }
}

impl Row<'_> {
    /// The number of the file of the row.
    pub(crate) fn number(&self) -> u64 {
        match self {
            Row::Waiting { number, .. }
            | Row::Reading { number, .. }
            | Row::Failed { number, .. } => *number,
            Row::Open(open) => open.number,
            Row::Kml(open) => open.number,
        }
    }
}

impl Entry {
    fn is_reading(&self) -> bool {
        matches!(self.state, State::Reading(..))
    }
}

/// Which view fits the files that were added, by their names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Added {
    /// A name is one of a KML file.
    Kml,
    /// Every name is one of a recording.
    Recordings,
    Other,
}

impl Added {
    fn by_names(paths: &[PathBuf]) -> Added {
        if paths.iter().any(|path| named(path, &KML_ENDINGS)) {
            Added::Kml
        } else if paths.iter().all(|path| named(path, &RECORDING_ENDINGS)) {
            Added::Recordings
        } else {
            Added::Other
        }
    }
}

/// Whether the name of `path` has one of `endings`, in any case.
fn named(path: &Path, endings: &[&str]) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| endings.iter().any(|one| ending.eq_ignore_ascii_case(one)))
}

/// Whether `head`, the first bytes of a file, holds a whole message of a receiver with
/// a right checksum.
fn holds_message(head: &[u8]) -> bool {
    let mut reader = FrameReader::new();
    reader.push(head);
    reader.next_frame().is_some()
}

/// Reads the file at `path`. What it holds says its kind, its name says nothing. The path
/// goes into no text of the result.
pub(crate) fn read_file(path: &Path, limits: Limits, progress: &Progress) -> Loaded {
    let failed = |error: io::Error| unreadable(&error, progress);
    let mut file = solution_file::regular_file(path, progress)?;
    let mut head = Vec::new();
    file.by_ref()
        .take(RECORDING_HEAD_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(failed)?;
    file.rewind().map_err(failed)?;
    let content = kmz::content(&head[..head.len().min(kmz::HEAD_BYTES)]);
    // A recording that is cut in a message can start like XML, so the messages are
    // looked for first.
    if content != kmz::Content::Zip && holds_message(&head) {
        return Ok(Content::Recording);
    }
    let read = read_content(file, content, path, limits, progress);
    match read {
        Err(Failure::Message(_)) if named(path, &RECORDING_ENDINGS) => Err(message(NO_FRAME_TEXT)),
        read => read,
    }
}

/// Reads `file`, which is no recording, as its `content` says.
fn read_content(
    mut file: std::fs::File,
    content: kmz::Content,
    path: &Path,
    limits: Limits,
    progress: &Progress,
) -> Loaded {
    let failed = |error: io::Error| unreadable(&error, progress);
    match content {
        kmz::Content::Zip => {
            let unpacked = kmz::main_file(&mut file, kmz::TEXT_BYTES_MAX, progress)?;
            read_kml(unpacked, limits, progress)
        }
        kmz::Content::Xml => {
            // A file that is too large is refused before it is read into memory.
            if file.metadata().map_err(failed)?.len() > kmz::TEXT_BYTES_MAX as u64 {
                return Err(message(kmz::TOO_LARGE_TEXT));
            }
            let input = Counting {
                inner: file,
                progress,
            };
            let mut text = Vec::new();
            // One byte more than allowed shows that the text is too long.
            let mut input = input.take(kmz::TEXT_BYTES_MAX as u64 + 1);
            input.read_to_end(&mut text).map_err(failed)?;
            if text.len() > kmz::TEXT_BYTES_MAX {
                return Err(message(kmz::TOO_LARGE_TEXT));
            }
            read_kml(Unpacked { text, more: 0 }, limits, progress)
        }
        kmz::Content::Other => {
            let input = BufReader::new(Counting {
                inner: file,
                progress,
            });
            let name = solution_file::file_name(path);
            solution(solution_file::read(name, input, limits, progress)?)
        }
    }
}

fn read_kml(unpacked: Unpacked, limits: Limits, progress: &Progress) -> Loaded {
    let file = kml::read(unpacked, limits, progress)?;
    shapes::prepare(file, progress).map(Content::Kml)
}

/// The content of a solution file: it gets its series and other columns.
pub(crate) fn solution(file: SolutionFile) -> Loaded {
    // A file that was read has a point.
    let series = Series::of(&file.places)
        .ok_or_else(|| Failure::Message(solution_file::NO_LINES_TEXT.to_owned()))?;
    let others = series::others(&file.values);
    Ok(Content::Solution(Box::new((file, series, others))))
}

/// The share of each kind that has a point, largest first, in whole percent.
fn shares(counts: [usize; SolutionKind::ALL.len()]) -> String {
    let total: usize = counts.iter().sum();
    let mut kinds: Vec<(SolutionKind, usize)> = SolutionKind::ALL
        .into_iter()
        .zip(counts)
        .filter(|&(_, count)| count > 0)
        .collect();
    kinds.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let texts: Vec<String> = kinds
        .into_iter()
        .map(|(kind, count)| {
            let percent = count as f64 * 100.0 / total as f64;
            let percent = if percent < 1.0 {
                "< 1".to_owned()
            } else {
                format!("{percent:.0}")
            };
            format!("{} {percent} %", kind_name(kind))
        })
        .collect();
    texts.join(", ")
}
