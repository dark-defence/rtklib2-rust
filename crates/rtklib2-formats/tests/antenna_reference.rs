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

// Expected values: the corrections of the slots 0 and 1 that the C program prints
// (trace level 4, lines `antmodel: azel=` and `dant=`) in the run `post_ant_pcv`. The
// bound is half a print step of 1 mm and the angles with one decimal.
#[test]
fn range_corrections_agree_with_the_c_program() {
    let file = antex();
    let rover = entry(&file, "LEIAR25.R3      NONE");
    let base = entry(&file, "ASH701945C_M    NONE");
    for (azimuth, elevation, want_rover, want_base) in [
        (138.6, 15.2, [-0.043, -0.041], [-0.023, -0.032]),
        (214.1, 31.5, [-0.084, -0.087], [-0.056, -0.068]),
        (136.9, 44.8, [-0.112, -0.116], [-0.075, -0.092]),
        (240.7, 65.8, [-0.144, -0.147], [-0.091, -0.115]),
        (52.2, 86.7, [-0.161, -0.159], [-0.094, -0.123]),
    ] {
        let got = corrections(rover, [0.0; 3], azimuth, elevation, true);
        assert_near(&got, &want_rover, 0.0007, &format!("rover {azimuth}"));
        let got = corrections(base, [0.0, 0.0, 0.004], azimuth, elevation, true);
        assert_near(&got, &want_base, 0.0007, &format!("base {azimuth}"));
    }
}
