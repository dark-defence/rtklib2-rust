//! The solution files that are open: the files that wait, the one that is read in a
//! thread of its own, the open ones and those that were not read, in the order in which
//! they were added. It has no drawing code. A path lives only here and in the thread that
//! reads the file: it goes into no name, text or log.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

use crate::job::{Job, Polled, Progress};
use crate::layers::kind_name;
use crate::series::Series;
use crate::solution_file::{self, Failure, Limits, Places, SolutionFile};
use crate::track::SolutionKind;

#[cfg(test)]
pub(crate) mod tests;

/// Said of a file whose reading ended without a result.
const FAILED_TEXT: &str = "The file was not read: an error in the program.";

/// The time to the next frame while a file is read, for the progress bar.
const REPAINT_PERIOD: Duration = Duration::from_millis(100);

/// One file that was read.
pub(crate) struct OpenFile {
    number: u64,
    name: String,
    file: Arc<SolutionFile>,
    series: Arc<Series>,
    kinds: String,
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

    /// The share of each kind of solution, for example `fix 98 %, float 2 %`.
    pub(crate) fn kinds(&self) -> &str {
        &self.kinds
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
    Failed {
        number: u64,
        name: &'a str,
        text: &'a str,
    },
}

/// What the thread that reads a file gives.
type Loaded = Result<(SolutionFile, Series), Failure>;

/// Reads one file.
type Reader = Arc<dyn Fn(&Path, Limits, &Progress) -> Result<SolutionFile, Failure> + Send + Sync>;

// No `Debug`: a state can hold a path.
enum State {
    Waiting(PathBuf),
    Reading(Job<Loaded>),
    Open(OpenFile),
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
}

impl Default for Files {
    fn default() -> Files {
        Files {
            entries: Vec::new(),
            next: 0,
            reader: Arc::new(solution_file::open),
        }
    }
}

impl Files {
    /// Puts the files at `paths` at the end of the list. They are read one at a time, in
    /// [`Files::poll`].
    pub(crate) fn add(&mut self, paths: Vec<PathBuf>) {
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

    /// Takes the result of the file that was read and starts the next one. It never
    /// waits. While a file is read, `ctx` draws again soon.
    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        for entry in &mut self.entries {
            let State::Reading(job) = &mut entry.state else {
                continue;
            };
            let next = match job.poll() {
                Polled::Running => continue,
                Polled::Done(Ok((file, series))) => State::Open(OpenFile {
                    number: entry.number,
                    name: entry.name.clone(),
                    kinds: shares(kind_counts(&file.places)),
                    file: Arc::new(file),
                    series: Arc::new(series),
                }),
                Polled::Done(Err(Failure::Message(text))) => State::Failed(text),
                // A cancelled job is dropped with its entry, so this comes from a fault.
                Polled::Done(Err(Failure::Cancelled)) | Polled::Failed => {
                    State::Failed(FAILED_TEXT.to_owned())
                }
            };
            entry.state = next;
        }
        self.start_next(ctx);
        if self.entries.iter().any(Entry::is_reading) {
            ctx.request_repaint_after(REPAINT_PERIOD);
        }
    }

    /// Starts to read the first file that waits, when none is read.
    fn start_next(&mut self, ctx: &egui::Context) {
        if self.entries.iter().any(Entry::is_reading) {
            return;
        }
        let limits = Limits::of_program(self.points());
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
        let reader = Arc::clone(&self.reader);
        let ctx = ctx.clone();
        entry.state = State::Reading(Job::start(
            "open-file",
            move |progress| load(&reader, &path, limits, progress),
            move || ctx.request_repaint(),
        ));
    }

    /// Takes the file `number` out of the list: stops a file that waits or is read, and
    /// removes one that is open or was not read. The work is not waited for.
    pub(crate) fn stop(&mut self, number: u64) {
        self.entries.retain(|entry| entry.number != number);
    }

    /// The points of all open files.
    pub(crate) fn points(&self) -> usize {
        self.open_files().map(|open| open.file.places.len()).sum()
    }

    /// The open files, in the order of the list.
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
                State::Reading(job) => Row::Reading {
                    number,
                    name,
                    done: job.progress().done(),
                    total: job.progress().total(),
                },
                State::Open(open) => Row::Open(open),
                State::Failed(text) => Row::Failed { number, name, text },
            }
        })
    }
}

impl Entry {
    fn is_reading(&self) -> bool {
        matches!(self.state, State::Reading(_))
    }
}

/// Reads the file at `path` and computes its series.
fn load(reader: &Reader, path: &Path, limits: Limits, progress: &Progress) -> Loaded {
    let file = reader(path, limits, progress)?;
    // A file that was read has a point.
    let series = Series::of(&file.places)
        .ok_or_else(|| Failure::Message("No solution lines.".to_owned()))?;
    Ok((file, series))
}

/// The points of each kind, in the order of [`SolutionKind::ALL`].
fn kind_counts(places: &Places) -> [usize; SolutionKind::ALL.len()] {
    match places {
        Places::Earth { points, .. } => SolutionKind::ALL.map(|kind| points.count(kind)),
        Places::FromBase(points) => {
            SolutionKind::ALL.map(|kind| points.iter().filter(|p| p.kind == kind).count())
        }
    }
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
