//! The expected places come from stored output of RTKLIB-EX and from stored public
//! data. Each assert message starts with the id of its check; search the id in this file
//! to find the check.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use rtklib2_formats::rinex::read_nav_file;
use rtklib2_formats::ubx::Message;

use super::*;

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
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(path)
}

fn text(path: &str) -> String {
    std::fs::read_to_string(testdata(path)).expect("stored file")
}

/// One satellite of one epoch of the stored trace.
pub(crate) struct Traced {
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
        let mut rs = value("rs=").split_whitespace();
        all.insert(
            key,
            Traced {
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
    let mut worst: f64 = 0.0;
    for (key, (az, el)) in angles {
        let rs = places[&key].rs;
        let radius = distance(rs, [0.0; 3]);
        let off = distance(ray_point(receiver, az, el, radius), rs);
        worst = worst.max(off);
        assert!(off < 50_000.0, "A2 {off}");
    }
    println!("A2 worst {worst:.0} m");
}

// The receiver reports whole degrees. The bounds are far above what this gives and far
// below what a wrong radius or a wrong direction gives.
#[test]
fn a3_whole_degrees_and_mean_radii_give_places_near_the_stored_ones() {
    let receiver = receiver();
    let places = traced("00:07:30");
    let mut worst = BTreeMap::new();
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
        let held = worst.entry(key.gnss_id).or_insert(0.0_f64);
        *held = held.max(off);
    }
    println!("A3 worst by gnssId (m) {worst:?}");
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
fn nav_sat(satellites: &[(u8, u8, u8, bool)]) -> NavSat {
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
