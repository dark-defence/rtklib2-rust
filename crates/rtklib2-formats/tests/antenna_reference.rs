//! The antenna readers and the antenna model on the stored files of
//! `testdata/antenna` (sources in `testdata/reference/commands.txt`, section 42).
//! Expected offsets and variations are the numbers of the files (mm). Expected range
//! corrections follow from them by the antenna model; a second source is the C
//! program RTKLIB-EX for two antennas.

mod common;

use common::testdata;
use rtklib2_core::antenna::ReceiverAntenna;
use rtklib2_core::coord::EnuVector;
use rtklib2_formats::antex::{AntennaFile, CalibratedAntenna, read_antenna_file};

fn antex() -> AntennaFile {
    read_antenna_file(testdata("antenna/igs14_cut.atx")).unwrap()
}

fn ngs() -> AntennaFile {
    read_antenna_file(testdata("antenna/ngs_abs_cut.pcv")).unwrap()
}

/// The entry whose first 20 columns are the name.
fn entry<'a>(file: &'a AntennaFile, name: &str) -> &'a CalibratedAntenna {
    let found = file
        .antennas
        .iter()
        .find(|antenna| antenna.name.get(..20).unwrap_or(&antenna.name).trim_end() == name);
    found.unwrap_or_else(|| panic!("no antenna {name}"))
}

/// Range corrections of an entry with a delta (m); angles in degrees.
fn corrections(
    antenna: &CalibratedAntenna,
    delta: [f64; 3],
    azimuth: f64,
    elevation: f64,
    variation: bool,
) -> [f64; 4] {
    let antenna = ReceiverAntenna {
        delta: EnuVector::from_raw(delta),
        phase_centers: antenna.phase_centers.clone(),
    };
    antenna.range_corrections(azimuth.to_radians(), elevation.to_radians(), variation)
}

fn assert_near(got: &[f64], want: &[f64], bound: f64, what: &str) {
    for (got, want) in got.iter().zip(want) {
        assert!((got - want).abs() <= bound, "{what}: {got} for {want}");
    }
}

// Expected values: the antenna model on the numbers of the two stored files, worked out
// apart from the library.
#[test]
fn range_corrections_of_the_stored_antennas() {
    let atx = antex();
    let ngs = ngs();
    let ash = entry(&atx, "ASH701945C_M    NONE");
    let up4 = [0.0, 0.0, 0.004];
    let cases = [
        (
            ash,
            up4,
            34.8,
            42.8,
            true,
            [
                -0.072225965199,
                -0.089388159537,
                -0.002717765217,
                -0.002717765217,
            ],
        ),
        (
            ash,
            up4,
            34.8,
            42.8,
            false,
            [
                -0.063566365199,
                -0.084041359537,
                -0.002717765217,
                -0.002717765217,
            ],
        ),
        (
            ash,
            [0.03, 0.04, 0.1],
            200.0,
            15.0,
            true,
            [
                -0.002351410978,
                -0.009784824479,
                0.020336013024,
                0.020336013024,
            ],
        ),
        (
            entry(&atx, "CNTAT340        NONE"),
            [0.01, -0.02, 1.5],
            123.4,
            33.3,
            true,
            [
                -0.869649532869,
                -0.866805909753,
                -0.865144831645,
                -0.839713863992,
            ],
        ),
        (
            entry(&atx, "ASH701945C_M    SCIT"),
            [0.0; 3],
            270.0,
            8.0,
            true,
            [-0.009815622799, -0.012737073260, 0.0, 0.0],
        ),
        (
            entry(&ngs, "TRM29659.00"),
            [0.0; 3],
            45.0,
            12.0,
            true,
            [-0.016524942507, -0.023491014349, 0.0, 0.0],
        ),
    ];
    for (case, (antenna, delta, azimuth, elevation, variation, want)) in
        cases.into_iter().enumerate()
    {
        let got = corrections(antenna, delta, azimuth, elevation, variation);
        assert_near(&got, &want, 1e-12, &format!("case {case}"));
    }
}

// Expected values: the corrections of the slots 0 and 1 that the C program prints at
// trace level 4 in the run `post_ant_pcv`, with angles of one decimal (`commands.txt`,
// section 48). The bound is half a print step of 1 mm and half a step of the angles.
#[test]
fn range_corrections_agree_with_the_c_program() {
    let file = antex();
    let base = entry(&file, "LEIAR25.R3      NONE");
    let rover = entry(&file, "ASH701945C_M    NONE");
    for (azimuth, elevation, want_base, want_rover) in [
        (138.6, 15.2, [-0.043, -0.041], [-0.023, -0.032]),
        (214.1, 31.5, [-0.084, -0.087], [-0.056, -0.068]),
        (136.9, 44.8, [-0.112, -0.116], [-0.075, -0.092]),
        (240.7, 65.8, [-0.144, -0.147], [-0.091, -0.115]),
        (52.2, 86.7, [-0.161, -0.159], [-0.094, -0.123]),
    ] {
        let got = corrections(base, [0.0; 3], azimuth, elevation, true);
        assert_near(&got, &want_base, 0.0007, &format!("base {azimuth}"));
        let got = corrections(rover, [0.0, 0.0, 0.004], azimuth, elevation, true);
        assert_near(&got, &want_rover, 0.0007, &format!("rover {azimuth}"));
    }
}

/// Offset (east, north, up) and the variation at 0, 45, 50, 80, 85 and 90 degrees of a
/// slot, all in mm, against the numbers of the file.
fn assert_center(antenna: &CalibratedAntenna, slot: usize, offset: [f64; 3], variation: [f64; 6]) {
    let center = antenna.phase_centers.iter().find(|c| c.slot == slot);
    let center = center.unwrap_or_else(|| panic!("{}: no slot {slot}", antenna.name));
    let what = format!("{} slot {slot}", antenna.name);
    let got = center.offset.into_array();
    assert_near(&got, &offset.map(|mm| mm * 1e-3), 1e-12, &what);
    let got = [0, 9, 10, 16, 17, 18].map(|index| center.variation[index]);
    assert_near(&got, &variation.map(|mm| mm * 1e-3), 1e-12, &what);
}

#[test]
fn the_antex_cut_has_its_receivers_in_order() {
    let file = antex();
    let names: Vec<&str> = file.antennas.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "ASH701945C_M    NONE",
            "ASH701945C_M    SCIT",
            "CNTAT340        NONE",
            "LEIAR25.R3      NONE",
            "TRM29659.00     SCIS",
            "TRM29659.00     NONE",
        ]
    );
    assert!(file.notes.is_empty());
    for antenna in &file.antennas {
        let slots: Vec<usize> = antenna.phase_centers.iter().map(|c| c.slot).collect();
        let want: &[usize] = if antenna.name.starts_with("CNTAT340") {
            &[0, 1, 2]
        } else {
            &[0, 1]
        };
        assert_eq!(slots, want, "{}", antenna.name);
        assert!(antenna.serial.is_empty());
    }
    let ash = entry(&file, "ASH701945C_M    NONE");
    assert_center(
        ash,
        0,
        [-0.69, 0.07, 89.92],
        [0.0, -8.73, -8.57, 4.84, 9.68, 14.89],
    );
    assert_center(
        ash,
        1,
        [0.39, 0.34, 119.15],
        [0.0, -5.36, -5.33, 2.49, 5.58, 9.80],
    );
    // The row of this antenna ends at 80 degrees: its last value holds up to 90.
    assert_center(
        entry(&file, "ASH701945C_M    SCIT"),
        0,
        [-0.43, 0.76, 89.24],
        [0.0, -9.34, -9.18, 3.03, 3.03, 3.03],
    );
    assert_center(
        entry(&file, "CNTAT340        NONE"),
        2,
        [0.63, 0.59, 48.99],
        [0.45, -1.04, 0.04, 0.67, -1.85, -4.67],
    );
    assert_center(
        entry(&file, "LEIAR25.R3      NONE"),
        1,
        [-0.46, 0.34, 159.00],
        [0.0, -4.73, -5.00, 2.32, 5.07, 8.78],
    );
}

#[test]
fn the_ngs_cut_has_its_antennas() {
    let file = ngs();
    assert!(file.notes.is_empty());
    assert_eq!(file.antennas.len(), 8);
    assert_eq!(
        file.antennas[4].name,
        "TRM29659.00          D/M element, chokerings, -radome"
    );
    assert_center(
        &file.antennas[4],
        0,
        [0.0, 1.8, 91.0],
        [0.0, -7.9, -7.7, 5.2, 0.0, 0.0],
    );
    assert_center(
        entry(&file, "TRM29659.00     UNAV"),
        1,
        [-0.7, -0.8, 119.4],
        [0.0, -5.8, -5.8, 3.0, 0.0, 0.0],
    );
}

#[test]
fn the_file_name_chooses_the_reader() {
    let folder = std::env::temp_dir().join(format!("rtklib2-antenna-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let copy = |name: &str, from: &str| {
        let path = folder.join(name);
        std::fs::copy(testdata(from), &path).unwrap();
        read_antenna_file(path).unwrap()
    };
    for name in ["x.atx", "x.ATX"] {
        assert_eq!(copy(name, "antenna/igs14_cut.atx"), antex(), "{name}");
    }
    assert_eq!(copy("x.pcv", "antenna/ngs_abs_cut.pcv"), ngs());
    // An ANTEX file under another name is read as an NGS file: no antenna.
    assert_ne!(copy("x.txt", "antenna/igs14_cut.atx"), antex());
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(read_antenna_file(folder.join("x.atx")).is_err());
}
