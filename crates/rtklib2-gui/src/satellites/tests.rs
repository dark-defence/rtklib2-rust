//! The expected places come from stored output of RTKLIB-EX and from stored public
//! data. Each assert message starts with the id of its check; search the id in this file
//! to find the check.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::rinex::read_nav_file;
use rtklib2_formats::ubx::Message;

use super::*;
use crate::model::Model;
use crate::receivers::ReceiverId;

thread_local! {
    /// How many paths were made in this thread.
    pub(crate) static PATHS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The speed of light (m/s).
const CLIGHT_M_S: f64 = 299_792_458.0;

/// The last satellite number of each system in the trace, in its order: the letter of
/// the system, the number of satellites and the `gnssId` of UBX.
const TRACE_SYSTEMS: [(u32, u8); 5] = [
    (32, GNSS_GPS),
    (27, GNSS_GLONASS),
    (36, GNSS_GALILEO),
    (10, GNSS_QZSS),
    (63, GNSS_BEIDOU),
];

pub(crate) fn testdata(path: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(path)
}

fn text(path: &str) -> String {
    std::fs::read_to_string(testdata(path)).expect("stored file")
}

/// One satellite of one epoch of the stored trace.
pub(crate) struct Traced {
    /// The pseudorange (m).
    pub(crate) pseudorange: f64,
    /// The satellite position in ECEF at the transmission time (m).
    pub(crate) rs: [f64; 3],
}

/// The satellites of the epoch `clock` (`hh:mm:ss`) of the stored trace.
pub(crate) fn traced(clock: &str) -> HashMap<SatelliteKey, Traced> {
    let trace = text("reference/spp_multi_str1_trace.txt");
    let head = format!("3 satposs : teph=2026/10/27 {clock}.000 ");
    let mut lines = trace.lines().skip_while(|line| !line.starts_with(&head));
    lines.next().expect("the epoch is in the trace");
    let mut all = HashMap::new();
    for line in lines.take_while(|line| !line.starts_with("3 satposs")) {
        let Some(rest) = line.strip_prefix("4 satposs:") else {
            continue;
        };
        let (number, rest) = rest.split_once(',').expect("number");
        let mut sv: u32 = number.trim().parse().expect("number");
        let mut gnss_id = None;
        for (count, id) in TRACE_SYSTEMS {
            if sv <= count {
                gnss_id = Some(id);
                break;
            }
            sv -= count;
        }
        let key = SatelliteKey {
            gnss_id: gnss_id.expect("a system of the trace"),
            sv_id: u8::try_from(sv).expect("number"),
        };
        let value = |name: &str| rest.split_once(name).expect("field").1;
        let number = |word: &str| word.parse::<f64>().expect("number");
        let pseudorange = value("pr=").split_whitespace().next().expect("pr");
        let mut rs = value("rs=").split_whitespace();
        all.insert(
            key,
            Traced {
                pseudorange: number(pseudorange),
                rs: std::array::from_fn(|_| number(rs.next().expect("rs"))),
            },
        );
    }
    all
}

/// The library satellite of a key of the trace.
pub(crate) fn satellite_of(key: SatelliteKey) -> Satellite {
    rtklib2_formats::ubx::ids::satellite(key.gnss_id, key.sv_id).expect("a known satellite")
}

/// Azimuth and elevation (deg) that the stored run of RTKLIB-EX gives at 00:07:30.
pub(crate) fn c_angles() -> HashMap<SatelliteKey, (f64, f64)> {
    let by_key: BTreeMap<String, SatelliteKey> = traced("00:07:30")
        .into_keys()
        .map(|key| (satellite_of(key).to_string(), key))
        .collect();
    text("reference/rtk_multi_static.pos.stat")
        .lines()
        .filter(|line| line.starts_with("$SAT,2442,173250.000,"))
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            let number = |i: usize| fields[i].parse::<f64>().expect("number");
            (fields[4] == "1").then(|| (by_key[fields[3]], (number(5), number(6))))
        })
        .collect()
}

/// The position of the receiver: `APPROX POSITION XYZ` of the station file.
pub(crate) fn receiver() -> [f64; 3] {
    let file = text("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let line = file
        .lines()
        .find(|line| line.contains("APPROX POSITION XYZ"))
        .expect("position");
    let mut words = line.split_whitespace();
    std::array::from_fn(|_| words.next().expect("x, y, z").parse().expect("number"))
}

/// The point of [`point_on_ray`], for tests of other modules.
pub(crate) fn ray_point(receiver: [f64; 3], az_deg: f64, el_deg: f64, radius_m: f64) -> [f64; 3] {
    point_on_ray(receiver, az_deg, el_deg, radius_m).expect("the ray reaches the radius")
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn entry(key: SatelliteKey, angles: Option<(i16, i8)>) -> Entry {
    Entry {
        key,
        satellite: rtklib2_formats::ubx::ids::satellite(key.gnss_id, key.sv_id),
        cno_dbhz: 40,
        used: true,
        angles,
    }
}

/// The time `hour:minute:second` (GPS time) of the day of the stored data.
pub(crate) fn at_clock(hour: u8, minute: u8, second: f64) -> Time {
    let day = [2026.0, 10.0, 27.0, hour.into(), minute.into(), second];
    Time::from_calendar(CalendarFields::from_raw(day)).expect("a time of the day")
}

/// The time when the signal of `traced` left the satellite, for the epoch `epoch`.
pub(crate) fn sent_at(epoch: Time, traced: &Traced) -> Time {
    epoch - traced.pseudorange / CLIGHT_M_S
}

/// The records of the stored file.
pub(crate) fn day_records() -> Navigation {
    read_nav_file(testdata("rinex/STR100AUS_R_20263000000_01D_MN.rnx")).expect("records")
}

/// A store with all records of the stored file.
fn loaded() -> Satellites {
    let mut satellites = Satellites::new();
    satellites.on_records(day_records());
    satellites
}

fn key(gnss_id: u8, sv_id: u8) -> SatelliteKey {
    SatelliteKey { gnss_id, sv_id }
}

// The angles of the run have one digit: 0.05 degrees in both at 38,500 km are 48 km.
#[test]
fn a2_the_exact_angles_of_the_stored_run_give_its_places() {
    let receiver = receiver();
    let places = traced("00:07:30");
    let angles = c_angles();
    assert_eq!(angles.len(), 33, "A2 count");
    for (key, (az, el)) in angles {
        let rs = places[&key].rs;
        let radius = distance(rs, [0.0; 3]);
        let off = distance(ray_point(receiver, az, el, radius), rs);
        assert!(off < 50_000.0, "A2 {off}");
    }
}

// The receiver reports whole degrees. The bounds are far above what this gives and far
// below what a wrong radius or a wrong direction gives.
#[test]
fn a3_whole_degrees_and_mean_radii_give_places_near_the_stored_ones() {
    let receiver = receiver();
    let places = traced("00:07:30");
    for (key, (az, el)) in c_angles() {
        let angles = Some((az.round() as i16, el.round() as i8));
        let place = place_by_angles(&entry(key, angles), receiver).expect("A3 place");
        assert_eq!(place.from, PlaceFrom::Angles, "A3");
        let off = distance(place.ecef, places[&key].rs);
        let bound = if key.gnss_id == GNSS_QZSS {
            3_500_000.0
        } else {
            700_000.0
        };
        assert!(off < bound, "A3 system {} {off}", key.gnss_id);
    }
}

// The radius of the first record of each satellite: `a` of a Kepler record, the length
// of the position of a GLONASS record.
#[test]
fn a4_the_mean_radii_agree_with_the_stored_records() {
    let nav = read_nav_file(testdata("rinex/STR100AUS_R_20263000000_01D_MN.rnx")).expect("records");
    let mut radii = BTreeMap::new();
    for record in nav.ephemerides() {
        radii.entry(record.satellite).or_insert(record.a);
    }
    for record in nav.glonass_ephemerides() {
        let radius = distance(record.position.into_array(), [0.0; 3]);
        radii.entry(record.satellite).or_insert(radius);
    }
    let mut near = 0;
    let mut far = Vec::new();
    for (&satellite, &radius) in &radii {
        let system = satellite.system();
        let gnss_id = (0..=GNSS_NAVIC)
            .find(|&id| rtklib2_formats::ubx::ids::system(id) == Some(system))
            .expect("A4 system");
        let sv_id = if gnss_id == GNSS_QZSS {
            satellite.prn() - 192
        } else {
            satellite.prn()
        };
        let mean = mean_radius(key(gnss_id, sv_id)).expect("A4 radius");
        if (mean - radius).abs() <= 0.003 * radius {
            near += 1;
        } else {
            far.push(satellite.to_string());
        }
    }
    assert_eq!(near, 128, "A4 near, far {far:?}");
    assert_eq!(far, ["E14", "E18"], "A4 far: eccentricity 0.17");
    // IS-GPS-200 gravity constant, and the rotation rate of the library.
    let day = (3.986_005e14 / rtklib2_core::consts::OMGE.powi(2)).cbrt();
    assert!((day - DAY_ORBIT_RADIUS_M).abs() < 1_000.0, "A4 {day}");
}

/// A NAV-SAT with these satellites: `gnssId`, `svId`, signal and `used` (u-blox
/// interface description, 3.15.16).
pub(crate) fn nav_sat(satellites: &[(u8, u8, u8, bool)]) -> NavSat {
    let count = u8::try_from(satellites.len()).expect("few");
    let mut payload = vec![0, 0, 0, 0, 1, count, 0, 0];
    for &(gnss_id, sv_id, cno, used) in satellites {
        payload.extend([gnss_id, sv_id, cno, 45, 90, 0, 0, 0]);
        payload.extend(u32::from(used).wrapping_shl(3).to_le_bytes());
    }
    NavSat::from_payload(&payload).expect("made-up message")
}

#[test]
fn a10_satellites_with_a_signal_or_in_use_are_entries() {
    let all = entries(&nav_sat(&[
        (GNSS_GPS, 1, 0, false),
        (GNSS_GPS, 2, 0, true),
        (GNSS_BEIDOU, 55, 30, false),
        (GNSS_GLONASS, 255, 20, false),
        (GNSS_GLONASS, 255, 25, false),
    ]));
    let keys: Vec<SatelliteKey> = all.iter().map(|e| e.key).collect();
    let expected = [
        key(GNSS_GPS, 2),
        key(GNSS_BEIDOU, 55),
        key(GNSS_GLONASS, 255),
        key(GNSS_GLONASS, 255),
    ];
    assert_eq!(keys, expected, "A10");
    assert_eq!(all[0].angles, Some((90, 45)), "A10 angles");
    let medium = mean_radius(all[1].key).expect("A10");
    assert!((medium - DAY_ORBIT_RADIUS_M).abs() > 1e7, "A10 {medium}");
}

// This epoch has no two records at the same distance, so the record of a satellite is the
// one that RTKLIB-EX took.
#[test]
fn a1_broadcast_records_give_the_stored_places() {
    let satellites = loaded();
    let epoch = at_clock(0, 7, 30.0);
    let places = traced("00:07:30");
    assert_eq!(places.len(), 46, "A1 count");
    for (&key, stored) in &places {
        let time = Some(sent_at(epoch, stored));
        let place = satellites
            .place(&entry(key, None), None, time)
            .expect("A1 place");
        assert_eq!(place.from, PlaceFrom::Orbit, "A1");
        let off = distance(place.ecef, stored.rs);
        assert!(off < 1.0, "A1 {} {off}", satellite_of(key));
    }
}

// G13 has a record with the time of ephemeris 02:00:00; a GPS record holds for 7,201 s.
#[test]
fn a7_a_record_holds_only_as_long_as_the_library_takes_it() {
    let g13 = key(GNSS_GPS, 13);
    let toe = at_clock(2, 0, 0.0);
    let record = day_records()
        .ephemerides()
        .iter()
        .find(|r| r.satellite == satellite_of(g13) && r.toe == toe)
        .cloned()
        .expect("A7 record");
    let mut satellites = Satellites::new();
    satellites.on_records(Navigation::new(vec![record], None));
    let entry = entry(g13, Some((10, 45)));
    let from = |second| {
        let time = Some(at_clock(4, 0, second));
        satellites
            .place(&entry, Some(receiver()), time)
            .map(|place| place.from)
    };
    assert_eq!(from(0.0), Some(PlaceFrom::Orbit), "A7");
    assert_eq!(from(2.0), Some(PlaceFrom::Angles), "A7");
}

#[test]
fn a8_the_clock_runs_on_for_five_seconds() {
    let mut satellites = Satellites::new();
    let at = Instant::now();
    let after = |ms| at + Duration::from_millis(ms);
    assert_eq!(satellites.time(at), None, "A8 before the first time");
    let time = at_clock(1, 0, 0.0);
    satellites.on_time(time, at);
    assert_eq!(satellites.time(after(1_500)), Some(time + 1.5), "A8");
    assert_eq!(satellites.time(after(4_900)), Some(time + 4.9), "A8");
    assert_eq!(satellites.time(after(5_100)), None, "A8");
}

#[test]
fn a13_the_time_stands_still_after_the_given_instant() {
    let mut satellites = Satellites::new();
    let at = Instant::now();
    let after = |s| at + Duration::from_secs(s);
    assert_eq!(satellites.time_until(at, at), None, "A13 no time");
    let time = at_clock(1, 0, 0.0);
    satellites.on_time(time, at);
    assert_eq!(
        satellites.time_until(after(2), after(3)),
        Some(time + 2.0),
        "A13"
    );
    assert_eq!(
        satellites.time_until(after(60), after(3)),
        Some(time + 3.0),
        "A13"
    );
    // A time that arrived after the instant: the clock is taken back to it.
    satellites.on_time(time + 60.0, after(60));
    assert_eq!(
        satellites.time_until(after(60), after(3)),
        Some(time + 3.0),
        "A13"
    );
}

#[test]
fn a11_without_a_record_a_place_needs_the_receiver_and_the_angles() {
    let satellites = Satellites::new();
    let time = Some(at_clock(1, 0, 0.0));
    let g13 = key(GNSS_GPS, 13);
    let with_angles = entry(g13, Some((10, 45)));
    assert_eq!(satellites.place(&with_angles, None, time), None, "A11");
    let without = entry(g13, None);
    assert_eq!(
        satellites.place(&without, Some(receiver()), time),
        None,
        "A11"
    );
}

/// The satellites whose list of a path is long enough to reach the stored place at
/// 00:57:30, after each was checked there. The path is made 3,000 s before or after it.
fn paths_that_reach(from_s: f64, pick: fn(&Path) -> Option<[f64; 3]>, id: &str) -> usize {
    let mut satellites = loaded();
    let epoch = at_clock(0, 57, 30.0);
    let places = traced("00:57:30");
    assert_eq!(places.len(), 55, "{id} count");
    let mut reached = 0;
    for (&key, stored) in &places {
        let time = sent_at(epoch, stored) + from_s;
        if let Some(place) = pick(satellites.path(&entry(key, None), time)) {
            let off = distance(place, stored.rs);
            assert!(off < 1.0, "{id} {} {off}", satellite_of(key));
            reached += 1;
        }
    }
    reached
}

#[test]
fn a5_the_paths_pass_the_stored_places() {
    let ahead = paths_that_reach(-3_000.0, |path| path.ahead.get(24).copied(), "A5 ahead");
    assert_eq!(ahead, 49, "A5 ahead");
    let past = paths_that_reach(3_000.0, |path| path.past.get(25).copied(), "A5 past");
    assert_eq!(past, 52, "A5 past");
}

/// The points behind and ahead of the path of `key` at `time`, with a store that holds
/// only the record of the satellite with this time of ephemeris.
fn lengths_with_one_record(key: SatelliteKey, toe: Time, time: Time) -> (usize, usize) {
    let all = day_records();
    let satellite = satellite_of(key);
    let kepler = all
        .ephemerides()
        .iter()
        .find(|r| r.satellite == satellite && r.toe == toe);
    let mut one = Navigation::new(kepler.cloned().into_iter().collect(), None);
    let glonass = all
        .glonass_ephemerides()
        .iter()
        .find(|r| r.satellite == satellite && r.toe == toe);
    if let Some(record) = glonass {
        one.insert_glonass(record.clone());
    }
    let mut satellites = Satellites::new();
    satellites.on_records(one);
    let path = satellites.path(&entry(key, None), time);
    (path.past.len(), path.ahead.len())
}

// A GLONASS record holds 1,800 s on both sides of its time of ephemeris, 00:15 UTC; a
// Galileo record only after its time of ephemeris.
#[test]
fn a6_a_path_ends_where_the_record_ends() {
    let r15 = key(GNSS_GLONASS, 15);
    let toe = at_clock(0, 15, 18.0);
    let start = at_clock(0, 20, 0.0);
    assert_eq!(lengths_with_one_record(r15, toe, start), (18, 12), "A6 R15");
    let e23 = key(GNSS_GALILEO, 23);
    let toe = at_clock(0, 0, 0.0);
    let start = at_clock(0, 5, 0.0);
    assert_eq!(lengths_with_one_record(e23, toe, start), (3, 30), "A6 E23");
    let mut empty = Satellites::new();
    let path = empty.path(&entry(e23, None), start);
    assert_eq!(*path, Path::default(), "A6 no record");
}

// Two records of one satellite, the second one made up 5,400 s after the first: from
// 00:45:18 to 01:15:18 no record holds. No path goes on behind such a gap.
#[test]
fn a6_a_path_does_not_go_on_behind_a_gap() {
    let r15 = satellite_of(key(GNSS_GLONASS, 15));
    let toe = at_clock(0, 15, 18.0);
    let first = day_records()
        .glonass_ephemerides()
        .iter()
        .find(|r| r.satellite == r15 && r.toe == toe)
        .cloned()
        .expect("A6 record");
    let mut second = first.clone();
    second.toe = toe + 5_400.0;
    let mut records = Navigation::new(Vec::new(), None);
    records.insert_glonass(first);
    records.insert_glonass(second);
    let mut satellites = Satellites::new();
    satellites.on_records(records);
    let entry = entry(key(GNSS_GLONASS, 15), None);
    let ahead = satellites.path(&entry, at_clock(0, 40, 0.0)).ahead.len();
    assert_eq!(ahead, 2, "A6 ahead: 00:42 and 00:44");
    let past = satellites.path(&entry, at_clock(1, 20, 0.0)).past.len();
    assert_eq!(past, 3, "A6 past: 01:20, 01:18 and 01:16");
}

#[test]
fn a9_old_records_go_and_the_places_stay() {
    let g13 = satellite_of(key(GNSS_GPS, 13));
    let now = at_clock(12, 0, 0.0);
    let ages = [RECORD_AGE_MAX_S + 1.0, RECORD_AGE_MAX_S - 1.0];
    let base = day_records()
        .ephemerides()
        .iter()
        .find(|r| r.satellite == g13)
        .cloned()
        .expect("A9 record");
    let mut records = day_records();
    for age in ages {
        let mut record = base.clone();
        record.toe = now - age;
        records.insert(record);
    }
    let mut all = Satellites::new();
    all.on_records(records.clone());
    let mut kept = Satellites::new();
    kept.keep_records_of_a_recording();
    kept.on_time(now, Instant::now());
    kept.on_records(records);
    let holds = |satellites: &Satellites, age: f64| {
        let toe = now - age;
        let records = satellites.records.ephemerides();
        records.iter().any(|r| r.satellite == g13 && r.toe == toe)
    };
    let held = |satellites| ages.map(|age| holds(satellites, age));
    assert_eq!(held(&all), [true, true], "A9 before the first time");
    assert_eq!(held(&kept), [false, true], "A9 after it");
    let records = &kept.records;
    assert!(
        records.glonass_ephemerides().len() < all.records.glonass_ephemerides().len(),
        "A9 GLONASS records go too"
    );
    let mut compared = 0;
    for key in traced("00:07:30").into_keys() {
        let entry = entry(key, None);
        let place = all.place(&entry, None, Some(now));
        assert_eq!(kept.place(&entry, None, Some(now)), place, "A9 place");
        assert_eq!(kept.path(&entry, now), all.path(&entry, now), "A9 path");
        compared += usize::from(place.is_some());
    }
    assert!(compared > 20, "A9 {compared}");
}

// A kept path is the same value in the same minute; a path that is made again starts at
// the newer time.
#[test]
fn a12_a_path_is_made_again_for_a_new_store_and_a_new_minute() {
    let mut satellites = loaded();
    let e23 = entry(key(GNSS_GALILEO, 23), None);
    let time = at_clock(0, 30, 0.0);
    let first = satellites.path(&e23, time).clone();
    let same_minute = time + 10.0;
    assert_eq!(*satellites.path(&e23, same_minute), first, "A12 kept");
    satellites.on_records(Navigation::new(Vec::new(), None));
    let renewed = satellites.path(&e23, same_minute).clone();
    assert_ne!(renewed, first, "A12 new store");
    let next_minute = satellites.path(&e23, time + 60.0).clone();
    assert_ne!(next_minute, renewed, "A12 next minute");
    let g13 = entry(key(GNSS_GPS, 13), None);
    let other = satellites.path(&g13, time + 60.0).clone();
    let place = satellites.place(&g13, None, Some(time + 60.0));
    assert_eq!(
        other.past.first().copied(),
        place.map(|p| p.ecef),
        "A12 own"
    );
    assert_ne!(other, next_minute, "A12 other satellite");
}

// Each moment of a recording gives the satellites anew: a path of the same minute and
// records is not made again.
#[test]
fn a_moment_of_the_same_minute_keeps_the_paths() {
    let records = day_records();
    let first = &records.ephemerides()[0];
    let (time, satellite) = (first.toe, first.satellite);
    let made = || {
        let mut model = Model::of(ReceiverId::FIRST);
        model.satellites.on_time(time, Instant::now());
        model.satellites.on_records(day_records());
        model
    };
    let entry = Entry {
        key: SatelliteKey {
            gnss_id: 0,
            sv_id: 1,
        },
        satellite: Some(satellite),
        cno_dbhz: 40,
        used: true,
        angles: None,
    };
    let mut model = made();
    let before = PATHS_MADE.get();
    model.satellites.path(&entry, time);
    model.see(made().seen());
    model.satellites.path(&entry, time);
    assert_eq!(PATHS_MADE.get() - before, 1, "A14 paths");
}

// A path is made from the records of its satellite alone.
#[test]
fn p9_a_path_of_own_records_is_that_of_the_whole_store() {
    let satellites = loaded();
    let time = at_clock(0, 7, 30.0);
    let mut some = 0;
    for key in traced("00:07:30").into_keys() {
        let satellite = satellite_of(key);
        let whole = |step: u32, ahead: f64| {
            let at = time + ahead * f64::from(step) * PATH_STEP_S;
            orbit(&satellites.records, satellite, at)
        };
        let past: Vec<_> = (0..=PATH_STEPS).map_while(|i| whole(i, -1.0)).collect();
        let next: Vec<_> = (1..=PATH_STEPS).map_while(|i| whole(i, 1.0)).collect();
        some += usize::from(!past.is_empty());
        let path = satellites.new_path(Some(satellite), time);
        assert_eq!((path.past, path.ahead), (past, next), "P9 {key:?}");
    }
    assert!(some > 40, "P9 bench {some}");
}

/// 12 h on the records come again, and the places of then are still there.
#[test]
fn p8_the_records_of_twelve_hours_ago_place_the_satellites() {
    let mut satellites = loaded();
    satellites.on_time(at_clock(12, 7, 30.0), Instant::now());
    satellites.on_records(day_records());
    for (key, traced) in traced("00:07:30") {
        let time = sent_at(at_clock(0, 7, 30.0), &traced);
        let place = satellites.place(&entry(key, None), None, Some(time));
        let off = distance(place.expect("P8 a place").ecef, traced.rs);
        assert!(off < 1.0, "P8 {key:?} {off}");
    }
}
