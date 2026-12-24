//! Where the satellites of a receiver stand in space.
//!
//! A satellite with a broadcast record for the time stands where the record says. Without
//! one it stands on the ray of the azimuth and elevation that the receiver reports, at
//! the mean radius of its orbit.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: nothing here prints or logs them.

use rtklib2_core::coord::{EcefPosition, EnuVector, ecef_to_geodetic, enu_to_ecef};
use rtklib2_core::sat::Satellite;
use rtklib2_formats::ubx::nav_sat::NavSat;

#[cfg(test)]
pub(crate) mod tests;

/// `gnssId` of UBX (u-blox interface description, 1.5.2).
const GNSS_GPS: u8 = 0;
/// See [`GNSS_GPS`].
const GNSS_SBAS: u8 = 1;
/// See [`GNSS_GPS`].
const GNSS_GALILEO: u8 = 2;
/// See [`GNSS_GPS`].
const GNSS_BEIDOU: u8 = 3;
/// See [`GNSS_GPS`].
const GNSS_QZSS: u8 = 5;
/// See [`GNSS_GPS`].
const GNSS_GLONASS: u8 = 6;
/// See [`GNSS_GPS`].
const GNSS_NAVIC: u8 = 7;

/// The orbit radius of GPS (m): IS-GPS-200.
const GPS_RADIUS_M: f64 = 26_559_710.0;

/// The orbit radius of Galileo (m): Galileo OS SIS ICD 2.1, table 1.
const GALILEO_RADIUS_M: f64 = 29_600_000.0;

/// The mean orbit radius of GLONASS (m). The stored broadcast records of the tests give
/// 25,464 to 25,524 km.
pub(crate) const GLONASS_RADIUS_M: f64 = 25_510_000.0;

/// The mean orbit radius of the BeiDou satellites in medium orbits (m), from the stored
/// broadcast records of the tests.
const BEIDOU_MEDIUM_RADIUS_M: f64 = 27_906_000.0;

/// The radius of an orbit of one turn in a day of the Earth (m), by Kepler's law with the
/// gravity constant and the rotation rate of the Earth: the geostationary and the
/// inclined satellites of SBAS, QZSS, NavIC and BeiDou.
const DAY_ORBIT_RADIUS_M: f64 = 42_164_000.0;

/// The id of one satellite as UBX-NAV-SAT gives it: a satellite that the library does
/// not number has a key too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SatelliteKey {
    pub(crate) gnss_id: u8,
    pub(crate) sv_id: u8,
}

/// One satellite that the receiver sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) key: SatelliteKey,
    pub(crate) satellite: Option<Satellite>,
    pub(crate) cno_dbhz: u8,
    pub(crate) used: bool,
    /// Azimuth and elevation (deg).
    pub(crate) angles: Option<(i16, i8)>,
}

/// The satellites of `sat` that have a signal or that the receiver uses, in the order of
/// the message.
pub(crate) fn entries(sat: &NavSat) -> Vec<Entry> {
    sat.satellites
        .iter()
        .filter(|info| info.cno_dbhz > 0 || info.used)
        .map(|info| Entry {
            key: SatelliteKey {
                gnss_id: info.gnss_id,
                sv_id: info.sv_id,
            },
            satellite: info.satellite,
            cno_dbhz: info.cno_dbhz,
            used: info.used,
            angles: info.azimuth_deg.zip(info.elevation_deg),
        })
        .collect()
}

/// The mean orbit radius of the satellite of `key` (m); `None` for an unknown system.
pub(crate) fn mean_radius(key: SatelliteKey) -> Option<f64> {
    Some(match key.gnss_id {
        GNSS_GPS => GPS_RADIUS_M,
        GNSS_GALILEO => GALILEO_RADIUS_M,
        GNSS_GLONASS => GLONASS_RADIUS_M,
        // In April 2026 BeiDou gave new numbers to some satellites (IGS mail messages
        // 8689 to 8692). Recordings from before have 24-hour satellites with other
        // numbers, 13, 16 and 38 to 40, which then stand too near without orbit data.
        GNSS_BEIDOU if matches!(key.sv_id, 1..=10 | 59..=63) => DAY_ORBIT_RADIUS_M,
        GNSS_BEIDOU => BEIDOU_MEDIUM_RADIUS_M,
        GNSS_SBAS | GNSS_QZSS | GNSS_NAVIC => DAY_ORBIT_RADIUS_M,
        _ => return None,
    })
}

/// Where the place of a satellite comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceFrom {
    /// The angles of the receiver and a mean radius.
    Angles,
}

/// The place of a satellite in ECEF (m).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) ecef: [f64; 3],
    pub(crate) from: PlaceFrom,
}

/// The point of the ray from `receiver` (ECEF, m) at `azimuth_deg` and `elevation_deg`
/// that is `radius_m` from the middle of the Earth. `None` when the ray does not reach
/// that radius.
fn point_on_ray(
    receiver: [f64; 3],
    azimuth_deg: f64,
    elevation_deg: f64,
    radius_m: f64,
) -> Option<[f64; 3]> {
    let (sin_az, cos_az) = azimuth_deg.to_radians().sin_cos();
    let (sin_el, cos_el) = elevation_deg.to_radians().sin_cos();
    let ray = EnuVector::from_raw([cos_el * sin_az, cos_el * cos_az, sin_el]);
    let place = ecef_to_geodetic(&EcefPosition::from_raw(receiver));
    let d = enu_to_ecef(&place, &ray).into_array();
    // |receiver + t d| = radius_m with |d| = 1.
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let b = dot(receiver, d);
    let c = dot(receiver, receiver) - radius_m * radius_m;
    let t = -b + (b * b - c).sqrt();
    (t > 0.0).then(|| std::array::from_fn(|i| receiver[i] + t * d[i]))
}

/// The place by the angles of `entry` as seen from `receiver`.
fn place_by_angles(entry: &Entry, receiver: [f64; 3]) -> Option<Place> {
    let (azimuth, elevation) = entry.angles?;
    let radius = mean_radius(entry.key)?;
    let ecef = point_on_ray(receiver, azimuth.into(), elevation.into(), radius)?;
    Some(Place {
        ecef,
        from: PlaceFrom::Angles,
    })
}
