// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! A live RTK session: rover data of a u-blox receiver and base data in RTCM 3.
//!
//! [`RtkSession`] takes the data of both receivers as they come. For each rover epoch it
//! gives the result of the RTK engine ([`Rtk`]): a [`Solution`], or the typed reason why
//! there is none. The session does no input or output itself. It has no thread and reads
//! no clock: the caller reads the ports and pushes the data.

use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{LiveNavigationError, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Solution, Spp};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::StationInfo;
use rtklib2_formats::ubx::Frame;

use crate::rover_input::{FEED_LIMIT, NavStore, Stored, UbxInput};
use crate::session::SessionStats;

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

/// A live RTK session. See the module documentation.
///
/// A clone is independent: what one of the two takes does not reach the other.
#[derive(Clone, Debug)]
pub struct RtkSession {
    options: RtkSessionOptions,
    rover: UbxInput,
    navigation: NavStore,
    /// Only tells which satellite states an epoch asks for; it never solves.
    selection: Spp,
    rtk: Rtk,
}

impl RtkSession {
    /// A session with no data.
    ///
    /// # Errors
    ///
    /// The error of [`Rtk::new`] for `options.rtk`.
    pub fn new(options: RtkSessionOptions) -> Result<RtkSession, Error> {
        let rtk = Rtk::new(options.rtk.clone())?;
        Ok(RtkSession {
            selection: Spp::new(options.rtk.single_point_options()),
            rover: UbxInput::new(),
            navigation: NavStore::new(),
            rtk,
            options,
        })
    }

    /// The options of the session.
    pub fn options(&self) -> &RtkSessionOptions {
        &self.options
    }

    /// Takes bytes of the rover receiver and appends the events of the frames that are
    /// complete now to `out`; `out` is not cleared. The result does not depend on how the
    /// stream is split into pieces.
    pub fn push_rover_bytes(&mut self, bytes: &[u8], out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for piece in bytes.chunks(FEED_LIMIT) {
            self.rover.push(piece);
            while let Some(frame) = self.rover.next_frame() {
                self.push_rover_frame(&frame, out);
                if self.stopped().is_some() {
                    return;
                }
            }
        }
    }

    /// Takes one frame of the rover receiver. For a caller that cuts the frames itself.
    pub fn push_rover_frame(&mut self, frame: &Frame, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for event in self.rover.decode(frame) {
            self.push_rover_event(event, out);
        }
    }

    /// Takes one decoded result of the rover receiver, of any receiver format. An epoch is
    /// solved at once and navigation data go into the store. Every other kind is ignored.
    pub fn push_rover_event(&mut self, event: RawEvent, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        match event {
            RawEvent::Epoch(epoch) => self.solve_epoch(epoch, out),
            RawEvent::Navigation(event) => self.apply_nav_event(event, out),
            // `RawEvent` is `#[non_exhaustive]` and lives in another crate.
            _ => {}
        }
    }

    /// The navigation data that the session holds. It stays readable after a stop.
    pub fn navigation(&self) -> &Navigation {
        self.navigation.navigation()
    }

    /// The position of the base that the next rover epoch gets.
    pub fn base_position(&self) -> Option<EcefPosition> {
        match self.options.base_position {
            BasePosition::Fixed(position) => Some(position),
            BasePosition::Stream => None,
        }
    }

    /// The engine, for its views of the last epoch.
    pub fn rtk(&self) -> &Rtk {
        &self.rtk
    }

    /// Terminal failure, if calculation stopped. A new session is required to resume.
    pub fn stopped(&self) -> Option<LiveNavigationError> {
        self.navigation.stopped()
    }

    /// The counters of the session.
    pub fn stats(&self) -> RtkSessionStats {
        RtkSessionStats {
            rover: self.rover.stats(),
        }
    }

    fn apply_nav_event(&mut self, event: NavEvent, out: &mut Vec<RtkSessionEvent>) {
        match self.navigation.store_nav_event(event) {
            Ok(Some(Stored::Ephemeris(satellite))) => {
                out.push(RtkSessionEvent::Ephemeris { satellite });
            }
            Ok(Some(Stored::Klobuchar)) => out.push(RtkSessionEvent::Klobuchar),
            Ok(Some(Stored::QzssKlobuchar)) => out.push(RtkSessionEvent::QzssKlobuchar),
            Ok(None) => {}
            Err(error) => out.push(RtkSessionEvent::Stopped { error }),
        }
    }

    /// Solves one rover epoch with what the session holds now.
    fn solve_epoch(&mut self, epoch: ObsEpoch, out: &mut Vec<RtkSessionEvent>) {
        let satellites = self.selection.state_satellites(&epoch);
        if let Err(error) = self.navigation.set_epoch(epoch.time, satellites) {
            out.push(RtkSessionEvent::Stopped { error });
            return;
        }
        let base = ObsEpoch {
            time: epoch.time,
            satellites: Vec::new(),
            code_selection: None,
        };
        let position = self
            .base_position()
            .unwrap_or_else(|| EcefPosition::from_raw([0.0; 3]));
        let result = self
            .rtk
            .solve(&epoch, &base, &position, self.navigation.navigation());
        out.push(RtkSessionEvent::Epoch {
            time: epoch.time,
            result,
            base: None,
        });
    }
}
