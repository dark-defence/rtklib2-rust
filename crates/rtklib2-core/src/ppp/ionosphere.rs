// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The ionosphere of the PPP engine without the combination: the vertical delay of each
//! satellite as a state or the broadcast model, and the delay of a row.

use super::track::Tracks;
use super::{PppIonosphere, PppOptions};
use crate::atmos::{ionospheric_mapping, klobuchar_delay};
use crate::consts::FREQL1;
use crate::coord::{EcefPosition, Geodetic, ecef_to_geodetic};
use crate::ephemeris::Navigation;
use crate::math;
use crate::rtk::slip::{iono_free_slot, slot_frequency};
use crate::rtk::state::{ObsRecord, StateKey, States};
use crate::sat::{Satellite, System};
use crate::time::Time;

/// Initial variance of an ionosphere delay (m^2). This and the other values of this module
/// are RTKLIB-EX values.
const VAR_IONOSPHERE: f64 = 60.0 * 60.0;
/// The standard deviation of the broadcast model is this factor times its delay.
const BROADCAST_ERROR: f64 = 0.5;
/// The process noise of a delay is that of an elevation of at least this (rad).
const NOISE_ELEVATION: f64 = 5.0 * core::f64::consts::PI / 180.0;

/// The satellite that RTKLIB-EX numbers `number` (from 1): GPS, GLONASS, Galileo, QZSS,
/// BeiDou, NavIC and SBAS follow each other.
fn satellite_of_number(number: usize) -> Option<Satellite> {
    let blocks = [
        (System::Gps, 32, 1),
        (System::Glonass, 27, 1),
        (System::Galileo, 36, 1),
        (System::Qzss, 10, 193),
        (System::BeiDou, 50, 1),
        (System::Navic, 14, 1),
        (System::Sbas, 39, 120),
    ];
    let mut index = number.checked_sub(1)?;
    for (system, count, first) in blocks {
        if index < count {
            return Satellite::new(system, u8::try_from(first + index).ok()?).ok();
        }
        index -= count;
    }
    None
}

/// The time update of the delays over `tt` seconds; `rover` is the position of the single
/// point solution.
///
/// A delay is removed after an outage above [`PppOptions::ionosphere_gap`]. A satellite of
/// the records without a delay starts it from the difference of the pseudoranges of the two
/// slots of the combination, divided by the mapping function; the others take their process
/// noise.
pub(super) fn update_ionosphere(
    states: &mut States,
    tracks: &mut Tracks,
    records: &[ObsRecord],
    options: &PppOptions,
    rover: [f64; 3],
    nav: &Navigation,
    tt: f64,
) {
    let key = StateKey::Ionosphere;
    for (satellite, track) in tracks.iter() {
        if states.value(key(*satellite)) != 0.0 && track.outage[0] > options.ionosphere_gap {
            states.init(key(*satellite), 0.0, 0.0);
        }
    }
    let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(rover));
    for (index, record) in records.iter().enumerate() {
        let satellite = record.satellite;
        let azel = tracks.track_mut(satellite).azel.unwrap_or([0.0; 2]);
        // RTKLIB-EX tests the outage of the satellite number `index + 1`, not of the
        // satellite of the record
        let outage = satellite_of_number(index + 1).map_or(0, |s| tracks.outage(s));
        if states.value(key(satellite)) == 0.0 && outage <= options.ionosphere_gap {
            if let Some(delay) = start(record, options, &geodetic, azel, nav) {
                states.init(key(satellite), delay, VAR_IONOSPHERE);
            }
        } else {
            let sine = math::sin(azel[1].max(NOISE_ELEVATION));
            let noise = options.ionosphere_noise / sine;
            states.add_variance(key(satellite), noise * noise * tt.abs());
        }
    }
}

/// The vertical L1 delay (m) from the pseudoranges of a record; `None` where a value is
/// missing or below the signal strength mask.
fn start(
    record: &ObsRecord,
    options: &PppOptions,
    geodetic: &Geodetic,
    azel: [f64; 2],
    nav: &Navigation,
) -> Option<f64> {
    let second = iono_free_slot(options.frequencies, record.satellite.system());
    let masked = |f: usize| {
        let snr = f64::from(record.snr[f].unwrap_or(0.0));
        options.snr_mask_rover && options.snr_mask.rejects(f, azel[1], snr)
    };
    let code = |f: usize| record.pseudorange[f].filter(|p| *p != 0.0);
    if masked(0) || masked(second) {
        return None;
    }
    let f1 = slot_frequency(record, 0, nav).filter(|f| *f != 0.0)?;
    let f2 = slot_frequency(record, second, nav).filter(|f| *f != 0.0)?;
    let (r1, r2) = (FREQL1 / f1, FREQL1 / f2);
    let slant = (code(0)? - code(second)?) / (r1 * r1 - r2 * r2);
    Some(slant / ionospheric_mapping(geodetic, azel[1]))
}

/// The L1 delay of a satellite seen at `azel`: the slant delay (m), its variance and the
/// coefficient of its state.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Slant {
    pub(super) delay: f64,
    pub(super) variance: f64,
    pub(super) partial: Option<(StateKey, f64)>,
}

/// The delay of the model of the options; with [`PppIonosphere::Estimate`] the state of the
/// satellite, `None` without one.
pub(super) fn slant(
    satellite: Satellite,
    time: Time,
    nav: &Navigation,
    geodetic: &Geodetic,
    azel: [f64; 2],
    states: &States,
    options: &PppOptions,
) -> Option<Slant> {
    match options.ionosphere {
        PppIonosphere::Estimate => {
            let key = StateKey::Ionosphere(satellite);
            let vertical = states.value(key);
            if vertical == 0.0 {
                return None;
            }
            let mapping = ionospheric_mapping(geodetic, azel[1]);
            Some(Slant {
                delay: vertical * mapping,
                variance: 0.0,
                partial: Some((key, mapping)),
            })
        }
        PppIonosphere::IonoFree => Some(Slant::default()),
        PppIonosphere::Broadcast => {
            let delay = klobuchar_delay(time, nav.klobuchar(), geodetic, azel[0], azel[1]);
            let error = delay * BROADCAST_ERROR;
            Some(Slant {
                delay,
                variance: error * error,
                partial: None,
            })
        }
    }
}
