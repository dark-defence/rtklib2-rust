//! The RTK engine with antenna corrections against the stored output of the C program.
//!
//! Source of every expected value: the C program `rnx2rtkp` built from the reference commit
//! and the runs of `testdata/reference/commands.txt` (section 42; the folder `stable` of
//! section 45 where it has the file), and for the ionosphere-free combination the matrix of
//! a trace (section 60).
//!
//! In a release build on macOS ARM64 every solution line must equal the C text. In every
//! other build a line must have the time, status, number of satellites and age of C and lie
//! within one print step of its position and deviations.

mod common;
mod rtk_harness;

use common::{DEVIATION_BOUND, parse_pos_lines, read_stable_or_original_text, testdata};
use rtk_harness::{
    RtkRun, check_post_lines, pair_options, read_post_run, read_rtk_run, solve_post_run,
};
use rtklib2_core::rtk::{DoubleDifference, DoubleDifferencePass, ResidualKind, Rtk};
use rtklib2_formats::antex::{AntennaFile, AntennaMatch, read_antenna_file};
use rtklib2_formats::options::read_options_file;

const GPS: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920.05o",
    "rinex/07590920.05n",
];
const MULTI: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// Runs `post_<name>.conf` and checks it against `post_<name>.pos`, which must have `lines`
/// solution lines, `fixed` of them with a fixed solution.
fn check(name: &str, inputs: [&str; 3], lines: usize, fixed: usize) {
    let text = read_stable_or_original_text(&format!("post_{name}.pos"));
    let c = parse_pos_lines(&text);
    assert_eq!(c.len(), lines, "{name}: lines of the C file");
    assert_eq!(
        c.iter().filter(|line| line.q == 1).count(),
        fixed,
        "{name}: fixed lines of the C file"
    );
    let (run, direction) = read_post_run(name, inputs, None);
    let solutions = solve_post_run(&run, direction);
    check_post_lines(name, &text, &solutions, DEVIATION_BOUND);
}

/// Offsets of two antenna models, names from the headers, five systems.
#[test]
fn offsets_of_two_antennas_with_names_from_the_headers() {
    check("ant_offset", MULTI, 120, 0);
}

/// The phase center variation and the integer search.
#[test]
fn variation_with_an_integer_search() {
    check("ant_pcv", MULTI, 120, 118);
}

/// The delta of the header counts with no antenna of the file.
#[test]
fn delta_of_the_header_without_an_antenna() {
    check("ant_star", MULTI, 120, 0);
}

/// Antenna names and deltas of the options, the L5 phase center and an unknown radome.
#[test]
fn names_and_deltas_of_the_options() {
    check("ant_name", MULTI, 120, 0);
}

/// A file of the NGS format, with a blank radome.
#[test]
fn antennas_of_an_ngs_file() {
    check("ant_ngs", GPS, 120, 0);
}

/// The satellites of epoch 0 of the run `gps_iflc` and the antenna correction (m) that C
/// gives each receiver: the matrix `y` without antennas minus the one with them
/// (`commands.txt`, section 60). Each entry is (PRN, base, rover).
const C_CORRECTIONS: [(u8, f64, f64); 7] = [
    (7, -0.010, -0.076),
    (8, -0.016, -0.120),
    (11, -0.044, -0.320),
    (19, -0.034, -0.200),
    (20, -0.043, -0.272),
    (24, -0.034, -0.204),
    (28, -0.043, -0.250),
];

/// Bound of a double difference of these corrections (m): four values of 1 mm steps.
const CORRECTION_BOUND: f64 = 0.004;

/// The rows of the first pass of the first epoch.
fn first_pass(run: &RtkRun) -> Vec<DoubleDifference> {
    let mut rtk = Rtk::new(pair_options(run)).expect("options");
    rtk.solve(
        &run.rover[0],
        &run.engine_base(0),
        &run.base_position,
        &run.nav,
    )
    .expect("a solution");
    rtk.double_differences()
        .iter()
        .filter(|row| row.pass == DoubleDifferencePass::Iteration(0))
        .cloned()
        .collect()
}

/// The ionosphere-free combination takes the corrections of both slots: each row of the
/// first pass moves by minus the double difference of the C corrections.
#[test]
fn ionosphere_free_rows_move_by_the_combined_corrections() {
    let without = read_rtk_run("gps_iflc");
    let mut with = read_rtk_run("gps_iflc");
    let changes = [
        ("pos1-posopt2", "on"),
        ("ant1-anttype", "TRM29659.00     SCIS"),
        ("ant2-anttype", "TRM29659.00     SCIS"),
        ("ant1-antdele", "0.01"),
        ("ant1-antdeln", "-0.02"),
        ("ant1-antdelu", "0.3"),
        ("file-rcvantfile", "testdata/antenna/igs14_cut.atx"),
    ];
    for (key, value) in changes {
        with.conf.retain(|(name, _)| name != key);
        with.conf.push((key.to_string(), value.to_string()));
    }
    let (before, after) = (first_pass(&without), first_pass(&with));
    assert_eq!(before.len(), 2 * (C_CORRECTIONS.len() - 1), "rows");
    assert_eq!(after.len(), before.len(), "rows with antennas");
    let of = |prn: u8| {
        let entry = C_CORRECTIONS.iter().find(|entry| entry.0 == prn);
        entry
            .map(|&(_, base, rover)| rover - base)
            .expect("a satellite")
    };
    let mut kinds = [0, 0];
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(
            (before.reference, before.satellite, before.kind),
            (after.reference, after.satellite, after.kind)
        );
        kinds[usize::from(before.kind == ResidualKind::Code)] += 1;
        let want = -(of(before.reference.prn()) - of(before.satellite.prn()));
        let moved = after.residual - before.residual;
        assert!(
            (moved - want).abs() <= CORRECTION_BOUND,
            "{} {:?}: moved {moved}, want {want}",
            before.satellite,
            before.kind
        );
    }
    assert_eq!(kinds, [6, 6], "phase and code rows");
}

/// The option files of the five runs: `rtk_options_with_antennas` gives the options of the
/// harness, and lists no key of an antenna.
#[test]
fn option_files_give_the_options_of_the_runs() {
    for (name, inputs) in [
        ("ant_offset", MULTI),
        ("ant_pcv", MULTI),
        ("ant_star", MULTI),
        ("ant_name", MULTI),
        ("ant_ngs", GPS),
    ] {
        let path = testdata(&format!("reference/post_{name}.conf"));
        let (set, _) = read_options_file(path).expect("option file");
        let file = set.get("file-rcvantfile").expect("a key").to_string();
        // The run with the type `*` has no antenna file.
        let file = match file.strip_prefix("testdata/") {
            Some(path) => read_antenna_file(testdata(path)).expect("antenna file"),
            None => AntennaFile::default(),
        };
        let (run, _) = read_post_run(name, inputs, None);
        let (options, setups, unsupported) =
            set.rtk_options_with_antennas(&run.stations[0], &run.stations[1], &file);
        assert_eq!(options, pair_options(&run), "{name}");
        let antennas = |key: &str| {
            key.starts_with("ant") && !key.contains("-pos")
                || ["pos1-posopt2", "file-rcvantfile"].contains(&key)
        };
        assert!(
            !unsupported.iter().any(|value| antennas(value.key)),
            "{name}: {unsupported:?}"
        );
        if name == "ant_name" {
            let found: Vec<_> = setups
                .iter()
                .map(|setup| (setup.asked.as_str(), setup.name.as_str(), setup.matched))
                .collect();
            assert_eq!(
                found,
                [
                    (
                        "CNTAT340        NONE",
                        "CNTAT340        NONE",
                        Some(AntennaMatch::Exact)
                    ),
                    (
                        "ASH701945C_M    OLGA",
                        "ASH701945C_M    NONE",
                        Some(AntennaMatch::OtherRadome)
                    ),
                ]
            );
        }
    }
}
