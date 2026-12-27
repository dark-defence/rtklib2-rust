//! Checks of the stored inputs and the stored C output of the RTK float runs.
//!
//! Source of every expected number: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (section 13: inputs, section 14: runs and
//! counts, section 15: line formats). The test reads each stored file with the parsers of
//! `tests/common/mod.rs` and asserts the counts of section 14. It does not run the engine; the
//! tests in `rtk_reference.rs` compare the engine with these files.

mod common;

use common::{
    BASE_LINE_DEVIATION_BOUND, POSITION_BOUND, RTK_MESSAGE_KINDS, RTK_RATIO_BOUND, RTK_RUNS,
    RtkMessage, RtkMessageKind, RtkTraceLine, conf_entries, conf_value, parse_pos_lines,
    parse_rtk_message, parse_rtk_trace_extract, parse_stat, read_bytes, read_original_run_file,
    read_reference_text, read_stable_or_original_text, soundness_counts, stable_file_names,
    testdata, vector_errors,
};
use rtklib2_core::sat::System;
use rtklib2_formats::rinex::read_obs_file;
use std::collections::BTreeSet;

/// The message kinds in the order of the column `messages` of `RUNS`.
const MESSAGE_ORDER: [RtkMessageKind; RTK_MESSAGE_KINDS] = [
    RtkMessageKind::CodeChange,
    RtkMessageKind::SlipForward,
    RtkMessageKind::SlipBackward,
    RtkMessageKind::SlipHalfCycle,
    RtkMessageKind::SlipGeometryFree,
    RtkMessageKind::SlipDoppler,
    RtkMessageKind::OutlierRejected,
    RtkMessageKind::LargeResidual,
    RtkMessageKind::BaseStationPositionError,
    RtkMessageKind::AgeOfDifferentialError,
    RtkMessageKind::NoCommonSatellite,
    RtkMessageKind::RoverPositionError,
    RtkMessageKind::NotEnoughDoubleDifferences,
    RtkMessageKind::FilterError,
    RtkMessageKind::PointPositionError,
    RtkMessageKind::NoBaseObservations,
];

/// Number of keys of an option file (section 13, part (c)).
const CONF_KEYS: usize = 82;

/// Number of epochs of every observation file of these runs.
const EPOCHS: usize = 120;

/// Number of epochs of the base file of 60 s.
const EPOCHS_60S: usize = 60;

/// The base position of the GPS runs, the header of `30400920.05o` (section 13).
const GPS_BASE_XYZ: [&str; 3] = ["-3978242.4348", "3382841.1715", "3649902.7667"];

/// The base position of the multi runs, the header of the STR2 file (section 13).
const STR2_XYZ: [&str; 3] = ["-4467075.2351", "2683011.8470", "-3667007.0409"];

/// The header position of the rover file `07590920.05o` (section 13).
const GPS_ROVER_XYZ: [f64; 3] = [-3976219.5082, 3382372.5671, 3652512.9849];

/// The satellite records of `30400920.05o` (section 13).
const GPS_BASE_RECORDS: usize = 1039;

/// The satellite records of `30400920_60s.05o` (section 13).
const GPS_BASE_60S_RECORDS: usize = 519;

/// The distance of the header positions of the rover and the base of the GPS pair (m, section
/// 13) as the text of `pos2-baselen` in the run `gps_baselen`.
const GPS_BASELINE: &str = "3335.4252";

/// The records of the STR2 file for each system (section 13): G, R, E, J, C.
const STR2_RECORDS: [(System, usize); 5] = [
    (System::Gps, 1268),
    (System::Glonass, 1098),
    (System::Galileo, 859),
    (System::Qzss, 360),
    (System::BeiDou, 2046),
];

/// GPS satellites that STR1 and STR2 both have at the first epoch (section 13).
const COMMON_GPS_AT_FIRST_EPOCH: usize = 11;

/// What section 14 says of one run.
struct RunFacts {
    name: &'static str,
    /// The changes of the option file against `rtk_gps_kin.conf` (GPS runs) or
    /// `rtk_multi_kin.conf` (multi runs), as `key=value`.
    conf_changes: &'static [&'static str],
    /// The size in bytes of the option file.
    conf_size: usize,
    /// The lines of the `.pos` file without the header.
    pos_lines: usize,
    /// The number of lines for each Q from 1 to 5.
    q: [usize; 5],
    /// The lines of the status file: `$POS`, `$VELACC`, `$CLK`, `$ION`, `$TROP`, `$SAT`.
    stat_lines: [usize; 6],
    /// The `$SAT` lines with a reject count of 2 or more.
    rejected_twice: usize,
    /// The extract: lines `3 rtkpos`, message lines, reset lines, outage lines, phase rows, code
    /// rows, baseline rows.
    extract_lines: [usize; 7],
    /// The messages of the extract in the order of `MESSAGE_ORDER`.
    messages: [usize; RTK_MESSAGE_KINDS],
    /// The sizes in bytes of the `.pos`, the `.pos.stat` and the `_trace.txt` file.
    sizes: [usize; 3],
}

/// The counts of section 14 of `testdata/reference/commands.txt`, one row for each run.
const RUNS: [RunFacts; 20] = [
    RunFacts {
        name: "gps_kin",
        conf_changes: &[],
        conf_size: 1984,
        pos_lines: 120,
        q: [0, 119, 0, 1, 0],
        stat_lines: [120, 120, 120, 0, 0, 1504], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 8,
        extract_lines: [120, 47, 1, 2, 2500, 2504, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 36, 7, 0, 0, 0, 0, 0, 0, 4, 0],
        sizes: [16658, 180714, 528349],
    },
    RunFacts {
        name: "gps_static",
        conf_changes: &["pos1-posmode=static"],
        conf_size: 1981,
        pos_lines: 120,
        q: [0, 120, 0, 0, 0],
        stat_lines: [120, 120, 120, 0, 0, 1500], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [16656, 181278, 5934],
    },
    RunFacts {
        name: "gps_nodyn",
        conf_changes: &["pos1-dynamics=off"],
        conf_size: 1985,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 2440, 2440, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174929, 517414],
    },
    RunFacts {
        name: "gps_l1",
        conf_changes: &["pos1-frequency=l1", "pos1-dynamics=off"],
        conf_size: 1982,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 725], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 1, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 102778, 5877],
    },
    RunFacts {
        name: "gps_age",
        conf_changes: &["pos1-dynamics=off", "pos2-maxage=0.005", "out-outsingle=on"],
        conf_size: 1987,
        pos_lines: 115,
        q: [0, 73, 0, 0, 42],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 47, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174938, 8076],
    },
    RunFacts {
        name: "gps_outage",
        conf_changes: &["pos1-dynamics=off", "pos2-aroutcnt=2"],
        conf_size: 1984,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174929, 5932],
    },
    RunFacts {
        name: "gps_reject",
        conf_changes: &["pos1-dynamics=off", "pos2-rejphase=0.02", "pos2-rejcode=2"],
        conf_size: 1987,
        pos_lines: 115,
        q: [0, 37, 0, 78, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 764,
        extract_lines: [120, 1916, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 1751, 160, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174524, 117116],
    },
    RunFacts {
        name: "gps_gf",
        conf_changes: &["pos1-dynamics=off", "pos2-slipthres=0.01"],
        conf_size: 1985,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 33, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 173723, 7688],
    },
    RunFacts {
        name: "gps_mask",
        conf_changes: &["pos1-elmask=30", "pos1-dynamics=off"],
        conf_size: 1985,
        pos_lines: 92,
        q: [0, 92, 0, 0, 0],
        stat_lines: [92, 92, 92, 0, 0, 822], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 28, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 28, 0],
        sizes: [12904, 106228, 7301],
    },
    RunFacts {
        name: "gps_niter",
        conf_changes: &["pos1-dynamics=off", "pos2-niter=3"],
        conf_size: 1985,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 4880, 4880, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174933, 1028894],
    },
    RunFacts {
        name: "gps_iono",
        conf_changes: &["pos1-dynamics=off", "pos1-ionoopt=est-stec"],
        conf_size: 1989,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 725, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 2440, 2440, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 212721, 517414],
    },
    RunFacts {
        name: "gps_ztd",
        conf_changes: &["pos1-dynamics=off", "pos1-tropopt=est-ztd"],
        conf_size: 1988,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 230, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 184046, 5934],
    },
    RunFacts {
        name: "gps_ztdgrad",
        conf_changes: &["pos1-dynamics=off", "pos1-tropopt=est-ztdgrad"],
        conf_size: 1992,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 230, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 184047, 5934],
    },
    RunFacts {
        name: "gps_iflc",
        conf_changes: &["pos1-dynamics=off", "pos1-ionoopt=dual-freq"],
        conf_size: 1990,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 725], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 1, 1220, 1220, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 102341, 260623],
    },
    RunFacts {
        name: "gps_baselen",
        conf_changes: &[
            "pos1-dynamics=off",
            "pos2-baselen=3335.4252",
            "pos2-basesig=0.01",
        ],
        conf_size: 1996,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 2440, 2440, 230], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15986, 174923, 529834],
    },
    RunFacts {
        name: "gps_intp",
        conf_changes: &["pos1-dynamics=off", "pos2-maxage=60", "misc-timeinterp=on"],
        conf_size: 1984,
        pos_lines: 115,
        q: [0, 115, 0, 0, 0],
        stat_lines: [115, 115, 115, 0, 0, 1450], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5, 0, 2, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0],
        sizes: [15990, 174907, 5933],
    },
    RunFacts {
        name: "multi_kin",
        conf_changes: &[],
        conf_size: 1987,
        pos_lines: 120,
        q: [0, 120, 0, 0, 0],
        stat_lines: [120, 120, 120, 0, 0, 8464], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 16, 0, 21, 11530, 11530, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 9, 0, 0, 4, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0],
        sizes: [16730, 824980, 2348592],
    },
    RunFacts {
        name: "multi_static",
        conf_changes: &["pos1-posmode=static", "pos1-dynamics=on"],
        conf_size: 1983,
        pos_lines: 120,
        q: [0, 120, 0, 0, 0],
        stat_lines: [120, 120, 120, 0, 0, 8464], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 16, 0, 21, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 9, 0, 0, 4, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0],
        sizes: [16730, 825081, 7750],
    },
    RunFacts {
        name: "multi_dop",
        conf_changes: &["pos2-dopthres=1.0"],
        conf_size: 1989,
        pos_lines: 120,
        q: [0, 120, 0, 0, 0],
        stat_lines: [120, 120, 120, 0, 0, 8464], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 5151, 0, 21, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 9, 0, 0, 0, 5142, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        sizes: [16730, 825181, 434768],
    },
    RunFacts {
        name: "multi_l3",
        conf_changes: &["pos1-frequency=l1+l2+l5"],
        conf_size: 1990,
        pos_lines: 120,
        q: [0, 120, 0, 0, 0],
        stat_lines: [120, 120, 120, 0, 0, 12696], // $POS, $VELACC, $CLK, $ION, $TROP, $SAT
        rejected_twice: 0,
        extract_lines: [120, 22, 0, 27, 0, 0, 0], // epochs, messages, resets, outages, phase rows, code rows, baseline rows
        messages: [0, 11, 0, 0, 8, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0],
        sizes: [16730, 1218802, 8467],
    },
];

#[test]
fn runs_are_the_20_of_section_14() {
    let names: Vec<&str> = RUNS.iter().map(|run| run.name).collect();
    assert_eq!(names, RTK_RUNS);
}

#[test]
fn option_files_differ_from_the_base_file_as_section_14_says() {
    for run in &RUNS {
        let base_name = if run.name.starts_with("multi") {
            "multi_kin"
        } else {
            "gps_kin"
        };
        let base = conf_entries(&read_original_run_file(base_name, ".conf"));
        let text = read_original_run_file(run.name, ".conf");
        assert_eq!(text.len(), run.conf_size, "{} size", run.name);
        let entries = conf_entries(&text);
        assert_eq!(entries.len(), CONF_KEYS, "{}", run.name);
        let keys: Vec<&String> = entries.iter().map(|(k, _)| k).collect();
        let base_keys: Vec<&String> = base.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, base_keys, "{}", run.name);
        let changes: Vec<String> = entries
            .iter()
            .zip(&base)
            .filter(|(a, b)| a != b)
            .map(|(a, _)| format!("{}={}", a.0, a.1))
            .collect();
        assert_eq!(changes, run.conf_changes, "{}", run.name);
    }
}

#[test]
fn base_positions_of_the_option_files_are_the_header_positions() {
    let gps = conf_entries(&read_original_run_file("gps_kin", ".conf"));
    let multi = conf_entries(&read_original_run_file("multi_kin", ".conf"));
    for (index, (gps_value, multi_value)) in GPS_BASE_XYZ.iter().zip(STR2_XYZ).enumerate() {
        let key = format!("ant2-pos{}", index + 1);
        assert_eq!(conf_value(&gps, &key), *gps_value);
        assert_eq!(conf_value(&multi, &key), multi_value);
    }
    assert_eq!(conf_value(&gps, "pos1-navsys"), "1");
    assert_eq!(conf_value(&multi, "pos1-navsys"), "61");
    let baselen = conf_entries(&read_original_run_file("gps_baselen", ".conf"));
    assert_eq!(conf_value(&baselen, "pos2-baselen"), GPS_BASELINE);
    // The distance of the header positions of the rover and the base.
    let base: Vec<f64> = GPS_BASE_XYZ.iter().map(|t| t.parse().unwrap()).collect();
    let distance = GPS_ROVER_XYZ
        .iter()
        .zip(&base)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f64>()
        .sqrt();
    assert_eq!(format!("{distance:.4}"), GPS_BASELINE);
}

#[test]
fn solution_files_have_the_counts_of_section_14() {
    for run in &RUNS {
        let text = read_original_run_file(run.name, ".pos");
        assert_eq!(text.len(), run.sizes[0], "{} size", run.name);
        let lines = parse_pos_lines(&text);
        assert_eq!(lines.len(), run.pos_lines, "{} lines", run.name);
        let counts: Vec<usize> = (1..=5)
            .map(|q| lines.iter().filter(|line| line.q == q).count())
            .collect();
        assert_eq!(counts, run.q, "{} Q", run.name);
    }
}

#[test]
fn status_files_have_the_counts_of_section_14() {
    for run in &RUNS {
        let text = read_original_run_file(run.name, ".pos.stat");
        assert_eq!(text.len(), run.sizes[1], "{} size", run.name);
        let epochs = parse_stat(&text);
        let lines = parse_pos_lines(&read_original_run_file(run.name, ".pos"));
        // One status epoch for each solution line, with the same time and status.
        assert_eq!(epochs.len(), lines.len(), "{} epochs", run.name);
        for (epoch, line) in epochs.iter().zip(&lines) {
            assert_eq!(
                (epoch.week, epoch.tow, epoch.stat),
                (line.week, line.tow, line.q)
            );
        }
        let ion: usize = epochs.iter().map(|e| e.ionosphere.len()).sum();
        let trop: usize = epochs.iter().map(|e| e.troposphere.len()).sum();
        let sat: usize = epochs.iter().map(|e| e.satellites.len()).sum();
        let kinds = [epochs.len(), epochs.len(), epochs.len(), ion, trop, sat];
        assert_eq!(kinds, run.stat_lines, "{} line kinds", run.name);
        assert_eq!(
            text.lines().count(),
            kinds.iter().sum::<usize>(),
            "{} lines",
            run.name
        );
        let twice = epochs
            .iter()
            .flat_map(|e| &e.satellites)
            .filter(|s| s.reject_count >= 2)
            .count();
        assert_eq!(twice, run.rejected_twice, "{} rejc>=2", run.name);
    }
}

#[test]
fn trace_extracts_have_the_counts_of_section_14() {
    for run in &RUNS {
        let text = read_original_run_file(run.name, "_trace.txt");
        assert_eq!(text.len(), run.sizes[2], "{} size", run.name);
        let epochs = parse_rtk_trace_extract(&text);
        let mut counts = [0_usize; 7];
        counts[0] = epochs.len();
        let mut messages = [0_usize; RTK_MESSAGE_KINDS];
        for line in epochs.iter().flat_map(|e| &e.lines) {
            match line {
                RtkTraceLine::Message { message, .. } => {
                    counts[1] += 1;
                    let index = MESSAGE_ORDER
                        .iter()
                        .position(|kind| *kind == message.kind())
                        .expect("known kind");
                    messages[index] += 1;
                }
                RtkTraceLine::PositionReset { .. } => counts[2] += 1,
                RtkTraceLine::OutageReset { .. } => counts[3] += 1,
                RtkTraceLine::DoubleDifference(row) if !row.code => counts[4] += 1,
                RtkTraceLine::DoubleDifference(_) => counts[5] += 1,
                RtkTraceLine::BaselineConstraint { .. } => counts[6] += 1,
            }
        }
        assert_eq!(counts, run.extract_lines, "{} line kinds", run.name);
        assert_eq!(messages, run.messages, "{} messages", run.name);
        let total: usize = counts.iter().sum::<usize>();
        assert_eq!(text.lines().count(), total, "{} lines", run.name);
    }
}

#[test]
fn base_file_of_60_s_holds_the_even_epochs_of_the_base_file() {
    let base = read_obs_file(testdata("rinex").join("30400920.05o")).expect("base file");
    let short = read_obs_file(testdata("rinex").join("30400920_60s.05o")).expect("60 s file");
    assert_eq!(base.epochs.len(), EPOCHS);
    assert_eq!(short.epochs.len(), EPOCHS_60S);
    assert_eq!(base.skipped_records, short.skipped_records);
    for (kept, original) in short.epochs.iter().zip(base.epochs.iter().step_by(2)) {
        assert_eq!(kept.time.secs(), original.time.secs());
        assert_eq!(kept.time.frac(), original.time.frac());
        assert_eq!(kept.satellites, original.satellites);
    }
    // The header is equal as text.
    let header = |name: &str| -> String {
        let text = std::fs::read_to_string(testdata("rinex").join(name)).expect("file");
        let end = text.find("END OF HEADER").expect("header end");
        text[..end].to_string()
    };
    assert_eq!(header("30400920.05o"), header("30400920_60s.05o"));
}

#[test]
fn base_file_of_the_multi_runs_is_read_in_full() {
    let name = "STR200AUS_R_20263000000_01H_30S_MO.rnx";
    let base = read_obs_file(testdata("rinex").join(name)).expect("STR2 file");
    assert_eq!(base.version, 3.04);
    assert_eq!(base.epochs.len(), EPOCHS);
    assert_eq!(base.skipped_records, 0);
    for (system, records) in STR2_RECORDS {
        let count: usize = base
            .epochs
            .iter()
            .flat_map(|e| &e.satellites)
            .filter(|s| s.satellite.system() == system)
            .count();
        assert_eq!(count, records, "{system:?}");
    }
    let total: usize = base.epochs.iter().map(|e| e.satellites.len()).sum();
    assert_eq!(total, STR2_RECORDS.iter().map(|(_, n)| n).sum::<usize>());
    // The same epoch times as the rover file.
    let rover = read_obs_file(testdata("rinex").join("STR100AUS_R_20263000000_01H_30S_MO.rnx"))
        .expect("STR1 file");
    assert_eq!(rover.epochs.len(), EPOCHS);
    for (a, b) in base.epochs.iter().zip(&rover.epochs) {
        assert_eq!(
            (a.time.secs(), a.time.frac()),
            (b.time.secs(), b.time.frac())
        );
    }
    let gps = |epoch: &rtklib2_core::obs::ObsEpoch| -> BTreeSet<_> {
        epoch
            .satellites
            .iter()
            .filter(|s| s.satellite.system() == System::Gps)
            .map(|s| s.satellite)
            .collect()
    };
    let common = gps(&base.epochs[0])
        .intersection(&gps(&rover.epochs[0]))
        .count();
    assert_eq!(common, COMMON_GPS_AT_FIRST_EPOCH);
}

#[test]
fn gps_base_file_has_the_records_of_section_13() {
    let base = read_obs_file(testdata("rinex").join("30400920.05o")).expect("base file");
    let records: usize = base.epochs.iter().map(|e| e.satellites.len()).sum();
    assert_eq!(records, GPS_BASE_RECORDS);
    assert_eq!(base.skipped_records, 0);
    let short = read_obs_file(testdata("rinex").join("30400920_60s.05o")).expect("60 s file");
    let short_records: usize = short.epochs.iter().map(|e| e.satellites.len()).sum();
    assert_eq!(short_records, GPS_BASE_60S_RECORDS);
}

// The message of C for a code change that the slip test finds, with the format
// `slip detected, code change (sat=%3d rcv=%d F=%d code=%2d %2s to %2d %2s)`. No stored
// extract has this message, so the lines below are built from that format: sat 5 is printed
// by `%3d` as two spaces and 5, the code numbers are `%2d`, the names are `%2s`.

/// The format with two code names (satellite 5, rover, F=0, code 1 `1C` to code 12 `1X`). The
/// numbers and names are the ones of the code table of C (index 1 is `1C`, index 12 is `1X`).
/// Both names start with `1`, so C gives both codes the frequency slot 0, and the code change
/// test can print this line for F=0.
const CODE_CHANGE_TWO_NAMES: &str =
    "slip detected, code change (sat=  5 rcv=1 F=0 code= 1 1C to 12 1X)";

/// The same with a blank `%2s` name for the old code. C cannot print this line in that format
/// (the name of code 0 is blank, but the code change test excludes code 0); it only checks
/// that the parser does not move the fields when a name is blank.
const CODE_CHANGE_BLANK_NAME: &str =
    "slip detected, code change (sat=  5 rcv=1 F=0 code= 1    to 20 2W)";

/// The format with a code number that is not a number: no valid line of C.
const CODE_CHANGE_BAD_NUMBER: &str =
    "slip detected, code change (sat=  5 rcv=1 F=0 code= x 1C to 20 2W)";

#[test]
fn code_change_message_keeps_the_two_code_names() {
    assert_eq!(
        parse_rtk_message(CODE_CHANGE_TWO_NAMES),
        RtkMessage::CodeChange {
            satellite: 5,
            receiver: 1,
            frequency: 0,
            old_code: 1,
            old_code_name: "1C".to_string(),
            new_code: 12,
            new_code_name: "1X".to_string(),
        }
    );
}

#[test]
fn code_change_message_with_a_blank_name_has_an_empty_name() {
    assert_eq!(
        parse_rtk_message(CODE_CHANGE_BLANK_NAME),
        RtkMessage::CodeChange {
            satellite: 5,
            receiver: 1,
            frequency: 0,
            old_code: 1,
            old_code_name: String::new(),
            new_code: 20,
            new_code_name: "2W".to_string(),
        }
    );
}

#[test]
#[should_panic(expected = "not a number")]
fn code_change_message_that_cannot_be_parsed_panics() {
    let _ = parse_rtk_message(CODE_CHANGE_BAD_NUMBER);
}

/// The runs of `stable/` that the base line test leaves out: in the runs of 30 s epochs with
/// dynamics the unchanged program is far off.
const NO_BASE_LINE: [&str; 4] = [
    "rtk_gps_ar_default.pos",
    "rtk_gps_kin.pos",
    "rtk_multi_ar_dyn.pos",
    // the channel step moves all lines of this run
    "rtk_multi_dgps_auto.pos",
];

/// In this run the deviations of the two programs differ by up to 0.1193 m, on lines whose
/// deviations are metres. This bound compares the two programs of the reference, never the
/// port with one of them.
const DYNAMICS_DGPS_RUN: &str = "rtk_gps_dgps_dyn.pos";

/// Largest difference of a deviation (m) in `DYNAMICS_DGPS_RUN`, with a float margin.
const DYNAMICS_DGPS_DEVIATION_BOUND: f64 = 0.12;

/// In this run, with auto calibration, the changed program also takes another channel step, so
/// its float lines move from those of the unchanged program.
const CHANNEL_STEP_RUN: &str = "rtk_multi_ar_auto.pos";

/// Largest difference of north, east and height of a float line of `CHANNEL_STEP_RUN` in the
/// base line test (m). The two programs differ by up to 1.5 mm.
const CHANNEL_STEP_BOUND: f64 = 2e-3;

/// Length of one degree of latitude (m), to turn the bound above into degrees.
const METRES_PER_DEGREE: f64 = 111_000.0;

/// Number of solution files of `stable/` that the base line test compares.
const BASE_LINE_RUNS: usize = 31;

/// Largest difference of latitude and longitude in the base line test (deg): one print step of
/// 9 decimals, with a float margin.
const ANGLE_STEP_BOUND: f64 = 1e-9 + 1e-12;

/// The solution files of the RTK runs in `stable/`.
fn stable_solution_files() -> Vec<String> {
    stable_file_names()
        .into_iter()
        .filter(|name| name.starts_with("rtk_") && name.ends_with(".pos"))
        .collect()
}

#[test]
fn every_stable_file_has_a_file_of_the_unchanged_program_and_differs_from_it() {
    let names = stable_file_names();
    assert_eq!(names.len(), 86, "files of stable/");
    for name in names {
        let stable = read_bytes(&format!("reference/stable/{name}"));
        assert_ne!(stable, read_bytes(&format!("reference/{name}")), "{name}");
    }
}

#[test]
fn stable_solution_files_are_near_the_files_of_the_unchanged_program() {
    let mut runs = 0;
    for name in stable_solution_files() {
        if NO_BASE_LINE.contains(&name.as_str()) {
            continue;
        }
        runs += 1;
        let base = parse_pos_lines(&read_reference_text(&name));
        let lines = parse_pos_lines(&read_stable_or_original_text(&name));
        assert_eq!(lines.len(), base.len(), "{name}: lines");
        for (line, old) in lines.iter().zip(&base) {
            let at = format!("{name}: time {}", old.tow);
            assert_eq!(
                (line.week, line.tow, line.q, line.ns, line.age),
                (old.week, old.tow, old.q, old.ns, old.age),
                "{at}: time, Q, ns, age"
            );
            // The file prints 4 decimals of the height, so its step is POSITION_BOUND.
            let float_of_step_run = name == CHANNEL_STEP_RUN && old.q == 2;
            let deviation_bound = if name == DYNAMICS_DGPS_RUN {
                DYNAMICS_DGPS_DEVIATION_BOUND
            } else {
                BASE_LINE_DEVIATION_BOUND
            };
            let (north, east, up) = if float_of_step_run {
                let north = CHANNEL_STEP_BOUND / METRES_PER_DEGREE;
                let east = north / old.latitude.to_radians().cos();
                (north, east, CHANNEL_STEP_BOUND)
            } else {
                (ANGLE_STEP_BOUND, ANGLE_STEP_BOUND, POSITION_BOUND + 1e-9)
            };
            assert!(
                (line.latitude - old.latitude).abs() <= north
                    && (line.longitude - old.longitude).abs() <= east
                    && (line.height - old.height).abs() <= up,
                "{at}: position"
            );
            for (a, b) in [
                (line.sdn, old.sdn),
                (line.sde, old.sde),
                (line.sdu, old.sdu),
                (line.sdne, old.sdne),
                (line.sdeu, old.sdeu),
                (line.sdun, old.sdun),
            ] {
                assert!((a - b).abs() <= deviation_bound, "{at}: deviation {a} {b}");
            }
            assert!(
                (line.ratio - old.ratio).abs() <= RTK_RATIO_BOUND,
                "{at}: ratio"
            );
        }
    }
    assert_eq!(runs, BASE_LINE_RUNS, "compared runs");
}

#[test]
fn stable_solution_files_are_sound() {
    let files = stable_solution_files();
    assert_eq!(files.len(), BASE_LINE_RUNS + NO_BASE_LINE.len());
    for name in files {
        let lines = parse_pos_lines(&read_stable_or_original_text(&name));
        assert_eq!(soundness_counts(&lines), [0, 0], "{name}");
    }
}

#[test]
fn unchanged_program_is_far_off_in_the_run_with_dynamics_and_30_s_epochs() {
    let conf = conf_entries(&read_original_run_file("multi_ar_dyn", ".conf"));
    let base = [1, 2, 3].map(|axis| {
        let value = conf_value(&conf, &format!("ant2-pos{axis}"));
        value.parse::<f64>().expect("base position")
    });
    let lines = parse_pos_lines(&read_original_run_file("multi_ar_dyn", ".pos"));
    assert_eq!(lines.len(), 26, "lines");
    let worst = vector_errors(&lines, base).into_iter().fold(0.0, f64::max);
    assert!(worst > 1000.0, "largest error {worst}");
}

/// Title of the section of `commands.txt` that lists the files of the changed program.
const STABLE_SECTION: &str = ". Runs of rnx2rtkp with a stable covariance update\n";

/// Number of files and their bytes in the list of that section: the files of `stable/`, the
/// patches and the two files of the run `multi_ar_dyn`.
const STABLE_LIST: (usize, u64) = (76, 3_275_448);

#[test]
fn files_of_the_changed_program_have_the_listed_sizes() {
    let commands = read_reference_text("commands.txt");
    let list = commands
        .split_once(STABLE_SECTION)
        .and_then(|(_, rest)| rest.split_once("\n(h) Size and SHA-256\n"))
        .and_then(|(_, rest)| rest.split_once("\nTests: "))
        .expect("commands.txt: list of sizes")
        .0;
    let mut listed = BTreeSet::new();
    let mut total = 0;
    for line in list.lines().filter(|line| !line.is_empty()) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [_hash, size, name] = words[..] else {
            panic!("commands.txt: {line}")
        };
        let size: u64 = size.parse().expect("size");
        let stored = read_bytes(&format!("reference/{name}")).len() as u64;
        assert_eq!(stored, size, "{name}: size");
        total += size;
        listed.insert(name.to_string());
    }
    assert_eq!((listed.len(), total), STABLE_LIST, "files and bytes");
    // Later runs list their files of the changed program in their own section. The sizes
    // of these files are checked with the other files of those runs.
    for section in [
        "\n47. Runs of rnx2rtkp",
        "\n50. Runs of rnx2rtkp",
        "\n52. Runs of rnx2rtkp",
        "\n53. Run of rnx2rtkp",
        "\n57. Run of rnx2rtkp",
        "\n58. Run of rnx2rtkp",
        "\n61. Runs of rnx2rtkp",
        "\n62. Combined runs of rnx2rtkp",
        "\n67. Runs of rnx2rtkp",
        "\n68. Runs of rnx2rtkp",
    ] {
        let later = commands
            .split_once(section)
            .and_then(|(_, section)| section.split_once("\nSize and SHA-256:\n"))
            .and_then(|(_, rest)| rest.split_once("\nTests: "))
            .expect("commands.txt: list of a later section")
            .0;
        listed.extend(
            later
                .lines()
                .filter_map(|line| line.split_whitespace().last())
                .map(str::to_string),
        );
    }
    for entry in std::fs::read_dir(testdata("reference").join("stable")).expect("stable folder") {
        let name = entry.expect("entry").file_name();
        let name = format!("stable/{}", name.to_string_lossy());
        assert!(listed.contains(&name), "{name}: no line in commands.txt");
    }
}
