//! Where the satellites of a receiver stand in space.
//!
//! A satellite with a broadcast record for the time stands where the record says. Without
//! one it stands on the ray of the azimuth and elevation that the receiver reports, at
//! the mean radius of its orbit.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: nothing here prints or logs them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use rtklib2_core::coord::{EcefPosition, EnuVector, ecef_to_geodetic, enu_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav_sat::NavSat;

#[cfg_attr(not(test), expect(dead_code, reason = "the window does not read it"))]
pub(crate) mod past;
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

/// The longest time without a new time of the receiver for which its clock runs on.
const CLOCK_LIMIT: Duration = Duration::from_secs(5);

/// How much older than the time of the receiver a record of a recording may be (s): the
/// longest time for which a record holds is 6 hours, and a path reaches one hour back,
/// with room.
const RECORD_AGE_MAX_S: f64 = 8.0 * 3600.0;

/// The same for a live receiver (s): its satellites are shown also as they were up to
/// [`past::PAST_MAX_S`] ago.
const RECORD_AGE_LIVE_S: f64 = past::PAST_MAX_S + RECORD_AGE_MAX_S;

/// The time between two points of a path (s).
const PATH_STEP_S: f64 = 120.0;

/// The steps of a path in each direction: one hour.
const PATH_STEPS: u32 = 30;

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
    /// A broadcast record.
    Orbit,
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

/// Where a satellite was and where it goes, in ECEF (m), by broadcast records. Each list
/// ends at the first step for which no record holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Path {
    /// The place at the time and then each [`PATH_STEP_S`] before it.
    pub(crate) past: Vec<[f64; 3]>,
    /// The places each [`PATH_STEP_S`] after the time.
    pub(crate) ahead: Vec<[f64; 3]>,
}

/// A path that was made, with what it was made for.
#[derive(Clone)]
struct KeptPath {
    /// The week and the minute of the week of the time.
    minute: (i32, u32),
    /// The number of the store of records.
    store: u64,
    path: Path,
}

/// What the window holds about the satellites of one receiver: the time of the receiver
/// and the broadcast records.
#[derive(Clone)]
pub(crate) struct Satellites {
    /// The last time of the receiver, and when it arrived.
    clock: Option<(Time, Instant)>,
    records: Navigation,
    /// How much older than the time of the receiver a record may be (s).
    record_age_s: f64,
    /// The number of the store: each change of the records has a new one.
    store: u64,
    paths: HashMap<SatelliteKey, KeptPath>,
}

impl Satellites {
    pub(crate) fn new() -> Satellites {
        Satellites {
            clock: None,
            records: Navigation::new(Vec::new(), None),
            record_age_s: RECORD_AGE_LIVE_S,
            store: 0,
            paths: HashMap::new(),
        }
    }

    /// Takes `new` in place of its own, and keeps the paths that are made: each holds
    /// its minute and the number of its records, so one that no longer fits is made
    /// again.
    pub(crate) fn replace(&mut self, new: Satellites) {
        let paths = std::mem::take(&mut self.paths);
        *self = Satellites { paths, ..new };
    }

    /// Takes the time of the receiver that arrived at `at`.
    pub(crate) fn on_time(&mut self, time: Time, at: Instant) {
        self.clock = Some((time, at));
    }

    /// Adds these records. Then the records that are older than the age of the store
    /// before the last time of the receiver go; before the first time nothing goes.
    pub(crate) fn on_records(&mut self, records: Navigation) {
        self.records.merge(records);
        self.store += 1;
        let Some((time, _)) = self.clock else {
            return;
        };
        let age = self.record_age_s;
        self.records = records_where(&self.records, |_, reference| time - reference <= age);
    }

    /// The store of a recording keeps records only as long as a moment of it needs:
    /// each kept state of a recording holds a copy of its store.
    pub(crate) fn keep_records_of_a_recording(&mut self) {
        self.record_age_s = RECORD_AGE_MAX_S;
    }

    /// The last time of the receiver.
    pub(crate) fn last_time(&self) -> Option<Time> {
        Some(self.clock?.0)
    }

    /// The time of the receiver at `now`: the last one and the time since it arrived.
    /// `None` before the first one and after [`CLOCK_LIMIT`].
    pub(crate) fn time(&self, now: Instant) -> Option<Time> {
        let (time, at) = self.clock?;
        let since = now.saturating_duration_since(at);
        (since <= CLOCK_LIMIT).then(|| time + since.as_secs_f64())
    }

    /// The time of the receiver at `now`, but not later than at `until`: after a loss of
    /// data it stands still, also while the clock of the receiver goes on.
    pub(crate) fn time_until(&self, now: Instant, until: Instant) -> Option<Time> {
        let (time, at) = self.clock?;
        match at.checked_duration_since(until) {
            Some(later) => Some(time - later.as_secs_f64()),
            None => self.time(now.min(until)),
        }
    }

    /// The place of the satellite of `entry` at `time`: by a broadcast record that holds
    /// for the time, else by its angles from `receiver` (ECEF, m), else none.
    pub(crate) fn place(
        &self,
        entry: &Entry,
        receiver: Option<[f64; 3]>,
        time: Option<Time>,
    ) -> Option<Place> {
        let known = entry.satellite.zip(time);
        match known.and_then(|(satellite, time)| orbit(&self.records, satellite, time)) {
            Some(ecef) => Some(Place {
                ecef,
                from: PlaceFrom::Orbit,
            }),
            None => place_by_angles(entry, receiver?),
        }
    }

    /// The path of the satellite of `entry` around `time`. A path is kept, and made again
    /// in another minute of the time and for changed records.
    pub(crate) fn path(&mut self, entry: &Entry, time: Time) -> &Path {
        let (week, tow) = time.to_gps_week();
        let minute = (week, (tow / 60.0) as u32);
        let store = self.store;
        let kept = self.paths.get(&entry.key);
        if kept.is_none_or(|kept| kept.minute != minute || kept.store != store) {
            #[cfg(test)]
            tests::PATHS_MADE.set(tests::PATHS_MADE.get() + 1);
            let path = self.new_path(entry.satellite, time);
            let kept = KeptPath {
                minute,
                store,
                path,
            };
            self.paths.insert(entry.key, kept);
        }
        &self.paths[&entry.key].path
    }

    /// The path by the records of `satellite` alone: the store is searched once, and
    /// not for each point.
    fn new_path(&self, satellite: Option<Satellite>, time: Time) -> Path {
        let Some(satellite) = satellite else {
            return Path::default();
        };
        let own = records_where(&self.records, |one, _| one == satellite);
        let at = |step: u32| orbit(&own, satellite, time + f64::from(step) * PATH_STEP_S);
        let before = |step: u32| orbit(&own, satellite, time - f64::from(step) * PATH_STEP_S);
        Path {
            past: (0..=PATH_STEPS).map_while(before).collect(),
            ahead: (1..=PATH_STEPS).map_while(at).collect(),
        }
    }
}

/// The place by the broadcast record of `satellite` in `records` that holds at `time`.
fn orbit(records: &Navigation, satellite: Satellite, time: Time) -> Option<[f64; 3]> {
    let state = records.satellite_state(satellite, time, 0.0)?;
    Some(state.position.into_array())
}

/// The records of `all` that pass `test`, which gets the satellite and the reference
/// time of each.
fn records_where(all: &Navigation, test: impl Fn(Satellite, Time) -> bool) -> Navigation {
    let kepler = all
        .ephemerides()
        .iter()
        .filter(|r| test(r.satellite, r.toe));
    let mut found = Navigation::new(kepler.cloned().collect(), all.klobuchar().cloned());
    for record in all.glonass_ephemerides() {
        if test(record.satellite, record.toe) {
            found.insert_glonass(record.clone());
        }
    }
    // The list of the store is sorted already, and stays in its order.
    let sbas = all.sbas_ephemerides().iter();
    let sbas = sbas.filter(|r| test(r.satellite, r.t0));
    found.replace_sbas(sbas.cloned().collect());
    found
}
