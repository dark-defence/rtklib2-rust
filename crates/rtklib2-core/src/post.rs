// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Post-processing: solve all epochs of a rover, and of a base, that are in memory.
//!
//! [`process`] runs the single point engine ([`Spp`]) or the RTK engine ([`Rtk`]) over the
//! rover epochs. An RTK run goes from the first to the last one, back from the last to the
//! first one, or both ways with one combined result ([`Direction`]); a single point run is
//! always forward. [`process`] pairs each rover epoch of an RTK run with a base epoch, and
//! calls an observer for each epoch of any run. The module reads and writes no file.
//!
//! # Input
//!
//! The rover and the base epochs must be in time order, as the RINEX readers give them. With
//! another order the pairs are wrong. The run still ends, and no function panics for it.
//!
//! # Pairs
//!
//! The engine gets one base epoch with each rover epoch. The search starts at the first base
//! epoch of the run (at the last one in a backward run) and never goes back.
//!
//! * Without [`RtkOptions::interpolate_base`]: the base epoch that is closest in time. Of two
//!   at the same distance it takes the later one, and in a backward run the earlier one.
//! * With it: the first base epoch whose time is later than the rover time minus 0.025 s (in
//!   a backward run: the first one, from the end, that is before the rover time plus 0.025 s).
//!   When none is left, the engine gets a base epoch without records.
//!
//! KD-PP10: for the first rover epoch of a forward run without interpolation, RTKLIB-EX takes
//! the first base epoch when the rover epoch is not more than 0.025 s after it. This module
//! searches for the closest one there too. The two differ only when the first two base epochs
//! are not more than 0.05 s apart.
//!
//! # Combined runs
//!
//! [`Direction::Combined`] and [`Direction::CombinedKeepFilter`] run a forward pass and then
//! a backward pass, and [`combine`] makes one solution of each epoch, in time order. The
//! observer sees both passes. For the velocity and the check of fixed solutions see
//! [`CombineOptions`].
//!
//! KD-PP1: RTKLIB-EX stops the combination when one of the two passes has no epoch left with at
//! least a single point position, so the other pass loses its later epochs. Here each epoch with
//! a solution in at least one pass is in the result.
//!
//! KD-PP2: in a combined run with east, north, up output, RTKLIB-EX has no base position for
//! a mean of both passes. It keeps that of the last epoch that it took whole from one pass,
//! because only that pass solved it or its status is better. So it writes no line for a mean
//! before the first such epoch, and no line at all when there is none. Here the base position
//! is that of [`PostInput`] for every solution, and no solution is left out for it.
//!
//! # One line for a static run
//!
//! With [`PostOptions::one_solution`], a relative run in the mode [`RtkMode::Static`] or
//! [`RtkMode::StaticStart`] gives one solution. It is the last one, in the order of the run,
//! whose status is as good as that of the one kept before or better: fixed, float, SBAS,
//! DGPS, single. A combined run takes it from its combined list, in time order.
//!
//! KD-PP4: the time of that solution is not its own. It is that of the first epoch that went
//! on to the relative step ([`Rtk::processed_time`]), also when that epoch has no solution,
//! and an earlier time of a solution that replaces the kept one takes its place. In a
//! combined run the first epoch is that of time order, and it counts when one pass got
//! that far; with both, the time is the middle of the two, unless the combined list has a
//! solution of that epoch. As RTKLIB-EX, but for a first epoch that neither pass solves and
//! that has no single point position or no velocity: with dynamics on RTKLIB-EX leaves it
//! out.
//!
//! The other runs take no note of the option. Time marks take their positions from the
//! solutions of the epochs, so the option does not change them.
//!
//! # Time marks
//!
//! Each [`TimeMark`] of [`PostInput::marks`] gives one [`MarkSolution`] in
//! [`PostSolution::marks`], in the order of the run: by the place of the mark, falling in a
//! backward run. Marks of one place keep their order. A mark behind the last epoch comes last,
//! in a backward run first.
//!
//! The position of a mark lies on a straight line, at the time of the mark, through two
//! solutions: that of the epoch behind the mark and the one that the run solved before it,
//! which in a backward run is that of a later epoch. A combined run takes the two from its
//! combined list. The line goes on also outside the two times, as in RTKLIB-EX. The status is
//! the worse one, the number of satellites and the ratio are the smaller ones, the velocity is
//! there when both solutions have one, and every other value is that of the solution before.
//!
//! A mark has no position when the epoch behind it has no solution, when no solution was
//! solved before that one, when there is no epoch behind it, and when the two solutions have
//! the same time.
//!
//! KD-PP15: RTKLIB-EX writes no line for a time mark when no epoch follows it, when the epoch
//! behind it is the first one that the run solves, when its position is above the deviation
//! limit, for output as east, north and up, and in a combined run for many epochs without a
//! solution, and it writes no position line for a mark in a static run with one line. In a
//! relative run in one direction with a fixed base and without `out-outsingle`, an epoch
//! with a single point position but no relative solution takes away two more lines: that of
//! a mark right before it, and that of a mark right before the next solved epoch. Here each
//! mark of the input has one result, with a position or without one.
//!
//! # Memory
//!
//! [`process`] does not copy the input lists. It reserves room for one [`Solution`] for
//! each rover epoch, about 300 bytes each: about 26 MB for a day at 1 Hz, 0.9 MB at 30 s. A
//! combined run holds the lists of both passes and the combined list, about three times
//! that. Each solution also has the index of its epoch (8 bytes on a 64-bit target), and
//! each time mark has a result of about the size of a solution.
//!
//! # Stop
//!
//! The observer gives [`ControlFlow::Break`] to stop. [`PostSolution::stopped`] is then `true`
//! and [`PostSolution::solutions`] holds the solutions up to and with the last observed
//! epoch. A combined run that is stopped gives no solution, as RTKLIB-EX.
//! [`PostSolution::marks`] then holds the marks whose epoch behind them was observed, and
//! none of a combined run.
//!
//! # Example
//!
//! Single point solutions of two epochs without records. Such an epoch has no solution, and
//! the observer sees why:
//!
//! ```
//! use core::ops::ControlFlow;
//! use rtklib2_core::ephemeris::Navigation;
//! use rtklib2_core::obs::ObsEpoch;
//! use rtklib2_core::post::{PostInput, PostOptions, process};
//! use rtklib2_core::spp::SppOptions;
//! use rtklib2_core::time::Time;
//!
//! let epoch = |seconds| -> Result<ObsEpoch, rtklib2_core::Error> {
//!     Ok(ObsEpoch {
//!         time: Time::from_gps_week(2300, seconds)?,
//!         satellites: Vec::new(),
//!         code_selection: None,
//!     })
//! };
//! let rover = [epoch(0.0)?, epoch(30.0)?];
//! let navigation = Navigation::new(Vec::new(), None);
//! let options = PostOptions::single(SppOptions::default());
//! let mut failed = 0;
//! let result = process(
//!     &PostInput::single(&rover, &navigation),
//!     &options,
//!     &mut |step| {
//!         if step.solution.is_err() {
//!             failed += 1;
//!         }
//!         ControlFlow::Continue(())
//!     },
//! )?;
//! assert_eq!(failed, 2);
//! assert!(result.solutions.is_empty() && !result.stopped);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```
//!
//! [`RtkOptions::interpolate_base`]: crate::rtk::RtkOptions::interpolate_base

mod combine;
mod marks;
mod one;
mod pairs;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ops::ControlFlow;

use crate::Error;
use crate::coord::EcefPosition;
use crate::ephemeris::Navigation;
use crate::obs::{ObsEpoch, TimeMark};
use crate::rtk::{Rtk, RtkMode, RtkOptions};
use crate::spp::{Solution, Spp, SppOptions, SppSatellite};
use crate::time::Time;
pub use combine::{CombineOptions, combine};
use combine::{Origin, merge};
pub use marks::MarkSolution;
use marks::solve_marks;
use one::{combined_start, one_solution};
use pairs::Pairing;

/// The mean of the single point positions of one receiver (ECEF, m), for a receiver whose
/// position is not known, for example the base station.
///
/// Only the epochs at whole seconds of GPS time (within 0.025 s) are solved, in the order
/// of the list, by one [`Spp`] engine with `options`. An epoch without a solution is left
/// out. The result is the plain mean of the ECEF values, or `None` when no epoch has a
/// solution. It has the error of single point positioning.
pub fn mean_position(
    epochs: &[ObsEpoch],
    navigation: &Navigation,
    options: &SppOptions,
) -> Option<EcefPosition> {
    let mut spp = Spp::new(options.clone());
    let mut sum = [0.0; 3];
    let mut count = 0_u32;
    for epoch in epochs.iter().filter(|epoch| at_whole_second(epoch)) {
        if let Ok(solution) = spp.solve(epoch, navigation) {
            for (total, value) in sum.iter_mut().zip(solution.position.into_array()) {
                *total += value;
            }
            count += 1;
        }
    }
    (count > 0).then(|| EcefPosition::from_raw(sum.map(|total| total / f64::from(count))))
}

/// Whether the time of an epoch is a whole second of GPS time.
fn at_whole_second(epoch: &ObsEpoch) -> bool {
    let (_, seconds_of_week) = epoch.time.to_gps_week();
    (seconds_of_week + DTTOL) % 1.0 <= 2.0 * DTTOL
}

/// Tolerance of a time difference (s), RTKLIB-EX value. The slip detection of the RTK engine
/// has the same value.
const DTTOL: f64 = 0.025;

/// The order in which [`process`] takes the rover epochs.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// From the first epoch to the last one.
    #[default]
    Forward,
    /// From the last epoch to the first one. The solutions then go back in time.
    Backward,
    /// Forward, then backward with a new filter; both combined.
    Combined,
    /// As [`Direction::Combined`], but the backward pass goes on with the filter of the
    /// forward pass.
    CombinedKeepFilter,
}

/// The engine of a run, with its options.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub enum PostMethod {
    /// Single point positions of the rover ([`Spp`]). The base is not used and the run is
    /// always forward, as in RTKLIB-EX.
    Single(Box<SppOptions>),
    /// Positions of the rover relative to the base ([`Rtk`]). The mode
    /// [`RtkMode::Fixed`] takes the known rover position from
    /// [`RtkOptions::rover_position`]; [`PostInput::base_position`] stays that of the base.
    Relative(Box<RtkOptions>),
}

/// The options of [`process`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct PostOptions {
    /// The engine and its options.
    pub method: PostMethod,
    /// The order of the rover epochs.
    pub direction: Direction,
    /// Gives one solution of a static run in place of one for each epoch (see the module
    /// documentation). A relative run in the mode static or static start only; every other
    /// run takes no note of it.
    pub one_solution: bool,
}

impl PostOptions {
    /// Options for a single point run.
    pub fn single(options: SppOptions) -> PostOptions {
        PostOptions::new(PostMethod::Single(Box::new(options)))
    }

    /// Options for a forward relative (RTK) run.
    pub fn relative(options: RtkOptions) -> PostOptions {
        PostOptions::new(PostMethod::Relative(Box::new(options)))
    }

    /// Options for a forward run with `method`.
    pub fn new(method: PostMethod) -> PostOptions {
        PostOptions {
            method,
            direction: Direction::Forward,
            one_solution: false,
        }
    }
}

/// The data of a run, borrowed from the caller.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct PostInput<'a> {
    /// The rover epochs, in time order.
    pub rover: &'a [ObsEpoch],
    /// The base epochs, in time order. Not used by [`PostMethod::Single`].
    pub base: &'a [ObsEpoch],
    /// The ECEF position of the base (m): of its station mark when the options have an
    /// antenna delta or a phase center for it. Not used by [`PostMethod::Single`].
    pub base_position: EcefPosition,
    /// The navigation data.
    pub navigation: &'a Navigation,
    /// The time marks of the rover: [`TimeMark::epoch`] is an index into
    /// [`PostInput::rover`]. Empty from both constructors.
    pub marks: &'a [TimeMark],
}

impl<'a> PostInput<'a> {
    /// The input of a single point run.
    pub fn single(rover: &'a [ObsEpoch], navigation: &'a Navigation) -> PostInput<'a> {
        PostInput::relative(rover, &[], EcefPosition::from_raw([0.0; 3]), navigation)
    }

    /// The input of a relative (RTK) run.
    pub fn relative(
        rover: &'a [ObsEpoch],
        base: &'a [ObsEpoch],
        base_position: EcefPosition,
        navigation: &'a Navigation,
    ) -> PostInput<'a> {
        PostInput {
            rover,
            base,
            base_position,
            navigation,
            marks: &[],
        }
    }
}

/// The direction of a pass over the rover epochs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostPass {
    /// From the first epoch to the last one.
    Forward,
    /// From the last epoch to the first one.
    Backward,
}

/// What the observer of [`process`] sees after each rover epoch, solved or not.
#[non_exhaustive]
pub struct PostStep<'a> {
    /// The direction of the pass.
    pub pass: PostPass,
    /// The index of the epoch in [`PostInput::rover`].
    pub index: usize,
    /// The solution, or why the epoch has none.
    pub solution: Result<&'a Solution, &'a Error>,
    /// The engine after this epoch, for its events and states; `None` for a single point run.
    pub rtk: Option<&'a Rtk>,
    /// The base epoch that the engine got with this rover epoch (see "Pairs" of the module
    /// documentation); `None` for a single point run and when the engine got an epoch
    /// without records.
    pub base: Option<&'a ObsEpoch>,
    /// The satellites of the solution of a single point run, as
    /// [`Spp::solve_with_satellites`] gives them. Empty for a relative run and for an epoch
    /// without a solution.
    pub satellites: &'a [SppSatellite],
}

/// The result of [`process`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PostSolution {
    /// The solutions in the order of the pass, of a combined run in time order. An epoch
    /// without a solution has no entry.
    pub solutions: Vec<Solution>,
    /// The index in [`PostInput::rover`] of the epoch of each solution, in the order of
    /// [`PostSolution::solutions`]. Empty for the one line of a static run
    /// ([`PostOptions::one_solution`]), which stands for the whole run.
    pub epochs: Vec<usize>,
    /// One result for each time mark of the input (see the module documentation).
    pub marks: Vec<MarkSolution>,
    /// Whether the observer stopped the run.
    pub stopped: bool,
}

impl PostSolution {
    /// The result of a combined run that the observer stopped.
    fn stopped_without_solutions() -> PostSolution {
        PostSolution {
            solutions: Vec::new(),
            epochs: Vec::new(),
            marks: Vec::new(),
            stopped: true,
        }
    }
}

/// What one pass over the rover epochs gave.
struct PassResult {
    /// The solutions in the order of the pass.
    solutions: Vec<Solution>,
    /// The index of the rover epoch of each solution.
    epochs: Vec<usize>,
    /// The number of epochs that the observer saw.
    observed: usize,
    /// The index and the time of the first epoch of the pass that went on to the relative
    /// step, and of the last one.
    first: Option<(usize, Time)>,
    last: Option<(usize, Time)>,
    /// Whether the observer stopped the pass.
    stopped: bool,
}

/// What an engine gave for one rover epoch: the solution with the satellites of a single
/// point solution, and the base epoch of the pair.
type Answer<'a> = (
    Result<(Solution, Vec<SppSatellite>), Error>,
    Option<&'a ObsEpoch>,
);

/// The engine of a run.
enum Engine<'a> {
    Single(Box<Spp>),
    Relative {
        rtk: Box<Rtk>,
        pairing: Pairing<'a>,
        position: EcefPosition,
    },
}

impl<'a> Engine<'a> {
    /// Solves one rover epoch. The satellites are those of a single point solution, the base
    /// epoch is that of the pair.
    fn solve(&mut self, rover: &ObsEpoch, navigation: &Navigation) -> Answer<'a> {
        match self {
            Engine::Single(spp) => (spp.solve_with_satellites(rover, navigation), None),
            Engine::Relative {
                rtk,
                pairing,
                position,
            } => {
                // With no base epoch left, the engine gets an epoch without records.
                let none;
                let paired = pairing.next_base(rover.time);
                let base = match paired {
                    Some(base) => base,
                    None => {
                        none = ObsEpoch {
                            time: rover.time,
                            satellites: Vec::new(),
                            code_selection: None,
                        };
                        &none
                    }
                };
                let solution = rtk.solve(rover, base, position, navigation);
                (solution.map(|solution| (solution, Vec::new())), paired)
            }
        }
    }

    /// Drops the state of the RTK filter.
    fn new_filter(&mut self, options: &RtkOptions) -> Result<(), Error> {
        if let Engine::Relative { rtk, .. } = self {
            **rtk = Rtk::new(options.clone())?;
        }
        Ok(())
    }

    /// Starts the search for base epochs at the end of `base`, for a backward pass.
    fn turn_back(&mut self, base: &'a [ObsEpoch], interpolate: bool) {
        if let Engine::Relative { pairing, .. } = self {
            *pairing = Pairing::new(base, interpolate, true);
        }
    }

    /// One pass over the rover epochs.
    fn run(
        &mut self,
        pass: PostPass,
        input: &PostInput<'_>,
        observer: &mut dyn FnMut(&PostStep<'_>) -> ControlFlow<()>,
    ) -> PassResult {
        let mut result = PassResult {
            solutions: Vec::with_capacity(input.rover.len()),
            epochs: Vec::with_capacity(input.rover.len()),
            observed: 0,
            first: None,
            last: None,
            stopped: false,
        };
        for step in 0..input.rover.len() {
            let index = match pass {
                PostPass::Forward => step,
                PostPass::Backward => input.rover.len() - 1 - step,
            };
            let (answer, base) = self.solve(&input.rover[index], input.navigation);
            let (solved, satellites) = match answer {
                Ok((solution, satellites)) => (Ok(solution), satellites),
                Err(error) => (Err(error), Vec::new()),
            };
            let flow = observer(&PostStep {
                pass,
                index,
                solution: solved.as_ref(),
                rtk: self.rtk(),
                satellites: &satellites,
                base,
            });
            result.observed += 1;
            if let Some(time) = self.rtk().and_then(Rtk::processed_time) {
                result.first.get_or_insert((index, time));
                result.last = Some((index, time));
            }
            if let Ok(solution) = solved {
                result.solutions.push(solution);
                result.epochs.push(index);
            }
            if flow.is_break() {
                result.stopped = true;
                break;
            }
        }
        result
    }

    fn rtk(&self) -> Option<&Rtk> {
        match self {
            Engine::Single(_) => None,
            Engine::Relative { rtk, .. } => Some(rtk),
        }
    }
}

/// How a combined run with these options takes its pairs. The mode is that of the options,
/// also when a static start turns the engine to kinematic.
fn combine_options(options: &RtkOptions) -> CombineOptions {
    CombineOptions {
        check_fixed: options.mode == RtkMode::Kinematic,
        velocity: options.dynamics,
    }
}

/// Solves all rover epochs of `input` and gives the solutions.
///
/// The observer is called once for each rover epoch, in the order of the pass, also for an
/// epoch without a solution. An epoch without a solution is no error of the run.
///
/// Gives the error of [`Rtk::new`] when the options of a relative run are not valid.
pub fn process(
    input: &PostInput<'_>,
    options: &PostOptions,
    observer: &mut dyn FnMut(&PostStep<'_>) -> ControlFlow<()>,
) -> Result<PostSolution, Error> {
    let (mut engine, direction) = match &options.method {
        PostMethod::Single(spp) => {
            let engine = Engine::Single(Box::new(Spp::new(SppOptions::clone(spp))));
            (engine, Direction::Forward)
        }
        PostMethod::Relative(rtk) => {
            let backward = options.direction == Direction::Backward;
            let engine = Engine::Relative {
                pairing: Pairing::new(input.base, rtk.interpolate_base, backward),
                rtk: Box::new(Rtk::new(RtkOptions::clone(rtk))?),
                position: input.base_position,
            };
            (engine, options.direction)
        }
    };
    let first = match direction {
        Direction::Backward => PostPass::Backward,
        _ => PostPass::Forward,
    };
    let pass = engine.run(first, input, observer);
    let one_line = options.one_solution
        && matches!(&options.method, PostMethod::Relative(rtk)
            if matches!(rtk.mode, RtkMode::Static | RtkMode::StaticStart));
    let keep_filter = direction == Direction::CombinedKeepFilter;
    let combined = keep_filter || direction == Direction::Combined;
    let length = input.rover.len();
    if !combined {
        let backward = first == PostPass::Backward;
        // A stopped pass gives the marks of the epochs that it saw.
        let marks = solve_marks(
            input.marks,
            length,
            &pass.solutions,
            &pass.epochs,
            backward,
            |place| {
                let seen = if backward {
                    place < length && place + pass.observed >= length
                } else {
                    place < pass.observed
                };
                !pass.stopped || seen
            },
        );
        let (solutions, epochs) = if one_line {
            let start = pass.first.map(|(_, time)| time);
            (one_solution(pass.solutions, start), Vec::new())
        } else {
            (pass.solutions, pass.epochs)
        };
        return Ok(PostSolution {
            solutions,
            epochs,
            marks,
            stopped: pass.stopped,
        });
    }
    // A single point run is forward, so a combined run has the options of the RTK engine.
    let (PostMethod::Relative(rtk), false) = (&options.method, pass.stopped) else {
        return Ok(PostSolution::stopped_without_solutions());
    };
    if !keep_filter {
        engine.new_filter(rtk)?;
    }
    engine.turn_back(input.base, rtk.interpolate_base);
    let mut backward = engine.run(PostPass::Backward, input, observer);
    if backward.stopped {
        return Ok(PostSolution::stopped_without_solutions());
    }
    backward.solutions.reverse();
    backward.epochs.reverse();
    let mut solutions = Vec::with_capacity(length);
    let mut epochs = Vec::with_capacity(length);
    merge(
        &pass.solutions,
        &backward.solutions,
        &combine_options(rtk),
        |solution, origin| {
            solutions.push(solution);
            epochs.push(match origin {
                Origin::Forward(index) => pass.epochs[index],
                Origin::Backward(index) => backward.epochs[index],
            });
        },
    );
    let marks = solve_marks(input.marks, length, &solutions, &epochs, false, |_| true);
    if one_line {
        let start = combined_start(pass.first, backward.last, epochs.first().copied());
        solutions = one_solution(solutions, start);
        epochs.clear();
    }
    Ok(PostSolution {
        solutions,
        epochs,
        marks,
        stopped: false,
    })
}

#[cfg(test)]
mod tests;
