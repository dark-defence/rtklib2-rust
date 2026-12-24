//! [`PosReader`] against the solution files of the RTKLIB-EX program `rnx2rtkp` that are
//! stored under `testdata/reference/`; `testdata/reference/commands.txt` holds the runs.
//!
//! The expected value of a field is the text of the column with the same name in the
//! column line of the same file. The test finds a column by its name, the reader takes
//! it by its position.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::spp::{Solution, Velocity};
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::pos::{PosPosition, PosReader, PosRecord};
use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};

/// Folder of the stored files, from the folder of this crate.
const REFERENCE_DIR: &str = "../../testdata/reference";

/// Stored files whose records the field test only counts: other separators,
/// degrees-minutes-seconds, calendar time, UTC, JST and the height above the geoid. Other
/// tests compare the `pos_form_*` files with the same run in degrees and GPS time; the
/// two `post_flags*` files, the `pos_write_*` files and `options_lists.pos` (separator `;`,
/// UTC) have no such second file.
const OTHER_FORMS: [&str; 19] = [
    "pos_form_hms.pos",
    "pos_form_utc.pos",
    "pos_form_utc_hms.pos",
    "pos_form_jst.pos",
    "pos_form_jst_hms.pos",
    "pos_form_dms.pos",
    "pos_form_dms_comma.pos",
    "pos_form_comma.pos",
    "pos_form_tab.pos",
    "pos_form_geoid.pos",
    "pos_form_enu_dms.pos",
    "pos_form_vel_dms.pos",
    "post_flags.pos",
    "post_flags_over.pos",
    "pos_write_xyz_utc.pos",
    "pos_write_enu_jst.pos",
    "pos_write_enu_dms.pos",
    "pos_write_dms_south.pos",
    "options_lists.pos",
];

/// A stored file whose lines the reader refuses: its separator has 20 characters, and
/// the program that wrote it cut the separator after the week. So the lines do not hold
/// the separator of the column line.
const CUT_SEPARATOR: &str = "pos_write_long_sep.pos";

/// End of the line of a time mark that has no position. RTKLIB-EX value.
const NO_POSITION_MARK: &str = "Q=0, Time mark is not valid";

/// Number of stored files that the walk must find at least, so an empty walk fails.
const FILES_AT_LEAST: usize = 48;

/// The `.pos` files below `folder`, sorted.
fn stored_files(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            stored_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "pos") {
            out.push(path);
        }
    }
    out.sort();
}

fn files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    stored_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(REFERENCE_DIR),
        &mut files,
    );
    assert!(files.len() >= FILES_AT_LEAST, "{} files", files.len());
    files
}

fn name_of(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

/// The names of the columns that hold the position, the deviations and the velocity, in
/// the order of the axes of a record.
struct Names {
    position: [&'static str; 3],
    deviations: [&'static str; 3],
    cross: [&'static str; 3],
    velocity: [&'static str; 3],
    velocity_deviations: [&'static str; 3],
    velocity_cross: [&'static str; 3],
}

const DEGREES: Names = Names {
    position: ["latitude(deg)", "longitude(deg)", "height(m)"],
    deviations: ["sde(m)", "sdn(m)", "sdu(m)"],
    cross: ["sdne(m)", "sdun(m)", "sdeu(m)"],
    velocity: ["ve(m/s)", "vn(m/s)", "vu(m/s)"],
    velocity_deviations: ["sdve", "sdvn", "sdvu"],
    velocity_cross: ["sdvne", "sdvun", "sdveu"],
};

const XYZ: Names = Names {
    position: ["x-ecef(m)", "y-ecef(m)", "z-ecef(m)"],
    deviations: ["sdx(m)", "sdy(m)", "sdz(m)"],
    cross: ["sdxy(m)", "sdyz(m)", "sdzx(m)"],
    velocity: ["vx(m/s)", "vy(m/s)", "vz(m/s)"],
    velocity_deviations: ["sdvx", "sdvy", "sdvz"],
    velocity_cross: ["sdvxy", "sdvyz", "sdvzx"],
};

const BASELINE: Names = Names {
    position: ["e-baseline(m)", "n-baseline(m)", "u-baseline(m)"],
    deviations: ["sde(m)", "sdn(m)", "sdu(m)"],
    cross: ["sden(m)", "sdnu(m)", "sdue(m)"],
    velocity: ["ve(m/s)", "vn(m/s)", "vu(m/s)"],
    velocity_deviations: ["sdve", "sdvn", "sdvu"],
    velocity_cross: ["sdven", "sdvnu", "sdvue"],
};

/// The values of one data line, found by column name.
struct Row<'a> {
    columns: &'a [&'a str],
    fields: Vec<&'a str>,
}

impl Row<'_> {
    /// The text of the column as a number. The time takes the first two fields, so a
    /// later column is one field to the right of its place in the column line. `None`
    /// when the line ends before it: a baseline file can name the velocity and have none.
    fn number(&self, column: &str) -> Option<f64> {
        let place = self.columns.iter().position(|name| *name == column)?;
        Some(self.fields.get(place + 1)?.parse().unwrap())
    }

    fn three(&self, columns: [&str; 3]) -> Option<[u64; 3]> {
        let [a, b, c] = columns.map(|name| self.number(name).map(f64::to_bits));
        Some([a?, b?, c?])
    }
}

/// The bits of every value of a record.
#[derive(Debug, PartialEq)]
struct Values {
    position: [u64; 3],
    quality: Option<u64>,
    satellites: Option<u64>,
    deviations: Option<[u64; 3]>,
    cross: Option<[u64; 3]>,
    age: Option<u64>,
    ratio: Option<u64>,
    velocity: Option<[u64; 3]>,
    velocity_deviations: Option<[u64; 3]>,
    velocity_cross: Option<[u64; 3]>,
}

fn expected(row: &Row<'_>, names: &Names) -> Values {
    let mut position = names.position.map(|name| row.number(name).unwrap());
    if names.position == DEGREES.position {
        position[0] *= PI / 180.0;
        position[1] *= PI / 180.0;
    }
    Values {
        position: position.map(f64::to_bits),
        quality: row.number("Q").map(f64::to_bits),
        satellites: row.number("ns").map(f64::to_bits),
        deviations: row.three(names.deviations),
        cross: row.three(names.cross),
        age: row.number("age(s)").map(f64::to_bits),
        ratio: row.number("ratio").map(f64::to_bits),
        velocity: row.three(names.velocity),
        velocity_deviations: row.three(names.velocity_deviations),
        velocity_cross: row.three(names.velocity_cross),
    }
}

fn read_values(record: &PosRecord) -> Values {
    let bits = |v: [f64; 3]| v.map(f64::to_bits);
    let count = |v: usize| (v as f64).to_bits();
    let position = match record.position {
        PosPosition::Geodetic(position) => position.into_array(),
        PosPosition::Ecef(position) => position.into_array(),
        PosPosition::Baseline { vector, .. } => vector.into_array(),
        other => panic!("position {other:?}"),
    };
    let velocity = record.velocity.and_then(|v| v.deviations);
    Values {
        position: bits(position),
        quality: record.quality.map(|q| f64::from(q).to_bits()),
        satellites: record.satellites.map(count),
        deviations: record.deviations.map(|d| bits(d.axes)),
        cross: record.deviations.and_then(|d| d.cross).map(bits),
        age: record.age.map(f64::to_bits),
        ratio: record.ratio.map(f64::to_bits),
        velocity: record.velocity.map(|v| bits(v.components)),
        velocity_deviations: velocity.map(|d| bits(d.axes)),
        velocity_cross: velocity.and_then(|d| d.cross).map(bits),
    }
}

#[test]
fn every_field_equals_its_text() {
    for path in files() {
        let file = path.display();
        let text = fs::read_to_string(&path).unwrap();
        if name_of(&path) == CUT_SEPARATOR {
            let items: Vec<_> = PosReader::open(&path).unwrap().collect();
            assert!(
                !items.is_empty() && items.iter().all(Result::is_err),
                "{file}"
            );
            continue;
        }
        let data: Vec<&str> = text.lines().filter(|l| !l.starts_with('%')).collect();
        let items: Vec<_> = PosReader::open(&path).unwrap().collect();
        assert_eq!(items.len(), data.len(), "{file}");
        // Only a time mark without a position gives an error.
        let mut records = Vec::new();
        for (item, line) in items.into_iter().zip(data) {
            match (item, line.ends_with(NO_POSITION_MARK)) {
                (Ok(record), false) => records.push((record, line)),
                (Err(Error::Record { .. }), true) => {}
                (item, _) => panic!("{file}: {line}: {item:?}"),
            }
        }
        if OTHER_FORMS.contains(&name_of(&path)) {
            continue;
        }
        let columns: Vec<&str> = text
            .lines()
            .find(|l| {
                let names = [DEGREES, XYZ, BASELINE];
                l.starts_with('%') && names.iter().any(|n| l.contains(n.position[0]))
            })
            .map(|l| l[1..].split_whitespace().collect())
            .unwrap();
        let names = [&DEGREES, &XYZ, &BASELINE]
            .into_iter()
            .find(|names| columns.contains(&names.position[0]))
            .unwrap();
        for (record, line) in &records {
            let row = Row {
                columns: &columns,
                fields: line.split_whitespace().collect(),
            };
            // Calendar times are not compared here. The test of the time forms compares
            // those of the `pos_form_*` files.
            if !line.contains('/') {
                let time = Time::from_gps_week(
                    row.fields[0].parse().unwrap(),
                    row.fields[1].parse().unwrap(),
                )
                .unwrap();
                assert_eq!(record.time, time, "{file}: {line}");
            }
            assert_eq!(read_values(record), expected(&row, names), "{file}: {line}");
        }
    }
}

/// The base station position of the option `-r` in the runs of `commands.txt` (ECEF, m).
const BASE: [f64; 3] = [-3978242.4348, 3382841.1715, 3649902.7667];

/// The XYZ file prints the base as it is. The files with degrees print it with 9 decimals
/// of a degree and 4 of a metre; half of both steps is 1.1e-4 m.
const BASE_TOLERANCE: f64 = 1.5e-4;

#[test]
fn base_position_is_the_ref_pos_line() {
    for path in files() {
        let text = fs::read_to_string(&path).unwrap();
        let base: Option<EcefPosition> = PosReader::open(&path).unwrap().base_position();
        let has_line = text.lines().any(|l| l.starts_with("% ref pos"));
        assert_eq!(base.is_some(), has_line, "{}", path.display());
        let name = name_of(&path);
        if name.starts_with("spp") || name == "pos_form_enu_nobase.pos" {
            assert_eq!(base, None, "{name}");
        }
    }
    let base = |name: &str| {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(REFERENCE_DIR);
        let reader = PosReader::open(folder.join(name)).unwrap();
        reader.base_position().unwrap().into_array()
    };
    assert_eq!(base("pos_form_xyz.pos"), BASE);
    for name in ["pos_form_llh.pos", "pos_form_enu.pos"] {
        for (value, truth) in base(name).into_iter().zip(BASE) {
            assert!((value - truth).abs() < BASE_TOLERANCE, "{name}: {value}");
        }
    }
}

/// The records of a stored file and its base station position.
fn read_file(name: &str) -> (Vec<PosRecord>, Option<EcefPosition>) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(REFERENCE_DIR);
    let reader = PosReader::open(folder.join(name)).unwrap();
    let base = reader.base_position();
    let records = reader.map(|record| record.unwrap_or_else(|e| panic!("{name}: {e}")));
    (records.collect(), base)
}

/// The run of `commands.txt` in degrees, GPS week and blanks.
fn degrees_run() -> (Vec<PosRecord>, Option<EcefPosition>) {
    let run = read_file("pos_form_llh.pos");
    assert!(!run.0.is_empty() && run.1.is_some());
    run
}

#[test]
fn time_forms_and_zones_equal_the_gps_file() {
    let gps = degrees_run();
    for name in ["hms", "utc", "utc_hms", "jst", "jst_hms"] {
        assert_eq!(read_file(&format!("pos_form_{name}.pos")), gps, "{name}");
    }
}

#[test]
fn other_separators_equal_the_blank_file() {
    let blank = degrees_run();
    for name in ["comma", "tab"] {
        assert_eq!(read_file(&format!("pos_form_{name}.pos")), blank, "{name}");
    }
}

/// Half of the print step of an angle with 9 decimals of a degree and of one with 5
/// decimals of a second of arc, added (degrees).
const ANGLE_BOUND_DEG: f64 = 1.9e-9;

/// [`ANGLE_BOUND_DEG`] is 2.1e-4 m on the ground; latitude and longitude together give
/// 3.0e-4 m. The heights of the two base station lines have the same text (m).
const BASE_BOUND_M: f64 = 3.0e-4;

fn assert_base_near(a: Option<EcefPosition>, b: Option<EcefPosition>) {
    let (a, b) = (a.unwrap().into_array(), b.unwrap().into_array());
    let distance = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
    assert!(distance <= BASE_BOUND_M, "base differs by {distance} m");
}

/// Records that are equal but for latitude and longitude, which are equal within
/// [`ANGLE_BOUND_DEG`].
fn assert_angles_near(dms: &[PosRecord], degrees: &[PosRecord]) {
    assert_eq!(dms.len(), degrees.len());
    for (a, b) in dms.iter().zip(degrees) {
        let (PosPosition::Geodetic(x), PosPosition::Geodetic(y)) = (a.position, b.position) else {
            panic!("not geodetic: {a:?} {b:?}");
        };
        let (x, y) = (x.into_array(), y.into_array());
        for axis in 0..2 {
            let difference = (x[axis] - y[axis]).abs() * (180.0 / PI);
            assert!(difference <= ANGLE_BOUND_DEG, "{difference} degrees: {a:?}");
        }
        assert_eq!(x[2].to_bits(), y[2].to_bits());
        let mut same = *a;
        same.position = b.position;
        assert_eq!(same, *b);
    }
}

#[test]
fn degree_minute_second_equals_degrees() {
    let (degrees, base) = degrees_run();
    let dms = read_file("pos_form_dms.pos");
    assert_angles_near(&dms.0, &degrees);
    assert_base_near(dms.1, base);
    assert_eq!(read_file("pos_form_dms_comma.pos"), dms);

    let velocity = read_file("pos_form_vel_dms.pos").0;
    let decimal = read_file("spp_vel_str1.pos").0;
    assert!(velocity.iter().all(|record| record.velocity.is_some()));
    assert_angles_near(&velocity, &decimal[..velocity.len()]);
}

#[test]
fn a_baseline_base_in_degree_minute_second_equals_the_decimal_one() {
    let (records, base) = read_file("pos_form_enu.pos");
    let (dms_records, dms_base) = read_file("pos_form_enu_dms.pos");
    assert_base_near(dms_base, base);
    assert_eq!(records.len(), dms_records.len());
    for (a, b) in records.iter().zip(&dms_records) {
        let (
            PosPosition::Baseline { vector: x, .. },
            PosPosition::Baseline {
                vector: y,
                base: named,
            },
        ) = (a.position, b.position)
        else {
            panic!("not a baseline: {a:?} {b:?}");
        };
        assert_eq!(x, y);
        assert_eq!(named, dms_base);
        let mut same = *b;
        same.position = a.position;
        assert_eq!(same, *a);
    }
}

#[test]
fn heights_above_the_geoid_are_read_as_such() {
    let (degrees, base) = degrees_run();
    let (geoid, geoid_base) = read_file("pos_form_geoid.pos");
    assert_eq!(geoid_base, base);
    assert_eq!(geoid.len(), degrees.len());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(REFERENCE_DIR);
    let text = fs::read_to_string(folder.join("pos_form_geoid.pos")).unwrap();
    let lines = text.lines().filter(|l| !l.starts_with('%'));
    for ((record, plain), line) in geoid.iter().zip(&degrees).zip(lines) {
        let PosPosition::AboveGeoid {
            latitude_rad,
            longitude_rad,
            height_m,
        } = record.position
        else {
            panic!("not above the geoid: {record:?}");
        };
        // Week, time of week, latitude, longitude, height.
        let height: f64 = line.split_whitespace().nth(4).unwrap().parse().unwrap();
        assert_eq!(height_m.to_bits(), height.to_bits(), "{line}");
        let PosPosition::Geodetic(position) = plain.position else {
            panic!("not geodetic: {plain:?}");
        };
        let [latitude, longitude, ellipsoidal] = position.into_array();
        assert_eq!((latitude_rad, longitude_rad), (latitude, longitude));
        // The geoid lies about 36 m above the ellipsoid there.
        assert!((ellipsoidal - height_m - 36.0).abs() < 1.0, "{line}");
        let mut same = *record;
        same.position = plain.position;
        assert_eq!(same, *plain);
    }
}

/// The common solution of each record of a stored file.
fn solutions(name: &str) -> Vec<Solution> {
    read_file(name)
        .0
        .iter()
        .map(|record| record.to_solution().unwrap_or_else(|| panic!("{record:?}")))
        .collect()
}

/// Asserts equal times and each value of `values` within `bound` of the other file.
fn assert_solutions_near<const N: usize>(
    a: &[Solution],
    b: &[Solution],
    values: impl Fn(&Solution) -> [f64; N],
    bound: f64,
) {
    assert!(!a.is_empty() && a.len() == b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.time, b.time);
        assert_eq!((a.status, a.satellites), (b.status, b.satellites));
        for (x, y) in values(a).into_iter().zip(values(b)) {
            assert!((x - y).abs() <= bound, "{x} against {y} at {:?}", a.time);
        }
    }
}

fn position(solution: &Solution) -> [f64; 3] {
    solution.position.into_array()
}

fn velocity(solution: &Solution) -> Velocity {
    solution.velocity.unwrap()
}

fn terms(m: [[f64; 3]; 3]) -> [f64; 9] {
    let [[a, b, c], [d, e, f], [g, h, i]] = m;
    [a, b, c, d, e, f, g, h, i]
}

// Each bound below is half of the print step of a value in one file plus half of it in
// the other file: 5e-10 degrees (5.6e-5 m on the ground) for degrees, 5e-5 m for metres,
// 5e-6 seconds of arc (1.55e-4 m), 5e-6 m/s for a velocity.

/// Degrees file against XYZ file (m).
const DEGREES_BOUND_M: f64 = 1.5e-4;
/// East, north, up file with its base in degrees against XYZ file (m).
const BASELINE_BOUND_M: f64 = 2.4e-4;
/// The same with the base in degrees, minutes and seconds (m).
const BASELINE_DMS_BOUND_M: f64 = 3.7e-4;
/// Velocity in north, east, up against velocity in XYZ (m/s).
const VELOCITY_BOUND: f64 = 1.5e-5;
/// A covariance term is a squared root. Its error is 2 times the root times the half
/// step, with 3 terms on the side that is turned and 1 on the other side. The largest
/// roots are about 4 m and 0.17 m/s (m2 and m2/s2).
const COVARIANCE_BOUND: f64 = 1.6e-3;
const VELOCITY_COVARIANCE_BOUND: f64 = 7e-6;

#[test]
fn degrees_become_the_position_of_the_xyz_file() {
    let xyz = solutions("pos_form_xyz.pos");
    let llh = solutions("pos_form_llh.pos");
    assert_solutions_near(&llh, &xyz, position, DEGREES_BOUND_M);
}

#[test]
fn baseline_plus_base_equals_xyz() {
    let xyz = solutions("pos_form_xyz.pos");
    for (name, bound) in [
        ("pos_form_enu.pos", BASELINE_BOUND_M),
        ("pos_form_enu_dms.pos", BASELINE_DMS_BOUND_M),
    ] {
        assert_solutions_near(&solutions(name), &xyz, position, bound);
    }
}

/// The records of the run with velocity in degrees and in XYZ: the same epochs.
fn velocity_runs() -> (Vec<Solution>, Vec<Solution>) {
    let xyz = solutions("pos_form_vel_xyz.pos");
    let mut degrees = solutions("spp_vel_str1.pos");
    degrees.truncate(xyz.len());
    (degrees, xyz)
}

#[test]
fn velocity_is_turned_as_the_xyz_file_has_it() {
    let (degrees, xyz) = velocity_runs();
    assert_solutions_near(&degrees, &xyz, |s| velocity(s).ecef, VELOCITY_BOUND);
}

#[test]
fn covariance_equals_xyz_file() {
    let (degrees, xyz) = velocity_runs();
    // The six roots of the first line of the XYZ file, squared with their sign. Both
    // files are turned by the same code, so this holds them to the text.
    let first = |[x, y, z, xy, yz, zx]: [f64; 6]| {
        let square = |v: f64| v * v.abs();
        terms([[x, xy, zx], [xy, y, yz], [zx, yz, z]].map(|row| row.map(square)))
    };
    let roots = [2.8713, 2.0557, 2.7593, -1.7828, -1.6708, 2.2528];
    assert_eq!(terms(xyz[0].covariance), first(roots));
    let roots = [0.11846, 0.08177, 0.11913, -0.07041, -0.07192, 0.09457];
    assert_eq!(terms(velocity(&xyz[0]).covariance), first(roots));
    let position = |s: &Solution| terms(s.covariance);
    assert_solutions_near(&degrees, &xyz, position, COVARIANCE_BOUND);
    let velocity = |s: &Solution| terms(velocity(s).covariance);
    assert_solutions_near(&degrees, &xyz, velocity, VELOCITY_COVARIANCE_BOUND);
}

#[test]
fn a_file_with_no_ecef_position_gives_no_solution() {
    for name in ["pos_form_enu_nobase.pos", "pos_form_geoid.pos"] {
        let records = read_file(name).0;
        assert!(!records.is_empty(), "{name}");
        for record in records {
            assert_eq!(record.to_solution(), None, "{name}");
        }
    }
}
