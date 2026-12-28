//! Earth rotation, sun and moon, ERP and BLQ readers against two sources.
//!
//! First source: `testdata/reference/earth_rotation.txt`, the values that the functions of
//! RTKLIB-EX (commit 62d4677, unchanged) gave for the files of `testdata/earth/`
//! (`testdata/reference/commands.txt`, section 70). `matrix` and `bodies` lines of the
//! reference are computed by a fresh call each.
//!
//! Second source: the unit test `test/utest/t_ppp.c` of RTKLIB-EX (`utest1` and `utest2`),
//! with its values and bounds.

#![allow(
    clippy::excessive_precision,
    reason = "literals keep the digits of the upstream unit test"
)]

mod common;

use common::{read_bytes, read_reference_text};
use rtklib2_core::earth::{
    EarthOrientation, EarthOrientationRecord, EarthOrientationTable, eci_to_ecef, gmst,
    sun_moon_positions,
};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::erp::read_erp;

/// Bounds of the values that use the sine and the cosine of the math library: a unit in the
/// last place of them moves the matrix by at most 9e-16, the sun by 1 mm and the moon by
/// 5e-7 m (measured on 20,000 times of 1980 to 2099).
const MATRIX_BOUND: f64 = 5e-15;
const SUN_BOUND_M: f64 = 0.01;
const MOON_BOUND_M: f64 = 1e-5;

/// Bound of UT1-UTC where a record moved by a second across a leap second (s).
const MOVED_BOUND_S: f64 = 1e-12;

/// The files whose values stand for `leap.erp` and `leap_one.erp` with no leap second
/// step between their records and the asked time, and the file that the library reads.
const STEPLESS: [(&str, &str); 4] = [
    ("leap_before.erp", "leap.erp"),
    ("leap_after.erp", "leap.erp"),
    ("leap_one.erp", "leap_one.erp"),
    ("leap_one_after.erp", "leap_one.erp"),
];

/// The lines of one kind, each split into its words without the kind.
fn lines(kind: &str, count: usize) -> Vec<Vec<String>> {
    let text = read_reference_text("earth_rotation.txt");
    let lines: Vec<Vec<String>> = text
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            (words.next() == Some(kind)).then(|| words.map(str::to_owned).collect())
        })
        .collect();
    assert_eq!(lines.len(), count, "lines of kind {kind}");
    lines
}

fn numbers<const N: usize>(words: &[String]) -> [f64; N] {
    let values: Vec<f64> = words.iter().map(|w| w.parse().unwrap()).collect();
    values.try_into().unwrap()
}

/// The time of the two words: whole seconds since 1970 and the fraction.
fn time(words: &[String]) -> Time {
    Time::from_parts(words[0].parse().unwrap(), words[1].parse().unwrap()).unwrap()
}

fn orientation([xp, yp, ut1_utc]: [f64; 3]) -> EarthOrientation {
    EarthOrientation {
        xp,
        yp,
        ut1_utc,
        lod: 0.0,
    }
}

fn assert_bits<const N: usize>(got: [f64; N], want: [f64; N], case: &str) {
    assert_eq!(got.map(f64::to_bits), want.map(f64::to_bits), "{case}");
}

fn assert_near(got: &[f64], want: &[f64], bound: f64, case: &str) {
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(want) {
        assert!((got - want).abs() <= bound, "{case}: {got} {want}");
    }
}

fn records_of(file: &str) -> Vec<EarthOrientationRecord> {
    read_erp(read_bytes(&format!("earth/{file}")).as_slice()).unwrap()
}

fn table_of(records: Vec<EarthOrientationRecord>) -> EarthOrientationTable {
    EarthOrientationTable::try_new(records).unwrap()
}

#[test]
fn sidereal_time() {
    for line in lines("gmst", 164) {
        let [ut1_utc, want] = numbers(&line[2..]);
        let got = gmst(time(&line), ut1_utc);
        assert_bits([got], [want], &line.join(" "));
    }
}

#[test]
fn rotation_matrix() {
    for line in lines("matrix", 126) {
        let got = eci_to_ecef(time(&line), &orientation(numbers(&line[2..5])));
        let case = line.join(" ");
        let want: [f64; 9] = numbers(&line[5..14]);
        assert_near(got.matrix.as_flattened(), &want, MATRIX_BOUND, &case);
        assert_bits([got.gmst], numbers(&line[14..]), &case);
    }
}

#[test]
fn sun_and_moon() {
    for line in lines("bodies", 126) {
        let got = sun_moon_positions(time(&line), &orientation(numbers(&line[2..5])));
        let case = line.join(" ");
        let sun: [f64; 3] = numbers(&line[5..8]);
        let moon: [f64; 3] = numbers(&line[8..]);
        assert_near(got.sun.as_array(), &sun, SUN_BOUND_M, &case);
        assert_near(got.moon.as_array(), &moon, MOON_BOUND_M, &case);
    }
}

#[test]
fn earth_rotation_records() {
    let lines = lines("erp", 27);
    let mut seen = 0;
    for (file, count) in [
        ("igs17127.erp", 7),
        ("cases.erp", 12),
        ("leap.erp", 2),
        ("leap_before.erp", 2),
        ("leap_after.erp", 2),
        ("leap_one.erp", 1),
        ("leap_one_after.erp", 1),
    ] {
        let records = records_of(file);
        let want: Vec<&Vec<String>> = lines.iter().filter(|line| line[0] == file).collect();
        assert_eq!((records.len(), want.len()), (count, count), "{file}");
        for (r, line) in records.iter().zip(want) {
            let got = [r.mjd, r.xp, r.yp, r.xp_rate, r.yp_rate, r.ut1_utc, r.lod];
            assert_bits(got, numbers(&line[1..]), &line.join(" "));
            seen += 1;
        }
    }
    assert_eq!(seen, lines.len());
}

/// The lines of `igs17127.erp` bit for bit, also from records in the opposite order
/// (KD-EO3 of `rtklib2_core::earth`); the lines of the leap files by the library on the
/// file without the added second (KD-EO2 of `rtklib2_core::earth`).
#[test]
fn values_at_a_time() {
    let records = records_of("igs17127.erp");
    let reversed = table_of(records.iter().rev().copied().collect());
    let igs = table_of(records);
    let (mut equal, mut moved) = (0, 0);
    for line in lines("at", 22) {
        let file = line[0].as_str();
        let at = time(&line[1..]);
        let [xp, yp, ut1_utc, lod] = numbers(&line[3..]);
        let case = line.join(" ");
        if file == "igs17127.erp" {
            for table in [&igs, &reversed] {
                let got = table.at(at).unwrap();
                assert_bits(
                    [got.xp, got.yp, got.ut1_utc, got.lod],
                    [xp, yp, ut1_utc, lod],
                    &case,
                );
            }
            equal += 1;
        } else {
            let (_, read) = STEPLESS.iter().find(|(name, _)| *name == file).unwrap();
            let got = table_of(records_of(read)).at(at).unwrap();
            assert_bits([got.xp, got.yp, got.lod], [xp, yp, lod], &case);
            assert_near(&[got.ut1_utc], &[ut1_utc], MOVED_BOUND_S, &case);
            moved += 1;
        }
    }
    assert_eq!((equal, moved), (11, 11));
}

#[test]
fn ocean_loading() {
    let text = read_bytes("earth/cases.blq");
    let mut found = 0;
    for line in lines("blq", 14) {
        let case = line[..3].join(" ");
        let got = find_ocean_loading(text.as_slice(), &line[1]).unwrap();
        if line[2] == "0" {
            assert!(got.is_none(), "{case}");
            continue;
        }
        let got = got.unwrap_or_else(|| panic!("{case}"));
        let values: [f64; 66] = numbers(&line[3..]);
        let mine = [got.amplitudes_m, got.phases_deg];
        let mine: [f64; 66] = mine.as_flattened().as_flattened().try_into().unwrap();
        assert_bits(mine, values, &case);
        found += 1;
    }
    assert_eq!(found, 10);
}

fn utc(fields: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(fields)).unwrap()
}

/// `utest1` of `t_ppp.c`: the matrix of 1999-03-04, rows first, within 1E-11.
#[test]
fn upstream_matrix() {
    let want = [
        -0.947378027425279,
        0.320116956820115,
        -8.43090456427539e-005,
        -0.32011695222455,
        -0.947378030590727,
        -6.36592598714651e-005,
        -0.00010025094616549,
        -3.33206293083182e-005,
        0.999999994419742,
    ];
    let arcsec = |v: f64| v * (std::f64::consts::PI / 180.0) / 3600.0;
    let values = orientation([arcsec(0.06740), arcsec(0.24713), 0.649232]);
    let got = eci_to_ecef(utc([1999.0, 3.0, 4.0, 0.0, 0.0, 0.0]), &values);
    assert_near(got.matrix.as_flattened(), &want, 1e-11, "utest1");
}

/// `utest2` of `t_ppp.c`: the DE405 positions of 2010-12-31 within 3 percent of each
/// coordinate.
#[test]
fn upstream_sun_and_moon() {
    let sun = [70842740307.0837, 115293403265.153, -57704700666.9715];
    let moon = [350588081.147922, 29854134.6432052, -136870369.169738];
    let time = utc([2010.0, 12.0, 31.0, 8.0, 9.0, 10.0]);
    let got = sun_moon_positions(time, &EarthOrientation::default());
    for (got, want) in [(got.sun, sun), (got.moon, moon)] {
        for (got, want) in got.as_array().iter().zip(want) {
            assert!(((got - want) / got).abs() < 0.03, "{got} {want}");
        }
    }
}
