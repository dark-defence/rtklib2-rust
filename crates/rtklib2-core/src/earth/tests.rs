//! Three or four lines of each kind of `testdata/reference/earth_rotation.txt`, the output
//! of RTKLIB-EX (`testdata/reference/commands.txt`, section 70). This crate reads no file,
//! so the lines stand here; the tests of `rtklib2-formats` check all of them.

#![allow(
    clippy::excessive_precision,
    reason = "literals keep the 17 digits of the C output"
)]

use super::*;
use crate::Error;
use alloc::vec::Vec;

/// Lines of kind `gmst`: time (seconds and fraction), UT1-UTC, value.
#[rustfmt::skip]
const GMST: [(i64, f64, f64, f64); 3] = [
    (920505600, 0.0, 0.64923200000000003, -3.4676314104603327),
    (1483228799, 0.5, 0.89000000000000001, 1.7599826871735984),
    (946684800, 0.10000000000000001, -0.34999999999999998, 1.7447489330409836),
];

type MatrixLine = (i64, f64, [f64; 3], [f64; 9], f64);

/// Lines of kind `matrix`: time, xp, yp, UT1-UTC, matrix by rows, sidereal time.
#[rustfmt::skip]
const MATRIX: [MatrixLine; 4] = [
    (920505600, 0.0, [3.2676442106782727e-07, 1.1981200501259963e-06, 0.64923200000000003],
     [-0.94737802742423316, 0.32011695682321079, -8.4309045642549848e-05, -0.32011695222764497, -0.94737803058968084, -6.3659259871741634e-05, -0.00010025094616549426, -3.3320629308317974e-05, 0.99999999441974174],
     -3.4676314104603327),
    (1293782950, 0.0, [2.9088820866572157e-06, -2.9088820866572157e-06, 0.89000000000000001],
     [-0.74544565453178313, -0.66656589959228474, 0.00082318916990978296, 0.66656549624803507, -0.74544610904906938, -0.00073329067467053889, 0.0011024297219449821, 2.0811506051186998e-06, 0.99999939232200374],
     3.8736444515113497),
    (1782030240, 0.0, [0.0, 0.0, 0.0],
     [0.8170175752937936, 0.57660882851974715, -0.002130852912607277, -0.57660696171829318, 0.81702035347594071, 0.001467550356173186, 0.0025871526915303934, 2.9650190184888958e-05, 0.99999665287530681],
     0.62049135215887363),
    (1483228800, 0.10000000000000001, [0.0, 0.0, -0.34999999999999998],
     [-0.18427829013247751, 0.98287404610691931, 0.00034824598243286353, -0.98287274071434427, -0.18427861320341446, 0.0016025843192162008, 0.0016393128207519182, -4.6959985058337114e-05, 0.99999865522321363],
     1.759936017569093),
];

type BodiesLine = (i64, f64, [f64; 3], [f64; 3], [f64; 3]);

/// Lines of kind `bodies`: time, xp, yp, UT1-UTC, sun, moon.
#[rustfmt::skip]
const BODIES: [BodiesLine; 4] = [
    (920505600, 0.0, [3.2676442106782727e-07, 1.1981200501259963e-06, 0.64923200000000003],
     [-147108887575.82053, -7626667438.3398867, -17297062662.7286],
     [365347531.22229868, 152074010.71061382, 14646947.847759338]),
    (1293782950, 0.0, [0.0, 0.0, 0.0],
     [70514086098.109329, 115501268724.95883, -57676433937.928879],
     [350404068.95626569, 30730626.083315987, -136977554.94753098]),
    (1782030240, 0.0, [2.9088820866572157e-06, -2.9088820866572157e-06, 0.89000000000000001],
     [80308736056.556854, 114045909878.76323, 60468039409.50367],
     [-286369225.57033807, 257394565.85300216, 5564081.2542382944]),
    (1483228800, 0.10000000000000001, [0.0, 0.0, -0.34999999999999998],
     [-135401503252.02631, -2640482027.3636975, -57428863770.568237],
     [-316095980.06025279, -206614131.89296478, -102618883.51826647]),
];

/// Bounds of a coordinate of the sun and of the moon (m), for the same reason.
const SUN_BOUND_M: f64 = 0.01;
const MOON_BOUND_M: f64 = 1e-5;

/// Bound of an element of the matrix: the sine and the cosine of another math library can
/// differ by a unit in the last place.
const MATRIX_BOUND: f64 = 5e-15;

fn time(secs: i64, frac: f64) -> Time {
    Time::from_parts(secs, frac).unwrap()
}

fn orientation([xp, yp, ut1_utc]: [f64; 3]) -> EarthOrientation {
    EarthOrientation {
        xp,
        yp,
        ut1_utc,
        lod: 0.0,
    }
}

fn assert_matrix(got: &[[f64; 3]; 3], want: &[f64; 9]) {
    for (value, want) in got.iter().flatten().zip(want) {
        assert!((value - want).abs() <= MATRIX_BOUND, "{value} {want}");
    }
}

#[test]
fn sidereal_time_of_the_stored_lines() {
    for (secs, frac, ut1_utc, want) in GMST {
        assert_eq!(gmst(time(secs, frac), ut1_utc).to_bits(), want.to_bits());
    }
}

#[test]
fn rotation_matrix_of_the_stored_lines() {
    for (secs, frac, erp, want, want_gmst) in MATRIX {
        let got = eci_to_ecef(time(secs, frac), &orientation(erp));
        assert_eq!(got.gmst.to_bits(), want_gmst.to_bits());
        assert_matrix(&got.matrix, &want);
    }
}

#[test]
fn sun_and_moon_of_the_stored_lines() {
    for (secs, frac, erp, sun, moon) in BODIES {
        let utc = time(secs, frac);
        let got = sun_moon_positions(utc, &orientation(erp));
        for (value, want) in got.sun.into_array().iter().zip(sun) {
            assert!((value - want).abs() <= SUN_BOUND_M, "sun {value} {want}");
        }
        for (value, want) in got.moon.into_array().iter().zip(moon) {
            assert!((value - want).abs() <= MOON_BOUND_M, "moon {value} {want}");
        }
        assert_eq!(got.gmst.to_bits(), gmst(utc, erp[2]).to_bits());
    }
}

/// Lines of kind `erp`: the values mjd, xp, yp, their rates, UT1-UTC and length of day.
/// The records 2 and 3 of `igs17127.erp`, both of `leap.erp` and the one of `leap_one.erp`.
#[rustfmt::skip]
const IGS_RECORDS: [[f64; 7]; 2] = [[56229.5, 7.0036669186764685e-07, 1.5101800722457711e-06, -3.9366870906094324e-09, -3.3452143996557983e-10, 0.34600249999999999, 0.00091769999999999992], [56230.5, 6.9826744862844246e-07, 1.5092249892939854e-06, -1.7598736624276155e-09, 5.6238387008706174e-10, 0.34511919999999996, 0.00086199999999999992]];
#[rustfmt::skip]
const LEAP_RECORDS: [[f64; 7]; 2] = [[57753.5, 5.8177641733144313e-07, 1.21203420277384e-06, -4.8481368110953602e-09, 9.6962736221907205e-09, -0.40799999999999997, 0.0011999999999999999], [57754.5, 6.1086523819801539e-07, 1.1829453819072677e-06, -5.817764173314431e-09, 8.7266462599716473e-09, 0.59099999999999997, 0.0014]];
#[rustfmt::skip]
const ONE_RECORD: [[f64; 7]; 1] = [[57753.5, 5.8177641733144313e-07, 1.21203420277384e-06, -4.8481368110953602e-09, 9.6962736221907205e-09, -0.40799999999999997, 0.0011999999999999999]];

/// A line of kind `at`: GPS time (seconds and fraction), xp, yp, UT1-UTC, length of day.
type AtLine = (i64, f64, [f64; 4]);

/// The line of `igs17127.erp` between the records above.
#[rustfmt::skip]
const IGS_AT: AtLine = (1351565882, 0.59840011596679688, [6.99057906074703e-07, 1.5095846200489816e-06, 0.34545180131519893, 0.00088297350079993473]);

/// Lines of `leap_before.erp` and `leap_after.erp`: before and after the leap second of
/// 2016-12-31, what RTKLIB-EX gives when the records have no step between them.
#[rustfmt::skip]
const LEAP_AT: [AtLine; 6] = [
    (1483176977, 1.1920928955078125e-07, [5.8226123101254561e-07, 1.211064575411635e-06, -0.40788000000000174, 0.0011999999999999999]),
    (1483220177, 1.1920928955078125e-07, [5.9341194567811439e-07, 1.2003986744271687e-06, -0.40840000000000143, 0.0012800000000002909]),
    (1483228730, 0.60000032186508179, [5.9629173894396253e-07, 1.1975188811613206e-06, -0.40849900000000339, 0.0012998000000006868]),
    (1483228818, 0.0, [5.9632082776472926e-07, 1.1974897923405538e-06, 0.59149999999999991, 0.0012999999999999999]),
    (1483237457, 0.99999988079071045, [5.9922970985134414e-07, 1.1945809102539387e-06, 0.59140000000000137, 0.001319999999999709]),
    (1483280657, 0.99999988079071045, [6.1028346178069242e-07, 1.1838180465332522e-06, 0.59086000000000205, 0.0014]),
];

/// Lines of `leap_one.erp` and `leap_one_after.erp`: one record before the leap second,
/// asked before and after it.
#[rustfmt::skip]
const ONE_AT: [AtLine; 2] = [(1483220177, 1.1920928955078125e-07, [5.7983716260699796e-07, 1.2159127122227303e-06, -0.40848000000000173, 0.0011999999999999999]), (1483237457, 0.99999988079071045, [5.78867535244793e-07, 1.2178519669471402e-06, 0.59128000000000169, 0.0011999999999999999])];

/// Bound of UT1-UTC when a record moved by a second (s): the second is added in another
/// step than in the reference.
const MOVED_BOUND_S: f64 = 1e-12;

fn table(records: &[[f64; 7]]) -> EarthOrientationTable {
    let records = records
        .iter()
        .map(
            |&[mjd, xp, yp, xp_rate, yp_rate, ut1_utc, lod]| EarthOrientationRecord {
                mjd,
                xp,
                yp,
                xp_rate,
                yp_rate,
                ut1_utc,
                lod,
            },
        )
        .collect();
    EarthOrientationTable::try_new(records).unwrap()
}

/// Pole and length of day equal the line bit for bit, UT1-UTC within `ut1_bound`.
fn assert_at(table: &EarthOrientationTable, (secs, frac, want): AtLine, ut1_bound: f64) {
    let got = table.at(time(secs, frac)).unwrap();
    assert_eq!(got.xp.to_bits(), want[0].to_bits());
    assert_eq!(got.yp.to_bits(), want[1].to_bits());
    assert_eq!(got.lod.to_bits(), want[3].to_bits());
    let difference = (got.ut1_utc - want[2]).abs();
    assert!(difference <= ut1_bound, "{} {}", got.ut1_utc, want[2]);
}

#[test]
fn values_between_two_records() {
    assert_at(&table(&IGS_RECORDS), IGS_AT, 0.0);
}

/// KD-EO3: the order of the records does not count.
#[test]
fn records_are_sorted_by_date() {
    let reversed = table(&[IGS_RECORDS[1], IGS_RECORDS[0]]);
    assert_eq!(reversed, table(&IGS_RECORDS));
    assert_at(&reversed, IGS_AT, 0.0);
}

/// KD-EO2: a leap second between records, or between a record and the time, is no slope.
#[test]
fn a_leap_second_is_a_step() {
    let two = table(&LEAP_RECORDS);
    for line in LEAP_AT {
        assert_at(&two, line, MOVED_BOUND_S);
    }
    let one = table(&ONE_RECORD);
    for line in ONE_AT {
        assert_at(&one, line, MOVED_BOUND_S);
    }
}

#[test]
fn empty_table_and_values_that_are_not_finite() {
    let empty = EarthOrientationTable::try_new(Vec::new()).unwrap();
    assert_eq!(empty.at(time(0, 0.0)), None);
    for field in 0..7 {
        for bad in [f64::NAN, f64::INFINITY] {
            let mut record = IGS_RECORDS[0];
            record[field] = bad;
            let [mjd, xp, yp, xp_rate, yp_rate, ut1_utc, lod] = record;
            let record = EarthOrientationRecord {
                mjd,
                xp,
                yp,
                xp_rate,
                yp_rate,
                ut1_utc,
                lod,
            };
            let result = EarthOrientationTable::try_new(alloc::vec![record]);
            assert_eq!(result, Err(Error::NotFinite));
        }
    }
    // A time that is not a number gives values that are not numbers.
    let not_a_time = time(0, 0.0) + f64::NAN;
    assert!(table(&IGS_RECORDS).at(not_a_time).unwrap().xp.is_nan());
    assert!(table(&ONE_RECORD).at(not_a_time).unwrap().xp.is_nan());
}

/// KD-EO1: a call for the same time with other values gives their matrix, and a time next
/// to 1970 gives a rotation, not zeros.
#[test]
fn each_call_computes_its_own_matrix() {
    let (secs, frac, erp, want, _) = MATRIX[0];
    let utc = time(secs, frac);
    let zero = eci_to_ecef(utc, &EarthOrientation::default());
    let other = eci_to_ecef(utc, &orientation(erp));
    assert!(zero.matrix != other.matrix);
    assert_matrix(&other.matrix, &want);

    let early = eci_to_ecef(time(0, 0.005), &EarthOrientation::default());
    for row in early.matrix {
        let length: f64 = row.iter().map(|v| v * v).sum();
        assert!((length - 1.0).abs() < 1e-12);
    }
}
