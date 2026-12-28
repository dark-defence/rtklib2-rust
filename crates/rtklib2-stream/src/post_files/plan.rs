// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! Plan of a call with names that hold `*` and keywords, station lists and sessions.

use std::collections::HashMap;
use std::io::{self, Write};
use std::ops::ControlFlow;
use std::path::Path;

use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::post::{MarkSolution, PostInput, PostOptions, process};
use rtklib2_core::spp::SppOptions;
use rtklib2_core::time::Time;
use rtklib2_formats::keywords::{
    KeywordValues, has_time_keyword, replace_keywords, replace_keywords_span,
};

use super::{
    BasePosition, Course, Observer, PosOptions, PostData, PostError, PostFiles, PostOutput,
    PostReport, PostSpan, STATUS_SUFFIX, Sink, Text, events_name, obs_options, prepare_run,
    read_receiver, write_lines,
};
use crate::patterns::expand;

/// The keyword of the rover name.
const ROVER_KEYWORD: &str = "%r";

/// The keyword of the base station name.
const BASE_KEYWORD: &str = "%b";

/// The part of a navigation file name that asks for two more hours of files (as
/// RTKLIB-EX): a broadcast file of a day has records of the next day too.
const BROADCAST_MARK: &str = "brdc";

/// The hours that a [`BROADCAST_MARK`] name takes after the end (s). RTKLIB-EX value.
const BROADCAST_EXTRA: f64 = 7_200.0;

/// A session ends this long before the next one starts (s). RTKLIB-EX value.
pub(super) const SESSION_GAP: f64 = 0.025;

/// The longest step (s) that the start of the first session is counted by: sessions that
/// are not longer than this start at multiples of their length, counted from the start of
/// the GPS week; longer ones at the start of a day. RTKLIB-EX value.
const LONGEST_UNIT: f64 = 86_400.0;

/// The most names of one input over a span, and the most runs of a call. A choice of
/// rtklib2: RTKLIB-EX cuts the names at 1,000 files with no message.
const MOST: usize = 100_000;

/// What a call with patterns, keywords, station lists and sessions is made of.
///
/// Start from [`PlanTemplate::default`] and set the fields. [`plan`] makes the runs from
/// it, [`run_all`] does them.
///
/// ```
/// use rtklib2_stream::post_files::{PlanTemplate, plan};
///
/// let mut template = PlanTemplate::default();
/// template.files.rover = vec!["%r.obs".to_owned()];
/// template.files.navigation = vec!["brdc.nav".to_owned()];
/// template.rovers = vec!["east".to_owned(), "west".to_owned()];
/// template.output = "%r.pos".to_owned();
///
/// let runs = plan(&template)?;
/// assert_eq!(runs.len(), 2);
/// assert_eq!(runs[1].files().rover, ["west.obs"]);
/// assert_eq!(runs[1].output(), "west.pos");
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanTemplate {
    /// The names of the input files. They may hold `*`, the time keywords of
    /// [`rtklib2_formats::keywords`], `%r` and `%b`. A `*` is taken in the file name
    /// part only ([`expand`]). [`PostFiles::protected`] is taken as it is.
    pub files: PostFiles,
    /// The rover names for `%r`: one run for each.
    pub rovers: Vec<String>,
    /// The base station names for `%b`: one run for each.
    pub bases: Vec<String>,
    /// The span of the call. Time keywords need its start.
    pub span: PostSpan,
    /// The length of a session (s), which needs the start and the end of the span.
    /// `None`: the whole span is one run.
    pub session: Option<f64>,
    /// The name of the `.pos` file. It may hold the time keywords, `%r` and `%b`.
    /// [`plan`] takes an empty name, for a run into a writer; [`run_all`] does not.
    pub output: String,
}

/// One run of a [`plan`]: the names of its inputs and of its output.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedRun {
    files: PostFiles,
    /// The count of names that each rover, base and navigation argument gave, in the
    /// order of the lists of `files`.
    groups: [Vec<usize>; 3],
    span: PostSpan,
    output: String,
    /// The places of the rover and the base in the lists of the template.
    stations: (usize, usize),
}

impl PlannedRun {
    /// The inputs: names with keywords replaced, patterns as given. A name may be of a
    /// file that is not there. [`run_to_writer`](super::run_to_writer) and
    /// [`run_to_files`](super::run_to_files) take each name by itself, so for them such a
    /// name is an error; [`run_all`] and [`run_planned_to_writer`] leave it out when its
    /// argument has another file.
    pub fn files(&self) -> &PostFiles {
        &self.files
    }

    /// The span of the run: that of the session.
    pub fn span(&self) -> PostSpan {
        self.span
    }

    /// The name of the `.pos` file of the run. Runs of several sessions can share it.
    pub fn output(&self) -> &str {
        &self.output
    }
}

/// What gives the options of each run of [`run_all`] and [`run_planned_to_writer`]: as
/// [`Prepare`](super::Prepare), with the run first.
pub type PlannedPrepare<'a> =
    dyn FnMut(&PlannedRun, &PostData, &mut PosOptions) -> Result<PostOptions, PostError> + 'a;

/// A session that gave no solution because it has no data. Its time marks have lines
/// without a position in the events file, when the rover file is there and another session
/// of the file ran.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SkippedRun {
    /// The span of the session.
    pub span: PostSpan,
    /// Why, as the text of the [`PostError`].
    pub reason: String,
}

/// What became of one `.pos` file of a [`run_all`].
#[non_exhaustive]
#[derive(Debug)]
pub struct PlannedResult {
    /// The name of the `.pos` file.
    pub output: String,
    /// The files that this call made for the output (`.pos`, status, events), also
    /// incomplete ones. Empty when none was made.
    pub files: Vec<String>,
    /// Names of input files that are not there and were left out, of the sessions up to the
    /// end or up to the one that failed.
    pub missing_files: Vec<String>,
    /// Sessions that had no data, of the sessions up to the end or up to the one that
    /// failed.
    pub skipped: Vec<SkippedRun>,
    /// The report, or the error that ended the runs of this file.
    pub result: Result<PostReport, PostError>,
}

/// The values of the keywords of one run.
struct Names<'a> {
    rover: &'a str,
    base: &'a str,
    span: PostSpan,
}

impl Names<'_> {
    /// Stops when `name` asks for a value that the call does not give.
    fn check(&self, name: &str) -> Result<(), PostError> {
        let missing = [(ROVER_KEYWORD, self.rover), (BASE_KEYWORD, self.base)]
            .into_iter()
            .find(|(keyword, value)| name.contains(keyword) && value.is_empty());
        if let Some((keyword, _)) = missing {
            return Err(PostError::NoValueForKeyword {
                name: name.to_owned(),
                keyword,
            });
        }
        if self.span.start.is_none() && has_time_keyword(name) {
            return Err(PostError::NoTimeForKeyword {
                name: name.to_owned(),
            });
        }
        Ok(())
    }

    fn values(&self) -> KeywordValues {
        let mut values = KeywordValues::default();
        values.time = self.span.start;
        values.rover = self.rover.to_owned();
        values.base = self.base.to_owned();
        values
    }

    /// The name at the start of the span.
    fn one(&self, name: &str) -> Result<String, PostError> {
        self.check(name)?;
        replace_keywords(name, &self.values()).map_err(|error| PostError::Read {
            name: name.to_owned(),
            error,
        })
    }

    /// The names of one input over the span: without an end, that at its start.
    fn all(&self, name: &str) -> Result<Vec<String>, PostError> {
        let (Some(start), Some(end)) = (self.span.start, self.span.end) else {
            return Ok(vec![self.one(name)?]);
        };
        self.check(name)?;
        if !has_time_keyword(name) {
            return Ok(vec![self.one(name)?]);
        }
        let extra = if name.contains(BROADCAST_MARK) {
            BROADCAST_EXTRA
        } else {
            0.0
        };
        let names =
            replace_keywords_span(name, start, end + extra, self.rover, self.base, MOST + 1)
                .map_err(|error| PostError::Read {
                    name: name.to_owned(),
                    error,
                })?;
        if names.len() > MOST {
            return Err(PostError::TooMany);
        }
        Ok(names)
    }
}

/// The spans of the sessions of the template, or its span when it has no session length.
fn sessions(template: &PlanTemplate) -> Result<Vec<PostSpan>, PostError> {
    let span = template.span;
    if let (Some(start), Some(end)) = (span.start, span.end)
        && end - start < 0.0
    {
        return Err(PostError::EndBeforeStart);
    }
    let Some(length) = template.session else {
        return Ok(vec![span]);
    };
    let (Some(start), Some(end)) = (span.start, span.end) else {
        return Err(PostError::SessionWithoutSpan);
    };
    if !(length.is_finite() && length > SESSION_GAP) {
        return Err(PostError::BadSessionLength);
    }
    if (end - start) / length >= MOST as f64 {
        return Err(PostError::TooMany);
    }
    let unit = length.min(LONGEST_UNIT);
    let (week, tow) = start.to_gps_week();
    // A week number of a time gives a time again.
    let first = Time::from_gps_week(week, unit * (tow / unit).floor())
        .map_err(|_| PostError::BadSessionLength)?;
    let mut spans = Vec::new();
    for index in 0..=MOST {
        let from = first + index as f64 * length;
        if from - end > 0.0 {
            break;
        }
        let to = from + (length - SESSION_GAP);
        let mut session = span;
        session.start = Some(if from - start < 0.0 { start } else { from });
        session.end = Some(if to - end > 0.0 { end } else { to });
        // A start in the last moments of a session leaves it no time.
        if session
            .end
            .zip(session.start)
            .is_some_and(|(to, from)| to - from >= 0.0)
        {
            spans.push(session);
        }
    }
    Ok(spans)
}

/// The places and texts of a station list; an empty list is one empty name.
fn stations(list: &[String]) -> Vec<(usize, &str)> {
    if list.is_empty() {
        vec![(0, "")]
    } else {
        list.iter().map(String::as_str).enumerate().collect()
    }
}

/// The names of all inputs and outputs of all runs of a call, before any file is read:
/// the sessions, in each the base stations, in each the rovers.
///
/// - Time keywords take the names over the span of the run, two more hours for a name with
///   `brdc`; with a start and no end, the name at the start. The output takes the name at
///   the start of the run.
/// - A name with `*` stays: its files are listed when the runs start.
///
/// # Errors
///
/// [`PostError::NoValueForKeyword`], [`PostError::NoTimeForKeyword`],
/// [`PostError::KeywordNotUsed`] (a list of several names that no input takes),
/// [`PostError::EndBeforeStart`], [`PostError::SessionWithoutSpan`],
/// [`PostError::BadSessionLength`] and [`PostError::TooMany`].
pub fn plan(template: &PlanTemplate) -> Result<Vec<PlannedRun>, PostError> {
    let files = &template.files;
    let lists = [&files.rover, &files.base, &files.navigation];
    for (keyword, list) in [
        (ROVER_KEYWORD, &template.rovers),
        (BASE_KEYWORD, &template.bases),
    ] {
        let used = lists
            .iter()
            .any(|names| names.iter().any(|name| name.contains(keyword)));
        if list.len() > 1 && !used {
            return Err(PostError::KeywordNotUsed { keyword });
        }
    }
    let spans = sessions(template)?;
    let (rovers, bases) = (stations(&template.rovers), stations(&template.bases));
    let count = spans
        .len()
        .checked_mul(rovers.len())
        .and_then(|count| count.checked_mul(bases.len()));
    if count.is_none_or(|count| count > MOST) {
        return Err(PostError::TooMany);
    }
    let mut runs = Vec::new();
    for span in &spans {
        for &(base_at, base) in &bases {
            for &(rover_at, rover) in &rovers {
                let names = Names {
                    rover,
                    base,
                    span: *span,
                };
                runs.push(planned(template, &names, (rover_at, base_at))?);
            }
        }
    }
    Ok(runs)
}

fn planned(
    template: &PlanTemplate,
    names: &Names<'_>,
    stations: (usize, usize),
) -> Result<PlannedRun, PostError> {
    let files = &template.files;
    let mut run = PostFiles::default();
    let mut groups: [Vec<usize>; 3] = Default::default();
    let lists = [
        (&files.rover, &mut run.rover),
        (&files.base, &mut run.base),
        (&files.navigation, &mut run.navigation),
    ];
    for ((arguments, out), group) in lists.into_iter().zip(&mut groups) {
        for argument in arguments {
            let all = names.all(argument)?;
            group.push(all.len());
            out.extend(all);
        }
    }
    run.protected = files.protected.clone();
    for argument in &files.argument_order {
        run.argument_order.extend(names.all(argument)?);
    }
    let output = if template.output.is_empty() {
        String::new()
    } else {
        names.one(&template.output)?
    };
    Ok(PlannedRun {
        files: run,
        groups,
        span: names.span,
        output,
        stations,
    })
}

impl PlanTemplate {
    /// Sorts arguments that hold `*` or keywords into the lists of [`PlanTemplate::files`],
    /// as [`PostFiles::from_arguments`] sorts names of files: by the first header line of
    /// the first file of an argument, over all runs, that is a RINEX observation or
    /// navigation file. A file that is not there, cannot be read or is of another kind is
    /// passed over, so that a bad file of one station fails the runs of that station only.
    /// When no file is left, the error is that of the first one. The other fields are set
    /// first. The lists keep the arguments as given.
    ///
    /// # Errors
    ///
    /// As [`plan`] and [`PostFiles::from_arguments`]; [`PostError::Open`] for an argument
    /// that names no file in any run.
    pub fn sort_arguments(&mut self, arguments: &[String]) -> Result<(), PostError> {
        let mut probe = self.clone();
        probe.files = PostFiles::default();
        probe.files.navigation = arguments.to_vec();
        probe.output.clear();
        let runs = plan(&probe)?;
        let mut files = PostFiles {
            protected: self.files.protected.clone(),
            argument_order: arguments.to_vec(),
            ..PostFiles::default()
        };
        for (at, argument) in arguments.iter().enumerate() {
            let mut first_error = None;
            let mut listed = false;
            for file in named_files(&runs, at) {
                match file.and_then(|file| files.list_by_type(argument, &file)) {
                    Ok(()) => listed = true,
                    Err(error @ PostError::ThirdReceiver { .. }) => return Err(error),
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
                if listed {
                    break;
                }
            }
            if !listed {
                return Err(first_error.unwrap_or_else(|| no_file(argument)));
            }
        }
        self.files = files;
        Ok(())
    }
}

/// The files that the argument at place `at` of the navigation list names, run by run.
fn named_files(
    runs: &[PlannedRun],
    at: usize,
) -> impl Iterator<Item = Result<String, PostError>> + '_ {
    let names = runs.iter().flat_map(move |run| {
        let before: usize = run.groups[2].iter().take(at).sum();
        let names = run.files.navigation.iter().skip(before);
        names.take(run.groups[2][at])
    });
    names.flat_map(|name| match one_argument(name) {
        Ok(files) => files.into_iter().map(Ok).collect(),
        Err(error) => vec![Err(error)],
    })
}

/// The error of a name that gives no file.
fn no_file(name: &str) -> PostError {
    PostError::Open {
        name: name.to_owned(),
        error: io::Error::new(io::ErrorKind::NotFound, "no file of this name"),
    }
}

/// The files that one name gives now: none when it is not there.
fn one_argument(name: &str) -> Result<Vec<String>, PostError> {
    if name.contains('*') {
        return expand(name).map_err(|error| PostError::Open {
            name: error.0,
            error: io::Error::new(io::ErrorKind::InvalidData, "name is not UTF-8"),
        });
    }
    match Path::new(name).try_exists() {
        Ok(false) => Ok(Vec::new()),
        // What cannot be looked at gives its error when it is opened.
        Ok(true) | Err(_) => Ok(vec![name.to_owned()]),
    }
}

/// The files to read for one run, as one listing of its names gives them.
pub(super) struct Sources {
    /// The files of the arguments that have one.
    pub(super) files: PostFiles,
    /// The names that are not there, of an argument that has another one.
    pub(super) missing: Vec<String>,
    /// The first argument with no file.
    empty: Option<String>,
    /// The first name that cannot be listed.
    broken: Option<PostError>,
}

impl Sources {
    /// The error that this listing gives the run.
    pub(super) fn error(&mut self) -> Option<PostError> {
        let empty = self.empty.take();
        self.broken
            .take()
            .or_else(|| empty.map(|name| no_file(&name)))
    }

    /// Whether the run has no data: an argument has no file, and all names can be listed.
    fn has_no_data(&self) -> bool {
        self.empty.is_some() && self.broken.is_none()
    }
}

/// The files of the lists of `files`, whose names come in `groups`, one group for each
/// argument: a name that is not there is left out when its argument has another one. All
/// arguments are listed, also after one that gives an error.
pub(super) fn sources(files: &PostFiles, groups: &[Vec<usize>; 3]) -> Sources {
    let mut found = PostFiles {
        protected: files.protected.clone(),
        ..PostFiles::default()
    };
    let (mut missing, mut empty, mut broken) = (Vec::new(), None, None);
    let lists = [
        (&files.rover, &mut found.rover),
        (&files.base, &mut found.base),
        (&files.navigation, &mut found.navigation),
    ];
    for ((names, out), group) in lists.into_iter().zip(groups) {
        let mut names = names.iter();
        for &count in group {
            let before = out.len();
            let mut absent = Vec::new();
            for name in names.by_ref().take(count) {
                match one_argument(name) {
                    Ok(files) if files.is_empty() => absent.push(name.clone()),
                    Ok(files) => out.extend(files),
                    Err(error) => {
                        broken.get_or_insert(error);
                    }
                }
            }
            if out.len() > before {
                missing.append(&mut absent);
            } else if let Some(first) = absent.into_iter().next() {
                empty.get_or_insert(first);
            }
        }
    }
    Sources {
        files: found,
        missing,
        empty,
        broken,
    }
}

/// The files of given lists, each name by itself.
pub(super) fn files_of(files: &PostFiles) -> Result<PostFiles, PostError> {
    let groups = [&files.rover, &files.base, &files.navigation].map(|names| vec![1; names.len()]);
    let mut found = sources(files, &groups);
    found.error().map_or(Ok(found.files), Err)
}

/// Whether a run that ended with `error` before the solving had no data.
fn has_no_data(error: &PostError) -> bool {
    matches!(
        error,
        PostError::NoRoverData | PostError::NoBaseData | PostError::NoNavigationData
    )
}

/// The time marks of a session that is left out, without positions, from its listed rover
/// files.
fn skipped_marks(rover: &[String], span: &PostSpan) -> Result<Vec<MarkSolution>, PostError> {
    if rover.is_empty() {
        return Ok(Vec::new());
    }
    let marks = read_receiver(rover, &obs_options(span, 0.0))?.marks;
    // The engine gives the lines of marks with no epoch: each without a position.
    let navigation = Navigation::new(Vec::new(), None);
    let mut input = PostInput::single(&[], &navigation);
    input.marks = &marks;
    let options = PostOptions::single(SppOptions::default());
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(()));
    Ok(result.map_err(PostError::Engine)?.marks)
}

/// One run of a [`plan`] that writes the `.pos` text into `out`, as
/// [`run_to_writer`](super::run_to_writer). No file is made or changed. A file of a span
/// that is not there is left out and named in [`PostReport::missing_files`] when its
/// argument has another one, as in [`run_all`]. [`PlannedRun::output`] is not used. Each
/// run writes its own header; sessions are not joined. A name with `*` is listed at each
/// call, so keep your output out of its pattern.
///
/// # Errors
///
/// As [`run_to_writer`](super::run_to_writer).
///
/// ```no_run
/// use std::ops::ControlFlow;
/// use rtklib2_core::post::PostOptions;
/// use rtklib2_core::spp::SppOptions;
/// use rtklib2_stream::post_files::{
///     BasePosition, PlanTemplate, PostOutput, plan, run_planned_to_writer,
/// };
///
/// let mut template = PlanTemplate::default();
/// template.files.rover = vec!["rover.obs".to_owned()];
/// template.files.navigation = vec!["brdc.nav".to_owned()];
///
/// let mut text = Vec::new();
/// for run in plan(&template)? {
///     run_planned_to_writer(
///         &run,
///         &BasePosition::Header,
///         &PostOutput::default(),
///         &mut text,
///         &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
///         &mut |_| ControlFlow::Continue(()),
///     )?;
/// }
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
pub fn run_planned_to_writer(
    run: &PlannedRun,
    base: &BasePosition,
    output: &PostOutput,
    out: &mut dyn Write,
    prepare: &mut PlannedPrepare<'_>,
    observer: &mut Observer<'_>,
) -> Result<PostReport, PostError> {
    if output.status.is_some() {
        return Err(PostError::StatusWithoutName);
    }
    let mut found = sources(&run.files, &run.groups);
    if let Some(error) = found.error() {
        return Err(error);
    }
    let prepared = prepare_run(
        &run.files,
        &found.files,
        &run.span,
        base,
        output,
        &mut |data, pos| prepare(run, data, pos),
    )?;
    let text = Text {
        out: &mut *out,
        head: true,
    };
    let solved = prepared.solve(text, None, None, observer)?;
    let mut course = Course::default();
    write_lines(out, None, &prepared.pos, &solved.lines, &mut course)?;
    let mut report = solved.report;
    report.missing_files = found.missing;
    Ok(report)
}

/// The names of the outputs of the runs that write into `name`.
fn outputs_of(name: &str, status: bool) -> Vec<String> {
    let mut names = vec![name.to_owned(), events_name(name)];
    if status {
        names.push(format!("{name}{STATUS_SUFFIX}"));
    }
    names
}

/// Whether `run` is a later session than `last`.
fn starts_after(run: &PlannedRun, last: &PlannedRun) -> bool {
    let starts = last.span.start.zip(run.span.start);
    starts.is_some_and(|(last, start)| start - last > 0.0)
}

/// The runs of each `.pos` file, in the order of their first run.
///
/// # Errors
///
/// [`PostError::SameOutput`] when runs of two station pairs, or two runs that are not one
/// session after the other, would write one file.
fn by_output(runs: &[PlannedRun], status: bool) -> Result<Vec<Vec<&PlannedRun>>, PostError> {
    let mut groups: Vec<Vec<&PlannedRun>> = Vec::new();
    let mut places = HashMap::new();
    for run in runs {
        if run.output.is_empty() {
            return Err(PostError::NoOutputName);
        }
        let at = *places
            .entry((run.stations, run.output.as_str()))
            .or_insert(groups.len());
        match groups.get_mut(at) {
            // Runs of one plan with one output are sessions, so each starts after the last.
            Some(group) if !group.last().is_some_and(|last| starts_after(run, last)) => {
                return Err(PostError::SameOutput {
                    name: run.output.clone(),
                    first: run.output.clone(),
                    second: run.output.clone(),
                });
            }
            Some(group) => group.push(run),
            None => groups.push(vec![run]),
        }
    }
    let mut taken: HashMap<String, &str> = HashMap::new();
    for run in groups.iter().filter_map(|group| group.first()) {
        for name in outputs_of(&run.output, status) {
            if let Some(&first) = taken.get(&name) {
                return Err(PostError::SameOutput {
                    name,
                    first: first.to_owned(),
                    second: run.output.clone(),
                });
            }
            taken.insert(name, &run.output);
        }
    }
    Ok(groups)
}

/// Does the runs of a [`plan`] and gives one result for each `.pos` file, in order. `runs`
/// are the runs of one plan, in its order; runs of another plan need another call. The files
/// are done one after the other, each with all its sessions.
///
/// Each run is as [`run_to_files`](super::run_to_files): `prepare` is called for each, with
/// a new copy of the form of [`PostOutput::pos`], and each starts a new filter. The header
/// of a file is that of its first session, so `prepare` must not change the form between
/// sessions: the columns would differ.
///
/// Sessions with one output name write one `.pos` file: the header of the first session,
/// then the solutions of all in order, and in the same way one status file and one events
/// file. An epoch that two sessions solve has one line in the `.pos` file (KD-PP20 of
/// `post_files`): that of the session that ends, and in a backward run that of the new one;
/// when the preferred session has no line for it, the line of the other one stays. The
/// lines of a backward session are written when the next session is solved, or at the end.
/// A mark that two sessions of one events file share has one line there, with a position
/// when one of them has it. The marks of a session with no data have lines without a
/// position when its rover file can be read. Sessions with a file each are not compared.
/// With a backward run the lines of a session fall in time, and those of a session with no
/// data rise.
///
/// All names of all runs are listed once, before any output is made; a file that appears
/// later is not read. Also the inputs of runs that will fail are listed, so no output can
/// be one of them, and the output names of different stations are compared. Two names that
/// are one file under two texts (`out` and `./out`, or another letter case where the system
/// ignores it) are refused only at the second run; the result of the first is written by
/// then. After a run that the observer stopped no further run and no further file is
/// started; the files after it have no result.
///
/// An error ends the runs of its `.pos` file only: the next file is done, but not after
/// [`PostError::Stopped`] of `prepare`. A file of several
/// sessions leaves out a session with no data and names it in [`PlannedResult::skipped`];
/// when no session of the file ran, its result is the error of the first and no file is
/// made. A session has no data when one of its input arguments has no file in the listing
/// at the start of the call, or when its run ends before the solving with
/// [`PostError::NoRoverData`], [`PostError::NoBaseData`] or
/// [`PostError::NoNavigationData`], also when `prepare` gives one of these. Another error in
/// a session is the result of the file: the text of the sessions before it stays, and the
/// files can be incomplete.
///
/// # Errors
///
/// What concerns the whole plan, before anything is read or made:
/// [`PostError::SameOutput`], [`PostError::NoOutputName`] and [`PostError::NoRoverData`]
/// for no run at all. The other errors of [`run_to_files`](super::run_to_files) are in the
/// results.
///
/// ```no_run
/// use std::ops::ControlFlow;
/// use rtklib2_core::post::PostOptions;
/// use rtklib2_core::spp::SppOptions;
/// use rtklib2_stream::post_files::{BasePosition, PlanTemplate, PostOutput, plan, run_all};
///
/// let mut template = PlanTemplate::default();
/// template.files.rover = vec!["rover*.obs".to_owned()];
/// template.files.navigation = vec!["brdc.nav".to_owned()];
/// template.output = "rover.pos".to_owned();
///
/// let results = run_all(
///     &plan(&template)?,
///     &BasePosition::Header,
///     &PostOutput::default(),
///     &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
///     &mut |_| ControlFlow::Continue(()),
/// )?;
/// for result in results {
///     println!("{}: {} solutions", result.output, result.result?.solutions);
/// }
/// # Ok::<(), rtklib2_stream::post_files::PostError>(())
/// ```
pub fn run_all(
    runs: &[PlannedRun],
    base: &BasePosition,
    output: &PostOutput,
    prepare: &mut PlannedPrepare<'_>,
    observer: &mut Observer<'_>,
) -> Result<Vec<PlannedResult>, PostError> {
    // A span in the last moments of a session has no run.
    if runs.is_empty() {
        return Err(PostError::NoRoverData);
    }
    let groups = by_output(runs, output.status.is_some())?;
    let listed: Vec<Vec<Sources>> = groups
        .iter()
        .map(|group| {
            let list = |run: &&PlannedRun| sources(&run.files, &run.groups);
            group.iter().map(list).collect()
        })
        .collect();
    // Every input of the call, also of runs that will fail, and then every output: no run
    // writes over them.
    let mut kept: Vec<String> = Vec::new();
    for found in listed.iter().flatten() {
        let files = &found.files;
        let lists = [
            &files.rover,
            &files.base,
            &files.navigation,
            &files.protected,
        ];
        kept.extend(lists.into_iter().flatten().cloned());
    }
    // A single point run does not read the station file, and it is an input all the same.
    if let BasePosition::StationFile(name) = base
        && Path::new(name).exists()
    {
        kept.push(name.clone());
    }
    kept.sort();
    kept.dedup();

    let mut results = Vec::with_capacity(groups.len());
    let mut stopped = false;
    for (group, listed) in groups.iter().zip(listed) {
        let Some(first) = group.first() else { continue };
        let mut sink = Sink::new(&first.output);
        let (mut ran, mut first_skip, mut skipped) = (false, None, Vec::new());
        let sessions = || -> Result<(), PostError> {
            for (run, mut found) in group.iter().zip(listed) {
                if stopped {
                    break;
                }
                sink.note_missing(std::mem::take(&mut found.missing));
                let no_file = found.has_no_data();
                let prepared = match found.error() {
                    Some(error) => Err((no_file, error)),
                    None => prepare_run(
                        &run.files,
                        &found.files,
                        &run.span,
                        base,
                        output,
                        &mut |data, pos| prepare(run, data, pos),
                    )
                    .map_err(|error| (has_no_data(&error), error)),
                };
                let prepared = match prepared {
                    Ok(prepared) => prepared,
                    Err((true, error)) if group.len() > 1 => {
                        sink.add_marks(skipped_marks(&found.files.rover, &run.span)?);
                        skipped.push(SkippedRun {
                            span: run.span,
                            reason: error.to_string(),
                        });
                        first_skip.get_or_insert(error);
                        continue;
                    }
                    Err((_, error)) => {
                        stopped = matches!(error, PostError::Stopped(_));
                        return Err(error);
                    }
                };
                stopped = sink.add(&prepared, output.status, &kept, observer)?;
                ran = true;
            }
            Ok(())
        };
        let done = sessions();
        let result = match (done, first_skip) {
            (Ok(()), Some(error)) if !ran => Err(error),
            (Ok(()), _) => sink.finish(&kept),
            (Err(error), _) => {
                // The lines that there are so far; the error of the run goes out.
                let _ = sink.finish(&kept);
                Err(error)
            }
        };
        let files = sink.files();
        kept.extend(
            files
                .iter()
                .filter(|name| Path::new(name).is_file())
                .cloned(),
        );
        results.push(PlannedResult {
            output: first.output.clone(),
            files,
            missing_files: std::mem::take(&mut sink.report.missing_files),
            skipped,
            result,
        });
        if stopped {
            break;
        }
    }
    Ok(results)
}
