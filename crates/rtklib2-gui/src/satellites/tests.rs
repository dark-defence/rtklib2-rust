//! The expected places come from stored output of RTKLIB-EX and from stored public
//! data. Each assert message starts with the id of its check; search the id in this file
//! to find the check.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rtklib2_formats::rinex::read_nav_file;
use rtklib2_formats::ubx::Message;

use super::*;

pub(crate) fn testdata(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(path)
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn key(gnss_id: u8, sv_id: u8) -> SatelliteKey {
    SatelliteKey { gnss_id, sv_id }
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
