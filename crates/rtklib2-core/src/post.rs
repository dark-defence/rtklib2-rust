// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Post-processing: solve all epochs of a rover, and of a base, that are in memory.

mod pairs;

use crate::coord::EcefPosition;
use crate::ephemeris::Navigation;
use crate::obs::ObsEpoch;
use crate::rtk::RtkOptions;
use crate::spp::SppOptions;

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
