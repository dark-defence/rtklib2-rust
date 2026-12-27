// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! A live RTK session: rover data of a u-blox receiver and base data in RTCM 3.
//!
//! The session takes the data of both receivers as they come. For each rover epoch it
//! gives the result of the RTK engine ([`Rtk`](rtklib2_core::rtk::Rtk)): a [`Solution`], or the typed reason why
//! there is none. The session does no input or output itself. It has no thread and reads
//! no clock: the caller reads the ports and pushes the data.

use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::LiveNavigationError;
use rtklib2_core::rtk::RtkOptions;
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::StationInfo;

use crate::session::SessionStats;

#[cfg(doc)]
use rtklib2_core::rtk::Rtk;

/// Where the session takes the position of the base from.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BasePosition {
    /// From the station messages 1005 and 1006 of the base stream, without the antenna
    /// height. A position counts only when its norm is above half the radius of the earth.
    #[default]
    Stream,
    /// This position. Station messages do not change it. The value is not checked here:
    /// a position that is not set gives [`Error::BasePositionUnknown`] for each epoch.
    Fixed(EcefPosition),
}

/// Which navigation data the session uses.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationSource {
    /// Those of the rover and of the base.
    #[default]
    All,
    /// Those of the rover only.
    Rover,
}

/// Options of an [`RtkSession`].
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RtkSessionOptions {
    /// The options of the RTK engine.
    pub rtk: RtkOptions,
    /// Where the base position comes from.
    pub base_position: BasePosition,
    /// Which navigation data are used.
    pub navigation: NavigationSource,
}

/// One result of the session. The events come in the order of the frames.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an event is moved once to the caller; a Box would add one allocation per epoch"
)]
pub enum RtkSessionEvent {
    /// A navigation decoder gave a new ephemeris record of this satellite.
    Ephemeris {
        /// The satellite of the record.
        satellite: Satellite,
    },
    /// New Klobuchar values of GPS replaced the old ones.
    Klobuchar,
    /// New Klobuchar values of QZSS replaced the old ones.
    QzssKlobuchar,
    /// The station data of the base changed.
    BaseStation {
        /// The station data now.
        station: StationInfo,
    },
    /// A base epoch is complete. It is used for the next rover epochs.
    BaseEpoch {
        /// The time of the base epoch.
        time: Time,
        /// The number of satellite records in it.
        satellites: usize,
    },
    /// One rover epoch: its time and the result of [`Rtk::solve`].
    Epoch {
        /// The time of the rover epoch.
        time: Time,
        /// The solution, or the reason why the epoch gives none.
        result: Result<Solution, Error>,
        /// The time of the base epoch that the engine got; `None` without base data.
        base: Option<Time>,
    },
    /// Terminal navigation failure. Start a new session to resume calculation.
    Stopped {
        /// Why calculation stopped. This is separate from ordinary solve errors.
        error: LiveNavigationError,
    },
}

/// Counters of an [`RtkSession`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtkSessionStats {
    /// Counters of the rover input.
    pub rover: SessionStats,
}
