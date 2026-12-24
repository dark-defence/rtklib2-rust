// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Post-processing: solve all epochs of a rover, and of a base, that are in memory.

mod pairs;

use alloc::vec::Vec;
use core::ops::ControlFlow;

use crate::Error;
use crate::coord::EcefPosition;
use crate::ephemeris::Navigation;
use crate::obs::ObsEpoch;
use crate::rtk::{Rtk, RtkOptions};
use crate::spp::{Solution, Spp, SppOptions};
use pairs::Pairing;

/// The order in which [`process`] takes the rover epochs.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// From the first epoch to the last one.
    #[default]
    Forward,
    /// From the last epoch to the first one. The solutions then go back in time.
    Backward,
}

/// The engine of a run, with its options.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub enum PostMethod {
    /// Single point positions of the rover ([`Spp`]). The base is not used and the run is
    /// always forward, as in RTKLIB-EX.
    Single(SppOptions),
    /// Positions of the rover relative to the base ([`Rtk`]).
    Relative(RtkOptions),
}

/// The options of [`process`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct PostOptions {
    /// The engine and its options.
    pub method: PostMethod,
    /// The order of the rover epochs.
    pub direction: Direction,
}

impl PostOptions {
    /// Options for a forward run with `method`.
    pub fn new(method: PostMethod) -> PostOptions {
        PostOptions {
            method,
            direction: Direction::Forward,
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
    /// The ECEF position of the base antenna (m). Not used by [`PostMethod::Single`].
    pub base_position: EcefPosition,
    /// The navigation data.
    pub navigation: &'a Navigation,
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
}

/// The result of [`process`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PostSolution {
    /// The solutions in the order of the pass. An epoch without a solution has no entry.
    pub solutions: Vec<Solution>,
    /// Whether the observer stopped the run.
    pub stopped: bool,
}

/// The engine of one pass.
enum Engine<'a> {
    Single(Spp),
    Relative {
        rtk: Rtk,
        pairing: Pairing<'a>,
        position: EcefPosition,
    },
}

impl Engine<'_> {
    /// Solves one rover epoch.
    fn solve(&mut self, rover: &ObsEpoch, navigation: &Navigation) -> Result<Solution, Error> {
        match self {
            Engine::Single(spp) => spp.solve(rover, navigation),
            Engine::Relative {
                rtk,
                pairing,
                position,
            } => {
                // With no base epoch left, the engine gets an epoch without records.
                let none;
                let base = match pairing.next_base(rover.time) {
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
                rtk.solve(rover, base, position, navigation)
            }
        }
    }

    fn rtk(&self) -> Option<&Rtk> {
        match self {
            Engine::Single(_) => None,
            Engine::Relative { rtk, .. } => Some(rtk),
        }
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
        PostMethod::Single(spp) => (Engine::Single(Spp::new(spp.clone())), Direction::Forward),
        PostMethod::Relative(rtk) => {
            let backward = options.direction == Direction::Backward;
            let engine = Engine::Relative {
                pairing: Pairing::new(input.base, rtk.interpolate_base, backward),
                rtk: Rtk::new(rtk.clone())?,
                position: input.base_position,
            };
            (engine, options.direction)
        }
    };
    let pass = match direction {
        Direction::Forward => PostPass::Forward,
        Direction::Backward => PostPass::Backward,
    };
    let mut solutions = Vec::new();
    for step in 0..input.rover.len() {
        let index = match pass {
            PostPass::Forward => step,
            PostPass::Backward => input.rover.len() - 1 - step,
        };
        let result = engine.solve(&input.rover[index], input.navigation);
        let flow = observer(&PostStep {
            pass,
            index,
            solution: result.as_ref(),
            rtk: engine.rtk(),
        });
        if let Ok(solution) = result {
            solutions.push(solution);
        }
        if flow.is_break() {
            return Ok(PostSolution {
                solutions,
                stopped: true,
            });
        }
    }
    Ok(PostSolution {
        solutions,
        stopped: false,
    })
}
