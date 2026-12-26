//! The numbers in the list of the layers while the comparison is on: how far each shown
//! track is from the reference, at all moments that both have. The difference is that of
//! the view Plots, computed for one track at a time in a thread. Only its numbers are
//! kept, not its values. It has no drawing code.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::time::Time;

use crate::compare::Summary;
use crate::job::{Job, Polled, Progress};
use crate::panels::distance_text;
use crate::panels::map::metres_text;
use crate::series::difference::{difference, up_counts};
use crate::series::origin::Input;
use crate::solution_file::{Heights, Places, grouped};
use crate::track::{Points, TrackOrigin};

#[cfg(test)]
mod tests;

/// A track that grows is compared again this long after the last time at the earliest,
/// and after [`WAIT_TIMES`] times the time that the last work took (start values,
/// `untested`).
const WAIT_LEAST: Duration = Duration::from_secs(2);
const WAIT_TIMES: u32 = 10;

/// What the row of a track says before its first number.
const COMPUTING_TEXT: &str = "computing";
const REFERENCE_TEXT: &str = "reference";
const NO_MOMENT_TEXT: &str = "no common moment";
const REFERENCE_HOVER: &str = "The other tracks are compared with this one.";
const NONE_TEXT: &str = "none";
const FAILED_TEXT: &str = "not computed";
const FAILED_HOVER: &str = "The distances to the reference could not be computed.";
const WHOLE_TEXT: &str = "These numbers are of the whole track, also while the time \
                          stands at a moment.";

/// A shown track, as the comparison takes it.
pub(crate) struct Of<'a> {
    pub(crate) origin: TrackOrigin,
    pub(crate) name: &'a str,
    /// The number of the track: another one for a new track of the same origin.
    pub(crate) id: u64,
    /// Changes with each point that the track gets or loses.
    pub(crate) revision: u64,
    pub(crate) points: Arc<Points>,
    /// What the heights are measured from; `None` when the source does not say.
    pub(crate) heights: Option<Heights>,
}

/// What the row of one track says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Told {
    pub(crate) number: Option<String>,
    pub(crate) hover: String,
}

/// The texts of the list: the row of each shown track and the note under them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Listed {
    pub(crate) rows: BTreeMap<TrackOrigin, Told>,
    pub(crate) note: String,
}

/// The numbers of one track against the reference.
#[derive(Clone, Copy, Debug)]
struct Outcome {
    /// The moments that both have.
    moments: usize,
    /// The longest time between the two epochs of a moment (s).
    apart_s: f64,
    /// `None` for no moment.
    summary: Option<Summary>,
    /// The heights of the two can be compared.
    up: bool,
}

/// The revisions of the track and of the reference.
type Revisions = [u64; 2];

/// What is kept of one track.
struct Entry {
    revisions: Revisions,
    /// `None` when the work has failed.
    outcome: Option<Outcome>,
    done_at: Instant,
    took: Duration,
}

struct Running {
    id: u64,
    revisions: Revisions,
    job: Job<(Outcome, Duration)>,
}

/// The work and the results, kept by the numbers of the tracks.
#[derive(Default)]
pub(crate) struct Against {
    /// The number of the reference of the results.
    reference: Option<u64>,
    entries: BTreeMap<u64, Entry>,
    job: Option<Running>,
    /// How often work was started.
    #[cfg(test)]
    pub(crate) runs: usize,
    /// The time that the next work counts as taken.
    #[cfg(test)]
    pub(crate) took_set: Option<Duration>,
}

/// Whether `time` is there and not before `newest`, which then becomes it.
fn follows(newest: &mut Option<Time>, time: Option<Time>) -> bool {
    let good = time.is_some_and(|time| newest.is_none_or(|newest| time - newest >= 0.0));
    if good {
        *newest = time;
    }
    good
}

/// The points in the order of their times, without those with no time or a time that
/// goes back. Points that are in order already are not copied.
fn in_order(points: Arc<Points>) -> Arc<Points> {
    let mut newest = None;
    if points
        .points()
        .all(|point| follows(&mut newest, point.time()))
    {
        return points;
    }
    let mut kept = Points::default();
    let mut newest = None;
    let good = points.points();
    for point in good.filter(|point| follows(&mut newest, point.time())) {
        kept.push(*point);
    }
    Arc::new(kept)
}

/// The numbers of `track` minus `reference`.
fn compute([track, reference]: [Arc<Points>; 2], up: bool, progress: &Progress) -> Outcome {
    // Heights of one kind here: the caller says whether Up counts.
    let [first, second] = [track, reference].map(|points| Input {
        places: Places::Earth {
            points: in_order(points),
            heights: Heights::Ellipsoid,
        },
        base: None,
    });
    let found = difference(&first, &second, progress);
    Outcome {
        moments: found.as_ref().map_or(0, |found| found.times.len()),
        apart_s: found.as_ref().map_or(0.0, |found| found.largest_apart_s),
        summary: found.and_then(|found| found.summary),
        up,
    }
}

/// The hover text of a row with numbers against the reference `name`.
fn numbers_hover(name: &str, outcome: &Outcome) -> String {
    let Some(summary) = &outcome.summary else {
        return format!(
            "{NO_MOMENT_TEXT}: no epoch of this track is at the time of an epoch of {name}."
        );
    };
    let three = |[east, north, up]: [f64; 3]| {
        let up = match outcome.up {
            true => metres_text(up),
            false => NONE_TEXT.to_owned(),
        };
        format!(
            "East {}, North {}, Up {up}",
            metres_text(east),
            metres_text(north)
        )
    };
    let moments = if outcome.moments == 1 {
        "moment"
    } else {
        "moments"
    };
    [
        format!(
            "95% of the horizontal distances to {name} at the same moments: {}",
            metres_text(summary.horizontal_95)
        ),
        format!("{} {moments}", grouped(outcome.moments)),
        format!("Mean: {}", three(summary.mean)),
        format!("RMS: {}", three(summary.rms)),
        format!(
            "Longest time between the two epochs of a moment: {:.3} s",
            outcome.apart_s
        ),
        WHOLE_TEXT.to_owned(),
    ]
    .join("\n")
}

impl Against {
    /// The 95% distances of the results, by the numbers of the tracks.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn horizontal_95(&self) -> Vec<f64> {
        let entries = self.entries.values();
        let outcomes = entries.filter_map(|entry| entry.outcome?.summary);
        outcomes.map(|summary| summary.horizontal_95).collect()
    }

    /// Forgets the work and the results.
    pub(crate) fn clear(&mut self) {
        self.reference = None;
        self.entries.clear();
        self.job = None;
    }

    /// Takes the result of the work that is done, starts the work of the next track
    /// that is due and gives the texts of the list. `reference` is the place of the
    /// reference among `tracks`. A change of the reference takes every number away. A
    /// track that grows is computed again after a wait; its old number stays until the
    /// new one is there. `ctx` is painted again when work ends and when a wait does.
    pub(crate) fn update(
        &mut self,
        tracks: &[Of<'_>],
        reference: Option<usize>,
        now: Instant,
        ctx: &egui::Context,
    ) -> Listed {
        let Some(reference) = reference.and_then(|at| tracks.get(at)) else {
            self.clear();
            return Listed::default();
        };
        if self.reference != Some(reference.id) {
            self.clear();
            self.reference = Some(reference.id);
        }
        let others = || tracks.iter().filter(|one| one.id != reference.id);
        let shown = |id: u64| others().any(|one| one.id == id);
        self.entries.retain(|&id, _| shown(id));
        self.job.take_if(|running| !shown(running.id));
        self.take(now);
        if self.job.is_none() {
            self.start(reference, others(), now, ctx);
        }
        self.texts(tracks, reference)
    }

    /// Keeps the result of the work when it is there.
    fn take(&mut self, now: Instant) {
        let Some(running) = &mut self.job else {
            return;
        };
        let (outcome, took) = match running.job.poll() {
            Polled::Running => return,
            Polled::Done((outcome, took)) => (Some(outcome), took),
            Polled::Failed => (None, Duration::ZERO),
        };
        #[cfg(test)]
        let took = self.took_set.unwrap_or(took);
        let entry = Entry {
            revisions: running.revisions,
            outcome,
            done_at: now,
            took,
        };
        self.entries.insert(running.id, entry);
        self.job = None;
    }

    /// Starts the work of the track that is due for the longest time: one with no
    /// number first, else the one whose number is the oldest.
    fn start<'a>(
        &mut self,
        reference: &Of<'_>,
        others: impl Iterator<Item = &'a Of<'a>>,
        now: Instant,
        ctx: &egui::Context,
    ) {
        let mut next: Option<(Option<Instant>, &Of<'_>)> = None;
        let mut wait: Option<Duration> = None;
        for one in others {
            let revisions = [one.revision, reference.revision];
            let done_at = match self.entries.get(&one.id) {
                None => None,
                Some(entry) if entry.revisions == revisions => continue,
                Some(entry) => {
                    let pause = WAIT_LEAST.max(entry.took.saturating_mul(WAIT_TIMES));
                    let passed = now.saturating_duration_since(entry.done_at);
                    if passed < pause {
                        let left = pause - passed;
                        wait = Some(wait.map_or(left, |wait| wait.min(left)));
                        continue;
                    }
                    Some(entry.done_at)
                }
            };
            if next.is_none_or(|(best, _)| done_at < best) {
                next = Some((done_at, one));
            }
        }
        let Some((_, one)) = next else {
            if let Some(wait) = wait {
                ctx.request_repaint_after(wait);
            }
            return;
        };
        let points = [Arc::clone(&one.points), Arc::clone(&reference.points)];
        let up = up_counts(one.heights, reference.heights);
        let wake = ctx.clone();
        let job = Job::start(
            "list-numbers",
            move |progress| {
                let start = Instant::now();
                let outcome = compute(points, up, progress);
                (outcome, start.elapsed())
            },
            move || wake.request_repaint(),
        );
        #[cfg(test)]
        {
            self.runs += 1;
        }
        self.job = Some(Running {
            id: one.id,
            revisions: [one.revision, reference.revision],
            job,
        });
    }

    fn texts(&self, tracks: &[Of<'_>], reference: &Of<'_>) -> Listed {
        let told = |one: &Of<'_>| {
            if one.id == reference.id {
                return Told {
                    number: Some(REFERENCE_TEXT.to_owned()),
                    hover: REFERENCE_HOVER.to_owned(),
                };
            }
            let outcome = self.entries.get(&one.id).map(|entry| entry.outcome);
            match outcome {
                Some(Some(outcome)) => Told {
                    number: Some(outcome.summary.map_or_else(
                        || NO_MOMENT_TEXT.to_owned(),
                        |summary| distance_text(summary.horizontal_95),
                    )),
                    hover: numbers_hover(reference.name, &outcome),
                },
                Some(None) => Told {
                    number: Some(FAILED_TEXT.to_owned()),
                    hover: FAILED_HOVER.to_owned(),
                },
                None => Told {
                    number: Some(COMPUTING_TEXT.to_owned()),
                    hover: String::new(),
                },
            }
        };
        Listed {
            rows: tracks.iter().map(|one| (one.origin, told(one))).collect(),
            note: format!(
                "Numbers: 95% of the horizontal distances to {}, at the same moments.",
                reference.name
            ),
        }
    }
}
