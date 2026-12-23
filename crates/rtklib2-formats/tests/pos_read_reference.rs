//! [`PosReader`] against the solution files of the RTKLIB-EX program `rnx2rtkp` that are
//! stored under `testdata/reference/`; `testdata/reference/commands.txt` holds the runs.
//!
//! The expected value of a field is the text of the column with the same name in the
//! column line of the same file. The test finds a column by its name, the reader takes
//! it by its position.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::time::Time;
use rtklib2_formats::pos::{PosPosition, PosReader, PosRecord};
use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};

/// Folder of the stored files, from the folder of this crate.
const REFERENCE_DIR: &str = "../../testdata/reference";

/// Stored files in a form that the reader gives an error for: calendar time, UTC, JST,
/// degrees-minutes-seconds, other separators and the height above the geoid.
const UNREAD_FORMS: [&str; 12] = [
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
];

/// Number of stored files that the walk must find at least, so an empty walk fails.
const FILES_AT_LEAST: usize = 36;

/// The `.pos` files below `folder` without [`UNREAD_FORMS`], sorted.
fn stored_files(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            stored_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "pos")
            && !UNREAD_FORMS.contains(&name_of(&path))
        {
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
    velocity_cross: ["sdvne", "sdvun", "sdveu"],
};

/// The values of one data line, found by column name.
struct Row<'a> {
    columns: &'a [&'a str],
    fields: Vec<&'a str>,
}

impl Row<'_> {
    /// The text of the column as a number. The time takes the first two fields, so a
    /// later column is one field to the right of its place in the column line.
    fn number(&self, column: &str) -> Option<f64> {
        let place = self.columns.iter().position(|name| *name == column)?;
        Some(self.fields[place + 1].parse().unwrap())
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
        let data: Vec<&str> = text.lines().filter(|l| !l.starts_with('%')).collect();
        let records: Vec<PosRecord> = PosReader::open(&path)
            .unwrap()
            .map(|record| record.unwrap_or_else(|e| panic!("{file}: {e}")))
            .collect();
        assert_eq!(records.len(), data.len(), "{file}");
        for (record, line) in records.iter().zip(data) {
            let row = Row {
                columns: &columns,
                fields: line.split_whitespace().collect(),
            };
            let time = Time::from_gps_week(
                row.fields[0].parse().unwrap(),
                row.fields[1].parse().unwrap(),
            )
            .unwrap();
            assert_eq!(record.time, time, "{file}: {line}");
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
