//! Satellite antennas, nadir variation and phase wind-up against RTKLIB-EX.
//!
//! `testdata/reference/satellite_antennas.txt` holds the values that the functions of
//! RTKLIB-EX (commit 62d4677, unchanged) gave for the made-up antenna files
//! `testdata/antenna/sat_cases.atx` and `sat_twin.atx`, and for made-up satellite orbits
//! (`testdata/reference/commands.txt`, section 72). The twin holds the sections of the
//! cases that belong by carrier to the slots 0, 1 and 2, with the frequency numbers that
//! RTKLIB-EX puts into those slots. For the known difference KD-AN5 the port reads the
//! cases, and its values must be those of RTKLIB-EX for the twin. `rtk_satant_static.pos` is the file
//! that its program `rnx2rtkp` wrote with the antennas of `sat_run.atx` for the made-up
//! observations of two stations 3,500 km apart.
//!
//! `testdata/antenna/igs14_satellites.atx` holds 13 satellite antennas of the IGS file
//! `igs14.atx` (section 72). For GPS and GLONASS the port gives the values of
//! RTKLIB-EX. The entries of `E01` and `J02` have a zenith step of 0.5 degrees: their
//! offsets and type are those of RTKLIB-EX, and their variations are the values of the
//! file at the whole degrees, while RTKLIB-EX takes the first 19 numbers of a row as
//! those values (known difference KD-AN3). For BeiDou and NavIC the expected values are those of the
//! sections of the file that belong to the carriers (KD-AN5).

mod common;
mod rtk_harness;

use std::ops::ControlFlow;

use common::{DEVIATION_BOUND, read_bytes, read_reference_text, str1_nav, testdata};
use rtk_harness::{check_post_values, read_obs_step};
use rtklib2_core::attitude::phase_windup;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::post::{PostInput, process};
use rtklib2_core::precise::{PreciseProducts, SatelliteAntenna};
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use rtklib2_formats::antex::{AntennaFile, read_antenna_file};
use rtklib2_formats::options::read_options_file;
use rtklib2_formats::sp3::read_sp3;

/// The file of the values of RTKLIB-EX.
const REFERENCE: &str = "satellite_antennas.txt";

/// The made-up antenna file that the port reads.
const CASES: &str = "sat_cases.atx";

/// The antenna file with real satellite sections.
const REAL: &str = "igs14_satellites.atx";

/// The twin of [`CASES`], whose values of RTKLIB-EX are those of the port (KD-AN5).
const TWIN: &str = "sat_twin.atx";

/// Bound of an antenna offset (m). The largest difference seen is 0 on the platform of
/// the values.
const OFFSET_BOUND_M: f64 = 1e-9;

/// Bound of a nadir variation (m). With each arc cosine of RTKLIB-EX moved by up to a unit
/// in the last place the values moved by up to 6.9e-18 m.
const NADIR_BOUND_M: f64 = 1e-15;

/// Bound of a phase wind-up (cycles). With each sine, cosine, tangent, arc tangent and
/// arc cosine of RTKLIB-EX moved by up to a unit in the last place the values moved by up
/// to 1.9e-12 cycles.
const WINDUP_BOUND_CYCLES: f64 = 5e-11;

/// The words of the lines of one kind, without the kind.
fn lines(kind: &str) -> Vec<Vec<String>> {
    read_reference_text(REFERENCE)
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            (words.next() == Some(kind)).then(|| words.map(str::to_owned).collect())
        })
        .collect()
}

/// The lines of one kind of one antenna file, without the kind and the file name.
fn lines_of(kind: &str, file: &str) -> Vec<Vec<String>> {
    lines(kind)
        .into_iter()
        .filter(|words| words[0] == file)
        .map(|words| words[1..].to_vec())
        .collect()
}

fn numbers(words: &[String]) -> Vec<f64> {
    words.iter().map(|w| w.parse().unwrap()).collect()
}

/// The time of two words: whole seconds since 1970 and the fraction.
fn time(words: &[String]) -> Time {
    Time::from_parts(words[0].parse().unwrap(), words[1].parse().unwrap()).unwrap()
}

fn position(values: &[f64]) -> EcefPosition {
    EcefPosition::try_new(values[0], values[1], values[2]).unwrap()
}

fn cases() -> AntennaFile {
    let file = read_antenna_file(testdata("antenna").join(CASES)).unwrap();
    assert_eq!(file.notes, []);
    file
}

fn antenna_at(file: &AntennaFile, satellite: &str, at: Time) -> Option<SatelliteAntenna> {
    let satellite: Satellite = satellite.parse().unwrap();
    file.satellite_antennas(at)
        .into_iter()
        .find(|(held, _)| *held == satellite)
        .map(|(_, antenna)| antenna)
}

/// Compares an antenna with the values of an `entry` line after the satellite: whether
/// there is one, then the offsets and the variations of the slots 0 to 2 and the type.
/// The port holds the offsets of the slots 0 and 1.
fn assert_entry(got: Option<SatelliteAntenna>, want: &[String], case: &str) {
    if want[0] == "0" {
        assert_eq!(got, None, "{case}");
        return;
    }
    let got = got.unwrap_or_else(|| panic!("no antenna: {case}"));
    let values = numbers(&want[1..67]);
    let bits = |v: &[f64]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    for (slot, offset) in got.offsets.iter().enumerate() {
        assert_eq!(
            bits(offset),
            bits(&values[3 * slot..3 * slot + 3]),
            "{case}: offset {slot}"
        );
    }
    for (slot, row) in got.variations[..3].iter().enumerate() {
        let start = 9 + 19 * slot;
        assert_eq!(
            bits(row),
            bits(&values[start..start + 19]),
            "{case}: variation {slot}"
        );
    }
    assert_eq!(got.satellite_type, want[67..].join(" "), "{case}");
}

/// The entry lines of one file, of the day of the runs or of the other times.
fn entry_lines(file: &str, of_the_run_day: bool) -> Vec<Vec<String>> {
    let day = "1793059200";
    lines_of("entry", file)
        .into_iter()
        .filter(|words| (words[0] == day) == of_the_run_day)
        .collect()
}

#[test]
fn entries() {
    let file = cases();
    let lines = entry_lines(TWIN, true);
    assert_eq!(lines.len(), 16);
    for words in lines {
        let got = antenna_at(&file, &words[2], time(&words[..2]));
        assert_entry(got, &words[3..], &words[2]);
    }
}

/// The slot 3, which RTKLIB-EX does not have, holds the variation of its section, in mm
/// in the file: the expected values are the first numbers of those rows of the cases
/// (KD-AN5).
#[test]
fn the_fourth_slot_takes_its_own_section() {
    let file = cases();
    let day = Time::from_parts(1_793_059_200, 0.0).unwrap();
    for (satellite, first_mm) in [
        ("J01", 8.0),
        ("E01", 5.0),
        ("C06", 7.0),
        ("C19", 6.0),
        ("C25", 5.0),
    ] {
        let antenna = antenna_at(&file, satellite, day).unwrap();
        let got = antenna.variations[3][0];
        assert_eq!(got, first_mm * 1e-3, "{satellite}");
    }
    let antenna = antenna_at(&file, "G03", day).unwrap();
    assert_eq!(antenna.variations[3], [0.0; 19]);
}

#[test]
fn choice_by_time() {
    let file = cases();
    // Only GPS entries have more than one time: the same in both files.
    let lines = entry_lines(CASES, false);
    assert_eq!(lines.len(), 22);
    for words in lines {
        let got = antenna_at(&file, &words[2], time(&words[..2]));
        assert_entry(got, &words[3..], &words[..3].join(" "));
    }
}

#[test]
fn antenna_offsets() {
    let file = cases();
    let lines = lines_of("offset", TWIN);
    assert_eq!(lines.len(), 64);
    let mut largest = 0.0_f64;
    for words in lines {
        let at = time(&words[..2]);
        let values = numbers(&words[3..]);
        // The antenna of the day of the runs; a satellite with none has no offset.
        let day = Time::from_parts(1_793_059_200, 0.0).unwrap();
        let antenna = antenna_at(&file, &words[2], day).unwrap_or_default();
        let satellite = words[2].parse().unwrap();
        let got = antenna.offset(satellite, at, position(&values));
        for (got, want) in got.as_array().iter().zip(&values[3..]) {
            largest = largest.max((got - want).abs());
            assert!((got - want).abs() <= OFFSET_BOUND_M, "{}", words.join(" "));
        }
    }
    println!("largest difference of an offset: {largest:e} m");
}

#[test]
fn nadir_variation() {
    let file = cases();
    let lines = lines_of("nadir", TWIN);
    assert_eq!(lines.len(), 238);
    let mut largest = 0.0_f64;
    for words in lines {
        let antenna = antenna_at(&file, &words[2], time(&words[..2])).unwrap();
        let values = numbers(&words[4..]);
        let got = antenna.range_corrections(position(&values), position(&values[3..]));
        for (got, want) in got[..3].iter().zip(&values[6..]) {
            largest = largest.max((got - want).abs());
            assert!((got - want).abs() <= NADIR_BOUND_M, "{}", words.join(" "));
        }
    }
    println!("largest difference of a nadir variation: {largest:e} m");
}

#[test]
fn phase_windup_equals_c() {
    let lines = lines("windup");
    assert_eq!(lines.len(), 796);
    let (mut largest, mut without) = (0.0_f64, 0);
    for words in lines {
        let values = numbers(&words[2..12]);
        let velocity = [values[3], values[4], values[5]];
        let previous: f64 = words[11].parse().unwrap();
        let got = phase_windup(
            time(&words[..2]),
            position(&values),
            velocity,
            position(&values[6..]),
            previous,
        );
        if words[12] == "0" {
            assert_eq!(got, None, "{}", words.join(" "));
            without += 1;
            continue;
        }
        let got = got.unwrap_or_else(|| panic!("no wind-up: {}", words.join(" ")));
        let want: f64 = words[13].parse().unwrap();
        largest = largest.max((got - want).abs());
        assert!(
            (got - want).abs() <= WINDUP_BOUND_CYCLES,
            "{got} {}",
            words.join(" ")
        );
    }
    assert_eq!(without, 3);
    println!("largest difference of a phase wind-up: {largest:e} cycles");
}

fn real() -> AntennaFile {
    read_antenna_file(testdata("antenna").join(REAL)).unwrap()
}

/// Offset (m, x, y, z) and variations (m) of one frequency section of the entry of a
/// satellite, taken from the text of [`REAL`]; zeros for a section that the entry does
/// not have. The variation at a whole degree is the number of the row at that angle,
/// by the zenith step of the entry; the last number of a short row holds further on.
fn file_section(satellite: &str, code: &str) -> ([f64; 3], [f64; 19]) {
    let text = std::fs::read_to_string(testdata("antenna").join(REAL)).unwrap();
    let entry = text
        .split("START OF ANTENNA")
        .find(|block| {
            block.lines().any(|line| {
                line.ends_with("TYPE / SERIAL NO") && line.get(20..23) == Some(satellite)
            })
        })
        .unwrap();
    let (mut offset, mut variations) = ([0.0; 3], [0.0; 19]);
    let grid = entry
        .lines()
        .find(|line| line.ends_with("ZEN1 / ZEN2 / DZEN"))
        .unwrap();
    let step: f64 = grid.split_whitespace().nth(2).unwrap().parse().unwrap();
    let steps_per_degree = (1.0 / step).round() as usize;
    let mut inside = false;
    for line in entry.lines() {
        if line.ends_with("START OF FREQUENCY") {
            inside = line.trim_start().starts_with(code);
        } else if inside && line.ends_with("NORTH / EAST / UP") {
            for (value, word) in offset.iter_mut().zip(line.split_whitespace()) {
                *value = word.parse::<f64>().unwrap() * 1e-3;
            }
        } else if inside && line.trim_start().starts_with("NOAZI") {
            let row: Vec<&str> = line.split_whitespace().skip(1).collect();
            for (degree, value) in variations.iter_mut().enumerate() {
                let place = (degree * steps_per_degree).min(row.len() - 1);
                *value = row[place].parse::<f64>().unwrap() * 1e-3;
            }
        }
    }
    (offset, variations)
}

/// Largest difference (m) between the variations of the port and of RTKLIB-EX at the
/// nadir angles 0 to 14 degrees, those of a receiver on the Earth. Both are linear
/// between whole degrees, so the largest one is at a whole degree.
fn largest_to_c(got: &SatelliteAntenna, c_values: &[f64]) -> [f64; 3] {
    std::array::from_fn(|slot| {
        let c_row = &c_values[9 + 19 * slot..][..15];
        got.variations[slot]
            .iter()
            .zip(c_row)
            .map(|(port, c)| (port - c).abs())
            .fold(0.0, f64::max)
    })
}

/// The sections that belong to the slots 0, 1 and 2 by their carriers.
fn carrier_sections(satellite: &str) -> Option<[&'static str; 3]> {
    match &satellite[..1] {
        "C" => Some(["C02", "C07", "C05"]),
        "I" => Some(["I05", "I09", "I01"]),
        _ => None,
    }
}

/// The sections of the slots 0 to 3 of an entry with a zenith step of 0.5 degrees, and
/// the difference to RTKLIB-EX (mm) in the slots 0, 1 and 2, as measured.
fn half_degree_sections(satellite: &str) -> Option<([&'static str; 4], [f64; 3])> {
    match satellite {
        "E01" => Some((["E01", "E07", "E05", "E06"], [0.88, 0.12, 0.27])),
        "J02" => Some((["J01", "J02", "J05", "J06"], [5.64, 0.91, 0.46])),
        _ => None,
    }
}

#[test]
fn entries_of_real_sections() {
    let file = real();
    let notes: Vec<_> = file.notes.iter().map(|note| note.kind).collect();
    assert_eq!(notes, []);
    assert_eq!(file.satellites.len(), 13);
    let lines = lines_of("entry", REAL);
    assert_eq!(lines.len(), 33);
    let mut found = 0;
    for words in lines {
        let (satellite, want, case) = (words[2].as_str(), &words[3..], words[..3].join(" "));
        let got = antenna_at(&file, satellite, time(&words[..2]));
        if want[0] == "0" {
            assert_eq!(got, None, "{case}");
            continue;
        }
        found += 1;
        let got = got.unwrap_or_else(|| panic!("no antenna: {case}"));
        assert_eq!(got.satellite_type, want[67..].join(" "), "{case}");
        if let Some(codes) = carrier_sections(satellite) {
            for (slot, code) in codes.into_iter().enumerate() {
                let (offset, variations) = file_section(satellite, code);
                if let Some(got) = got.offsets.get(slot) {
                    assert_eq!(*got, offset, "{case}: offset {code}");
                }
                assert_eq!(got.variations[slot], variations, "{case}: {code}");
            }
        } else if let Some((codes, apart_mm)) = half_degree_sections(satellite) {
            let values = numbers(&want[1..67]);
            assert_eq!(got.offsets.concat(), values[..6], "{case}");
            for (slot, code) in codes.into_iter().enumerate() {
                let (_, variations) = file_section(satellite, code);
                assert_eq!(got.variations[slot], variations, "{case}: {code}");
            }
            let apart = largest_to_c(&got, &values);
            println!("{satellite}: {apart:?} m from the variations of RTKLIB-EX");
            for (apart, want_mm) in apart.into_iter().zip(apart_mm) {
                assert!((apart * 1e3 - want_mm).abs() < 1e-9, "{case}: {apart}");
            }
        } else {
            assert_entry(Some(got), want, &case);
        }
    }
    assert_eq!(found, 25);
}

// The frequencies of B1I and B2I (MHz) give the factor of the second offset in the
// ionosphere-free combination. The two offsets of BeiDou that RTKLIB-EX takes are
// those of the sections `C01` and `C02`, so its result differs by that factor times
// the difference of `C07` and `C02`. For NavIC RTKLIB-EX has no offset, so the
// difference is the whole offset (both sections are equal).
#[test]
fn antenna_offsets_of_real_sections() {
    let file = real();
    // The day of the offsets: 2018, and 2026 for `C38`, which starts in 2019.
    let lines = lines_of("offset", REAL);
    assert_eq!(lines.len(), 36);
    let (b1, b2) = (1561.098_f64, 1207.14_f64);
    let factor = b2 * b2 / (b1 * b1 - b2 * b2);
    let length = |v: [f64; 3]| v.iter().map(|v| v * v).sum::<f64>().sqrt();
    for words in lines {
        let satellite = words[2].as_str();
        let values = numbers(&words[3..]);
        let day = if satellite == "C38" {
            1_793_059_200
        } else {
            1_514_764_800
        };
        let day = Time::from_parts(day, 0.0).unwrap();
        let antenna = antenna_at(&file, satellite, day).unwrap();
        let got = antenna.offset(
            satellite.parse().unwrap(),
            time(&words[..2]),
            position(&values),
        );
        let got = got.into_array();
        let apart = length([0, 1, 2].map(|i| got[i] - values[3 + i]));
        let want = match satellite {
            "C19" | "C38" => {
                let (b1i, _) = file_section(satellite, "C02");
                let (b2i, _) = file_section(satellite, "C07");
                factor * length([0, 1, 2].map(|i| b2i[i] - b1i[i]))
            }
            "I01" => {
                assert_eq!(values[3..], [0.0; 3], "{satellite}");
                length(file_section(satellite, "I05").0)
            }
            _ => 0.0,
        };
        println!("{satellite}: {apart} m from RTKLIB-EX");
        assert!(
            (apart - want).abs() <= OFFSET_BOUND_M,
            "{apart} {want} {}",
            words.join(" ")
        );
    }
}

#[test]
fn rtk_run_with_satellite_antennas_equals_c() {
    let (set, notes) = read_options_file(testdata("reference/rtk_satant_static.conf")).unwrap();
    assert_eq!(notes, []);
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let rover = read_obs_step("tides/longa.obs", None).epochs;
    let base = read_obs_step("tides/longb.obs", None).epochs;
    let file = read_antenna_file(testdata("antenna/sat_run.atx")).unwrap();
    assert_eq!(file.notes, []);
    let solve = |antennas: Vec<(Satellite, SatelliteAntenna)>| -> Vec<Solution> {
        let mut products = PreciseProducts::default();
        let orbits = read_sp3(read_bytes("precise/str1_made_up.sp3").as_slice()).unwrap();
        products.orbits.add(orbits).unwrap();
        products.antennas = antennas;
        let mut nav = str1_nav();
        nav.set_precise(Some(products));
        let input = PostInput::relative(&rover, &base, set.base_position().unwrap(), &nav);
        let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).unwrap();
        result.solutions
    };
    let antennas = file.satellite_antennas(rover[0].time);
    assert_eq!(antennas.len(), 18);
    let solutions = solve(antennas);
    assert_eq!(solutions.len(), 20);
    check_post_values(
        "rtk_satant_static.pos",
        &read_reference_text("rtk_satant_static.pos"),
        &solutions,
        DEVIATION_BOUND,
    );
    // The antennas move the positions by centimetres, far above the bound.
    let without = solve(Vec::new());
    let moved = solutions.iter().zip(&without).all(|(a, b)| {
        let (a, b) = (a.position.into_array(), b.position.into_array());
        a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.001)
    });
    assert!(moved);
}
