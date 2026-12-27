//! Checks of the stored C output of the post-processing runs: backward and combined solutions,
//! status files, output forms, antennas, spans, base positions, time marks and option files.
//!
//! Source of every expected number: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (section 42: option files, commands, counts,
//! sizes; section 14: the soundness counts). The test reads stored files only; it does not run
//! the engine. The expected parts of the input files are those of section 42, part (a).
//!
//! The folder `stable` holds the files of the same program with one changed function (the
//! section "Runs of rnx2rtkp with a stable covariance update"). The files of the unchanged
//! program are the base line of those.

mod common;

use common::{
    BASE_LINE_DEVIATION_BOUND, RTK_RATIO_BOUND, conf_entries, read_reference_text,
    read_stable_or_original_text, stable_file_names, testdata,
};
use std::collections::BTreeSet;

/// The runs of section 42, part (b), in the order of the table, then those of sections 47, 62
/// and 67: name, start option file and the changed keys as `key=value`, in the order of the table.
const OPTION_FILES: [(&str, &str, &[&str]); 60] = [
    ("back_float", "gps_nodyn", &["pos1-soltype=backward"]),
    ("back_fix", "gps_ar_cont", &["pos1-soltype=backward"]),
    ("back_intp", "gps_intp", &["pos1-soltype=backward"]),
    ("fore_tie", "multi_static", &["pos1-navsys=1"]),
    (
        "back_tie",
        "multi_static",
        &["pos1-soltype=backward", "pos1-navsys=1"],
    ),
    ("comb_float", "gps_nodyn", &["pos1-soltype=combined"]),
    ("comb_fix", "gps_ar_cont", &["pos1-soltype=combined"]),
    (
        "comb_valid",
        "multi_ar_kin",
        &["pos1-soltype=combined", "pos1-navsys=5"],
    ),
    ("comb_mixed", "gps_reject", &["pos1-soltype=combined"]),
    (
        "comb_gap",
        "multi_kin",
        &["pos1-soltype=combined", "pos1-elmask=43", "pos1-navsys=1"],
    ),
    ("comb_intp", "gps_intp", &["pos1-soltype=combined"]),
    (
        "comb_enu",
        "multi_ar_glo",
        &["pos1-soltype=combined", "out-solformat=enu"],
    ),
    (
        "keep_float",
        "gps_nodyn",
        &["pos1-soltype=combined-nophasereset"],
    ),
    (
        "keep_fix",
        "gps_ar_hold",
        &["pos1-soltype=combined-nophasereset"],
    ),
    (
        "keep_intp",
        "gps_intp",
        &["pos1-soltype=combined-nophasereset"],
    ),
    ("one_fore", "multi_static", &["out-solstatic=single"]),
    (
        "one_back",
        "multi_static",
        &["pos1-soltype=backward", "out-solstatic=single"],
    ),
    (
        "one_comb",
        "multi_static",
        &["pos1-soltype=combined", "out-solstatic=single"],
    ),
    (
        "stat_state",
        "multi_static",
        &[
            "pos1-ionoopt=est-stec",
            "pos1-tropopt=est-ztdgrad",
            "out-outstat=state",
            "pos2-armode=continuous",
            "pos2-gloarmode=autocal",
        ],
    ),
    (
        "stat_comb",
        "gps_ar_cont",
        &["pos1-soltype=combined", "out-outstat=residual"],
    ),
    (
        "stat_single",
        "multi_static",
        &["pos1-posmode=single", "out-outstat=residual"],
    ),
    ("form_rtk", "multi_ar_part", &["out-outopt=on"]),
    (
        "form_single",
        "multi_static",
        &["pos1-posmode=single", "out-outopt=on"],
    ),
    (
        "form_dgps",
        "gps_nodyn",
        &["pos1-posmode=dgps", "pos1-frequency=l1", "out-outopt=on"],
    ),
    (
        "form_lc",
        "gps_iflc",
        &[
            "pos1-soltype=backward",
            "pos1-posmode=static",
            "pos1-tropopt=est-ztd",
            "out-outopt=on",
        ],
    ),
    (
        "form_ztd",
        "multi_static",
        &[
            "pos1-soltype=combined-nophasereset",
            "pos1-posmode=static-start",
            "pos1-frequency=l1+l2+l5+l6",
            "pos1-ionoopt=est-stec",
            "pos1-tropopt=est-ztdgrad",
            "pos2-armode=instantaneous",
            "pos2-gloarmode=autocal",
            "pos2-arthres=0",
            "out-outopt=on",
        ],
    ),
    ("form_bare", "gps_nodyn", &["out-outhead=off"]),
    (
        "form_only_opts",
        "gps_nodyn",
        &["out-outhead=off", "out-outopt=on"],
    ),
    ("form_dec0", "gps_nodyn", &["out-timendec=0"]),
    (
        "form_dec12",
        "gps_nodyn",
        &["out-timendec=12", "out-timeform=hms"],
    ),
    ("form_maxstd", "gps_nodyn", &["out-maxsolstd=0.6"]),
    (
        "form_vel_enu",
        "gps_nodyn",
        &[
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-dynamics=on",
            "out-outvel=on",
            "out-solformat=enu",
        ],
    ),
    (
        "ant_offset",
        "multi_static",
        &[
            "ant1-anttype=*",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    (
        "ant_pcv",
        "multi_ar_cont",
        &[
            "pos1-posopt2=on",
            "ant1-anttype=*",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    ("ant_star", "multi_static", &["ant1-anttype=*"]),
    (
        "ant_name",
        "multi_static",
        &[
            "pos1-frequency=l1+l2+l5",
            "pos1-posopt2=on",
            "out-outopt=on",
            "ant1-anttype=CNTAT340        NONE",
            "ant2-anttype=ASH701945C_M    OLGA",
            "ant1-antdele=0.01",
            "ant1-antdeln=-0.02",
            "ant1-antdelu=1.5",
            "ant2-antdele=0.03",
            "ant2-antdeln=0.04",
            "ant2-antdelu=0.1",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    (
        "ant_ngs",
        "gps_static",
        &[
            "pos1-posopt2=on",
            "ant1-anttype=TRM29659.00 SCIS",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/ngs_abs_cut.pcv",
        ],
    ),
    ("base_single", "gps_nodyn", &["ant2-postype=single"]),
    (
        "base_file",
        "gps_nodyn",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/stations.pos",
        ],
    ),
    (
        "base_prefix",
        "multi_static",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/stations.pos",
        ],
    ),
    (
        "base_sinex",
        "multi_static",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/igs20P2131_cut.snx",
        ],
    ),
    ("base_header", "multi_static", &["ant2-postype=rinexhead"]),
    (
        "base_header_star",
        "multi_static",
        &["ant2-postype=rinexhead", "ant2-anttype=*"],
    ),
    (
        "base_llh",
        "gps_nodyn",
        &[
            "ant2-postype=llh",
            "ant2-pos1=35.132057068",
            "ant2-pos2=139.624306577",
            "ant2-pos3=73.9077",
        ],
    ),
    ("mark_single", "gps_nodyn", &["pos1-posmode=single"]),
    (
        "mark_bad",
        "gps_nodyn",
        &["pos1-posmode=single", "pos1-elmask=41.2"],
    ),
    (
        "mark_back",
        "gps_nodyn",
        &[
            "pos1-soltype=backward",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
        ],
    ),
    (
        "mark_comb",
        "gps_nodyn",
        &[
            "pos1-soltype=combined",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-dynamics=on",
            "out-outvel=on",
        ],
    ),
    (
        "mark_comb_bad",
        "gps_nodyn",
        &[
            "pos1-soltype=combined",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-elmask=41.2",
            "out-timeform=hms",
            "out-timesys=utc",
        ],
    ),
    (
        "mark_fore_bad",
        "gps_nodyn",
        &[
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-elmask=41.2",
            "out-timeform=hms",
            "out-timesys=utc",
        ],
    ),
    (
        "vel_xyz",
        "gps_nodyn",
        &[
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-dynamics=on",
            "out-outvel=on",
            "out-solformat=xyz",
        ],
    ),
    (
        "comb_gap_fore",
        "multi_kin",
        &["pos1-soltype=forward", "pos1-elmask=43", "pos1-navsys=1"],
    ),
    (
        "comb_gap_back",
        "multi_kin",
        &["pos1-soltype=backward", "pos1-elmask=43", "pos1-navsys=1"],
    ),
    (
        "comb_enu_xyz",
        "multi_ar_glo",
        &["pos1-soltype=combined", "out-solformat=xyz"],
    ),
    (
        "dgps_comb",
        "gps_kin",
        &["pos1-posmode=dgps", "pos1-soltype=combined"],
    ),
    (
        "fixed_comb",
        "gps_ar_cont",
        &[
            "pos1-posmode=fixed",
            "pos1-soltype=combined",
            "ant1-postype=xyz",
            "ant1-pos1=-3976219.6634",
            "ant1-pos2=3382372.5400",
            "ant1-pos3=3652513.0504",
        ],
    ),
    (
        "fixed_comb_dyn",
        "gps_ar_default",
        &[
            "pos1-posmode=fixed",
            "pos1-soltype=combined",
            "ant1-postype=xyz",
            "ant1-pos1=-3976219.6634",
            "ant1-pos2=3382372.5400",
            "ant1-pos3=3652513.0504",
        ],
    ),
    (
        "rover_single",
        "gps_nodyn",
        &[
            "ant2-postype=single",
            "pos1-posmode=fixed",
            "ant1-postype=single",
        ],
    ),
    (
        "rover_sinex",
        "multi_static",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/igs20P2131_cut.snx",
            "pos1-posmode=fixed",
            "ant1-postype=posfile",
        ],
    ),
    (
        "rover_header",
        "multi_static",
        &[
            "ant2-postype=rinexhead",
            "pos1-posmode=fixed",
            "ant1-postype=rinexhead",
        ],
    ),
];

/// The names of the files of `testdata/reference` that start with `post_` and end with
/// `suffix`.
fn post_files(suffix: &str) -> BTreeSet<String> {
    std::fs::read_dir(testdata("reference"))
        .expect("reference folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| name.starts_with("post_") && name.ends_with(suffix))
        .collect()
}

#[test]
fn option_files_are_start_files_with_the_changes_of_the_table() {
    let mut listed = BTreeSet::new();
    for (name, start, changes) in OPTION_FILES {
        let file = format!("post_{name}.conf");
        let mut expected = conf_entries(&read_reference_text(&format!("rtk_{start}.conf")));
        for change in changes {
            let (key, value) = change.split_once('=').expect("key=value");
            match expected.iter_mut().find(|(k, _)| k == key) {
                Some(entry) => entry.1 = value.to_string(),
                None => expected.push((key.to_string(), value.to_string())),
            }
        }
        let stored = conf_entries(&read_reference_text(&file));
        assert_eq!(stored, expected, "{file}");
        listed.insert(file);
    }
    assert_eq!(post_files(".conf"), listed, "post_*.conf: files and rows");
}

/// Solution lines, lines with Q 1, with Q 2, with Q 4, with Q 5 and lines of the events file of
/// each run of section 42, part (d), and of sections 47, 50, 61, 62
/// and 67.
const RESULTS: [(&str, [usize; 6]); 80] = [
    ("back_float", [115, 0, 115, 0, 0, 0]),
    ("back_fix", [115, 109, 6, 0, 0, 0]),
    ("back_intp", [115, 0, 115, 0, 0, 0]),
    ("fore_tie", [21, 0, 21, 0, 0, 0]),
    ("back_tie", [21, 0, 21, 0, 0, 0]),
    ("comb_float", [115, 0, 115, 0, 0, 0]),
    ("comb_fix", [115, 115, 0, 0, 0, 0]),
    ("comb_valid", [120, 119, 1, 0, 0, 0]),
    ("comb_mixed", [115, 0, 71, 44, 0, 0]),
    ("comb_gap", [92, 0, 92, 0, 0, 0]),
    ("comb_intp", [115, 0, 115, 0, 0, 0]),
    ("comb_enu", [118, 118, 0, 0, 0, 0]),
    ("keep_float", [115, 0, 115, 0, 0, 0]),
    ("keep_fix", [115, 115, 0, 0, 0, 0]),
    ("keep_intp", [115, 0, 115, 0, 0, 0]),
    ("one_fore", [1, 0, 1, 0, 0, 0]),
    ("one_back", [1, 0, 1, 0, 0, 0]),
    ("one_comb", [1, 0, 1, 0, 0, 0]),
    ("one_late_fore", [1, 0, 1, 0, 0, 0]),
    ("one_late_back", [1, 0, 1, 0, 0, 0]),
    ("one_late_comb", [1, 0, 1, 0, 0, 0]),
    ("stat_state", [12, 3, 9, 0, 0, 0]),
    ("stat_comb", [12, 12, 0, 0, 0, 0]),
    ("stat_single", [6, 0, 0, 0, 6, 0]),
    ("form_rtk", [2, 0, 2, 0, 0, 0]),
    ("form_single", [2, 0, 0, 0, 2, 0]),
    ("form_dgps", [2, 0, 0, 2, 0, 0]),
    ("form_lc", [2, 0, 2, 0, 0, 0]),
    ("form_ztd", [2, 0, 2, 0, 0, 0]),
    ("form_bare", [2, 0, 2, 0, 0, 0]),
    ("form_only_opts", [2, 0, 2, 0, 0, 0]),
    ("form_dec0", [2, 0, 2, 0, 0, 0]),
    ("form_dec12", [2, 0, 2, 0, 0, 0]),
    ("form_maxstd", [10, 0, 10, 0, 0, 0]),
    ("form_vel_enu", [24, 0, 24, 0, 0, 0]),
    ("ant_offset", [120, 0, 120, 0, 0, 0]),
    ("ant_pcv", [120, 118, 2, 0, 0, 0]),
    ("ant_star", [120, 0, 120, 0, 0, 0]),
    ("ant_name", [120, 0, 120, 0, 0, 0]),
    ("ant_ngs", [120, 0, 120, 0, 0, 0]),
    ("base_single", [4, 0, 4, 0, 0, 0]),
    ("base_file", [4, 0, 4, 0, 0, 0]),
    ("base_prefix", [4, 0, 4, 0, 0, 0]),
    ("base_sinex", [4, 0, 4, 0, 0, 0]),
    ("base_header", [4, 0, 4, 0, 0, 0]),
    ("base_header_star", [4, 0, 4, 0, 0, 0]),
    ("base_llh", [4, 0, 4, 0, 0, 0]),
    ("mark_single", [24, 0, 0, 0, 24, 5]),
    ("mark_bad", [8, 0, 0, 0, 8, 5]),
    ("mark_back", [24, 0, 24, 0, 0, 5]),
    ("mark_comb", [24, 0, 24, 0, 0, 5]),
    ("mark_comb_bad", [8, 0, 8, 0, 0, 4]),
    ("mark_fore_bad", [8, 0, 8, 0, 0, 5]),
    ("vel_xyz", [24, 0, 24, 0, 0, 5]),
    ("span", [5, 0, 5, 0, 0, 0]),
    ("span_next", [4, 0, 4, 0, 0, 0]),
    ("start", [3, 0, 3, 0, 0, 0]),
    ("end", [5, 0, 5, 0, 0, 0]),
    ("wild", [4, 0, 4, 0, 0, 0]),
    ("key_0759_3040_2005040200", [4, 0, 4, 0, 0, 0]),
    ("key_3040_3040_2005040200", [4, 0, 4, 0, 0, 0]),
    ("opt_unusual", [3, 0, 3, 0, 0, 0]),
    ("opt_ppk", [24, 0, 24, 0, 0, 5]),
    ("flags", [4, 0, 4, 0, 0, 0]),
    ("flags_over", [21, 8, 13, 0, 0, 0]),
    ("flags_none", [24, 0, 24, 0, 0, 5]),
    ("comb_gap_fore", [87, 0, 87, 0, 0, 0]),
    ("comb_gap_back", [92, 0, 92, 0, 0, 0]),
    ("flags_xyz", [4, 0, 4, 0, 0, 0]),
    ("flags_enu", [7, 0, 7, 0, 0, 0]),
    ("part_near", [5, 0, 5, 0, 0, 0]),
    ("part_intp", [6, 0, 6, 0, 0, 0]),
    ("base_mask", [4, 0, 4, 0, 0, 0]),
    ("comb_enu_xyz", [120, 118, 2, 0, 0, 0]),
    ("dgps_comb", [120, 0, 0, 120, 0, 0]),
    ("fixed_comb", [115, 115, 0, 0, 0, 0]),
    ("fixed_comb_dyn", [0, 0, 0, 0, 0, 0]),
    ("rover_single", [4, 0, 4, 0, 0, 0]),
    ("rover_sinex", [4, 0, 4, 0, 0, 0]),
    ("rover_header", [4, 0, 4, 0, 0, 0]),
];

/// The lines of a stored file that are no header lines, without the line ends.
fn body(name: &str) -> Vec<String> {
    read_reference_text(name)
        .lines()
        .filter(|line| !line.starts_with('%'))
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect()
}

/// The words of a solution line. The separator `;` of the run `flags` counts as a blank.
fn words(line: &str) -> Vec<&str> {
    line.split([' ', ';']).filter(|w| !w.is_empty()).collect()
}

/// The index of the word Q in a solution line of run `name`. The form of `flags_over` has
/// latitude and longitude in degrees, minutes and seconds.
fn q_index(name: &str) -> usize {
    if name == "flags_over" { 9 } else { 5 }
}

#[test]
fn each_run_has_the_stored_counts() {
    let mut listed = BTreeSet::new();
    for (name, expected) in RESULTS {
        let file = format!("post_{name}.pos");
        let lines = body(&file);
        let mut counts = [lines.len(), 0, 0, 0, 0, 0];
        for line in &lines {
            let slot = match words(line)[q_index(name)] {
                "1" => 1,
                "2" => 2,
                "4" => 3,
                "5" => 4,
                q => panic!("{file}: Q {q}"),
            };
            counts[slot] += 1;
        }
        let events = format!("post_{name}_events.pos");
        if testdata("reference").join(&events).exists() {
            counts[5] = body(&events).len();
        }
        assert_eq!(counts, expected, "{file}: lines, Q 1, 2, 4, 5, events");
        listed.insert(file);
    }
    let mut stored = post_files(".pos");
    stored.retain(|file| !file.ends_with("_events.pos"));
    assert_eq!(stored, listed, "post_*.pos: files and rows");
}

/// The kinds of the lines of the status files, in the order of `STATUS_FILES`.
const STATUS_KINDS: [&str; 7] = [
    "$POS", "$VELACC", "$CLK", "$SAT", "$ION", "$TROP", "$HWBIAS",
];

/// Lines of each kind of the four status files (section 42, part (e)), and whether the file
/// has two passes.
const STATUS_FILES: [(&str, [usize; 7], bool); 4] = [
    ("stat_state", [12, 12, 12, 0, 423, 24, 24], false),
    ("stat_comb", [24, 24, 24, 304, 0, 0, 0], true),
    ("stat_single", [6, 6, 6, 212, 0, 0, 0], false),
    ("flags", [8, 8, 8, 0, 0, 0, 0], true),
];

#[test]
fn status_files_have_the_stored_line_kinds_and_passes() {
    for (name, expected, two_passes) in STATUS_FILES {
        let file = format!("post_{name}.pos.stat");
        let text = read_reference_text(&file);
        let mut counts = [0; 7];
        let mut times = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split(',').collect();
            let kind = STATUS_KINDS
                .iter()
                .position(|k| *k == fields[0])
                .unwrap_or_else(|| panic!("{file}: kind of {line:?}"));
            counts[kind] += 1;
            if fields[0] == "$POS" {
                times.push(fields[2].parse::<f64>().expect("time of week"));
            }
        }
        assert_eq!(counts, expected, "{file}: lines per kind");
        if two_passes {
            // The forward pass, then the backward pass: one time is there twice in a row.
            let turn = times.len() / 2;
            assert_eq!(
                times[turn - 1],
                times[turn],
                "{file}: start of the second pass"
            );
            assert!(
                times[..turn].is_sorted_by(|a, b| a < b),
                "{file}: forward times"
            );
            assert!(
                times[turn..].is_sorted_by(|a, b| a > b),
                "{file}: backward times"
            );
        }
    }
    let listed: BTreeSet<String> = STATUS_FILES
        .iter()
        .map(|(name, ..)| format!("post_{name}.pos.stat"))
        .collect();
    assert_eq!(post_files(".stat"), listed, "post_*.stat: files and rows");
}

/// The largest difference of position and of deviation between a combined line and the
/// weighted mean of the printed forward and backward lines (m). In `comb_fix` the two
/// directions agree within 0.0001 m in position, so only the deviations show the mean there.
const MEAN_TOLERANCE: f64 = 0.001;

/// A 3x3 matrix in north, east and up.
type Matrix = [[f64; 3]; 3];

/// The inverse of a matrix, by cofactors.
fn inverse(m: &Matrix) -> Matrix {
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant: f64 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
    std::array::from_fn(|r| std::array::from_fn(|c| cofactor(c, r) / determinant))
}

/// The product of a matrix and a vector.
fn times(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| (0..3).map(|c| m[r][c] * v[c]).sum())
}

/// The covariance of a solution line: the printed deviations are squared, and the printed
/// signed roots are squared with their sign.
fn covariance(line: &common::PosLine) -> Matrix {
    let signed = |x: f64| x * x.abs();
    let (ne, eu, un) = (signed(line.sdne), signed(line.sdeu), signed(line.sdun));
    [
        [line.sdn * line.sdn, ne, un],
        [ne, line.sde * line.sde, eu],
        [un, eu, line.sdu * line.sdu],
    ]
}

/// The position of `b` from `a` in north, east and up (m), for points near each other.
fn offset(a: &common::PosLine, b: &common::PosLine) -> [f64; 3] {
    let radius = rtklib2_core::consts::RE_WGS84;
    [
        (b.latitude - a.latitude).to_radians() * radius,
        (b.longitude - a.longitude).to_radians() * radius * a.latitude.to_radians().cos(),
        b.height - a.height,
    ]
}

/// The order of the solution status: the smaller value is the better one.
fn rank(q: u8) -> usize {
    [1, 2, 3, 4, 5]
        .iter()
        .position(|&x| x == q)
        .expect("a status")
}

#[test]
fn combined_lines_are_the_mean_or_the_better_of_the_two_directions() {
    check_combined_lines(read_reference_text);
    check_combined_lines(read_stable_or_original_text);
}

/// The check of the combined lines with the files that `read` gives.
fn check_combined_lines(read: fn(&str) -> String) {
    for (combined, forward, backward) in [
        ("comb_float", "rtk_gps_nodyn", "post_back_float"),
        ("comb_fix", "rtk_gps_ar_cont", "post_back_fix"),
        ("comb_intp", "rtk_gps_intp", "post_back_intp"),
    ] {
        let file = format!("post_{combined}.pos");
        let lines = |name: &str| common::parse_pos_lines(&read(name));
        let forward = lines(&format!("{forward}.pos"));
        let mut backward = lines(&format!("{backward}.pos"));
        backward.reverse();
        let combined = lines(&file);
        assert_eq!(forward.len(), combined.len(), "{file}: forward lines");
        assert_eq!(backward.len(), combined.len(), "{file}: backward lines");
        for ((c, f), b) in combined.iter().zip(&forward).zip(&backward) {
            let at = format!("{file}: time {}", c.tow);
            assert!(c.tow == f.tow && c.tow == b.tow, "{at}: times");
            if f.q != b.q {
                let best = if rank(f.q) < rank(b.q) { f } else { b };
                assert_eq!(offset(best, c), [0.0; 3], "{at}: better position");
                assert_eq!(covariance(best), covariance(c), "{at}: better deviation");
                continue;
            }
            let (wf, wb) = (inverse(&covariance(f)), inverse(&covariance(b)));
            let sum: Matrix = std::array::from_fn(|r| std::array::from_fn(|k| wf[r][k] + wb[r][k]));
            let p = inverse(&sum);
            let mean = times(&p, times(&wb, offset(f, b)));
            let got = offset(f, c);
            for k in 0..3 {
                assert!((got[k] - mean[k]).abs() <= MEAN_TOLERANCE, "{at}: axis {k}");
                let deviation = covariance(c)[k][k].sqrt();
                assert!(
                    (deviation - p[k][k].sqrt()).abs() <= MEAN_TOLERANCE,
                    "{at}: deviation {k}"
                );
            }
        }
    }
}

/// The times of week (s) of the solution lines of a run.
fn tows(name: &str) -> Vec<f64> {
    body(&format!("post_{name}.pos"))
        .iter()
        .map(|line| words(line)[1].parse().expect("time of week"))
        .collect()
}

#[test]
fn runs_have_the_stored_epochs_and_ages() {
    let gap = tows("comb_gap");
    assert_eq!(
        (gap.len(), gap[0], gap[gap.len() - 1]),
        (92, 172_800.0, 175_830.0),
        "post_comb_gap.pos: epochs"
    );
    assert_eq!(
        tows("comb_enu")[0],
        172_860.0,
        "post_comb_enu.pos: first epoch"
    );
    for name in ["back_float", "back_fix", "back_intp", "back_tie"] {
        assert!(
            tows(name).is_sorted_by(|a, b| a > b),
            "post_{name}.pos: times fall"
        );
    }
    for (name, expected) in [
        ("fore_tie", ["-30.00", "0.00"]),
        ("back_tie", ["0.00", "30.00"]),
    ] {
        let file = format!("post_{name}.pos");
        let ages: BTreeSet<String> = body(&file)
            .iter()
            .map(|line| words(line)[13].to_string())
            .collect();
        assert_eq!(ages, expected.map(String::from).into(), "{file}: ages");
    }
}

/// The largest distance of a time mark from the straight line through the two printed epochs
/// around it (m).
const MARK_TOLERANCE: f64 = 0.0002;

#[test]
fn marks_lie_between_their_epochs_and_marks_without_solution_say_so() {
    let epochs = common::parse_pos_lines(&read_reference_text("post_mark_single.pos"));
    let marks = common::parse_pos_lines(&read_reference_text("post_mark_single_events.pos"));
    for tow in [107_967.3, 107_970.4, 107_976.6] {
        let at = format!("post_mark_single_events.pos: mark {tow}");
        let mark = marks.iter().find(|m| m.tow == tow).expect("mark");
        let pair = epochs
            .windows(2)
            .find(|w| w[0].tow < tow && tow < w[1].tow)
            .expect("epochs around the mark");
        let part = (tow - pair[0].tow) / (pair[1].tow - pair[0].tow);
        let (step, got) = (offset(&pair[0], &pair[1]), offset(&pair[0], mark));
        for k in 0..3 {
            assert!(
                (got[k] - part * step[k]).abs() <= MARK_TOLERANCE,
                "{at}: axis {k}"
            );
        }
    }
    for (name, expected) in [("mark_bad", 4), ("mark_comb_bad", 3)] {
        let file = format!("post_{name}_events.pos");
        let invalid = body(&file)
            .iter()
            .filter(|line| line.ends_with("Q=0, Time mark is not valid"))
            .count();
        assert_eq!(invalid, expected, "{file}: marks without solution");
    }
}

#[test]
fn base_position_runs_agree() {
    let llh = body("post_base_llh.pos");
    for file in ["post_key_0759_3040_2005040200.pos", "post_wild.pos"] {
        assert_eq!(body(file), llh, "{file}: lines of post_base_llh.pos");
    }
    let header = common::parse_pos_lines(&read_reference_text("post_base_header.pos"));
    let star = common::parse_pos_lines(&read_reference_text("post_base_header_star.pos"));
    assert_eq!(
        (header.len(), star.len()),
        (4, 4),
        "post_base_header.pos: lines"
    );
    for (a, b) in header.iter().zip(&star) {
        // The antenna height of the header of the base file, in steps of 0.1 mm.
        let steps = ((b.height - a.height) * 1e4).round();
        assert_eq!(steps, 40.0, "post_base_header_star.pos: time {}", a.tow);
    }
}

/// The print step of a deviation (m).
const PRINT_STEP: f64 = 1e-4;

#[test]
fn deviations_are_sound() {
    let stable = stable_file_names()
        .into_iter()
        .filter(|name| name.starts_with("post_") && name.ends_with(".pos"))
        .map(|name| format!("stable/{name}"));
    for file in post_files(".pos").into_iter().chain(stable) {
        // In this file of the unchanged program the covariance collapsed; the file of the
        // changed program is checked.
        if file == COLLAPSED_FILE {
            continue;
        }
        // These forms have no latitude and longitude in degrees.
        if ["comb_enu", "form_vel_enu", "flags_over"]
            .iter()
            .any(|form| {
                file.trim_start_matches("stable/")
                    .starts_with(&format!("post_{form}"))
            })
        {
            continue;
        }
        for line in body(&file) {
            if line.ends_with("Q=0, Time mark is not valid") {
                continue;
            }
            let values: Vec<f64> = words(&line)[7..13]
                .iter()
                .map(|w| w.parse().expect("number"))
                .collect();
            let [sdn, sde, sdu, sdne, sdeu, sdun] = values[..] else {
                panic!("{file}: six values")
            };
            assert!(
                sdn != 0.0 && sde != 0.0 && sdu != 0.0,
                "{file}: zero in {line}"
            );
            let [n, e, u] = [sdn, sde, sdu].map(|x| x + PRINT_STEP);
            assert!(
                sdne * sdne <= n * e && sdeu * sdeu <= e * u && sdun * sdun <= u * n,
                "{file}: covariance in {line}"
            );
        }
    }
}

/// The text of a file under `testdata/`.
fn text(relative: &str) -> String {
    std::fs::read_to_string(testdata(relative))
        .unwrap_or_else(|error| panic!("{relative}: {error}"))
}

#[test]
fn input_files_hold_the_stored_parts() {
    let atx = text("antenna/igs14_cut.atx");
    let types: Vec<String> = atx
        .lines()
        .filter(|line| line.get(60..) == Some("TYPE / SERIAL NO    "))
        .map(|line| line[..40].split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let expected = [
        "ASH701945C_M NONE",
        "ASH701945C_M SCIT",
        "BLOCK IIA G01",
        "CNTAT340 NONE",
        "LEIAR25.R3 NONE",
        "TRM29659.00 SCIS",
        "TRM29659.00 NONE",
    ];
    assert_eq!(types, expected, "igs14_cut.atx: antenna blocks");
    let snx = text("station/igs20P2131_cut.snx");
    for block in ["SOLUTION/APRIORI", "SOLUTION/ESTIMATE"] {
        let lines: Vec<&str> = snx
            .lines()
            .skip_while(|line| *line != format!("+{block}"))
            .take_while(|line| *line != format!("-{block}"))
            .collect();
        for code in ["STR1", "STR2", "STK2", "SYDN"] {
            assert!(
                lines.iter().any(|line| line.get(14..18) == Some(code)),
                "igs20P2131_cut.snx: {code} in {block}"
            );
        }
    }
    let obs = text("rinex/STR200AUS_60s_gps.rnx");
    let mut lines = obs
        .lines()
        .skip_while(|line| line.get(60..).map(str::trim_end) != Some("END OF HEADER"))
        .skip(1);
    let mut epochs = 0;
    while let Some(line) = lines.next() {
        assert!(line.starts_with('>'), "STR200AUS_60s_gps.rnx: epoch {line}");
        let satellites: usize = line[32..35].trim().parse().expect("count");
        for _ in 0..satellites {
            let record = lines.next().expect("STR200AUS_60s_gps.rnx: satellite line");
            assert!(record.starts_with('G'), "STR200AUS_60s_gps.rnx: {record}");
        }
        epochs += 1;
    }
    assert_eq!(epochs, 11, "STR200AUS_60s_gps.rnx: epochs");
    let conf = text("options/f9p_ppk.conf");
    let keys = conf
        .lines()
        .filter(|line| !line.starts_with('#') && line.contains('='))
        .count();
    assert_eq!(keys, 125, "f9p_ppk.conf: keys");
    let whole = text("rinex/30400920.05o");
    let lines: Vec<&str> = whole.split_inclusive('\n').collect();
    let part = [&lines[..17], &lines[217..257]].concat().concat();
    assert_eq!(text("rinex/3040_part_0920.05o"), part, "3040_part_0920.05o");
}

#[test]
fn files_have_the_listed_sizes() {
    let commands = read_reference_text("commands.txt");
    let section = commands
        .split_once("\n42. Runs of rnx2rtkp")
        .expect("commands.txt: section 42")
        .1;
    let list = section
        .split_once("\n(i) Size and SHA-256\n")
        .and_then(|(_, rest)| rest.split_once("\nTest: "))
        .expect("commands.txt: part (i)")
        .0;
    let mut listed = BTreeSet::new();
    let mut total = 0;
    for line in list.lines().filter(|line| !line.is_empty()) {
        let [_hash, size, name] = words(line)[..] else {
            panic!("commands.txt: {line}")
        };
        let path = match name.strip_prefix("testdata/") {
            Some(relative) => testdata(relative),
            None => testdata("reference").join(name),
        };
        let size: u64 = size.parse().expect("size");
        let stored = std::fs::metadata(&path)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .len();
        assert_eq!(stored, size, "{name}: size");
        total += size;
        listed.insert(name.to_string());
    }
    assert_eq!(
        (listed.len(), total),
        (128, 672_873),
        "commands.txt: files and bytes"
    );
    for (number, title) in [
        (47, "Runs of rnx2rtkp"),
        (49, "Run of rnx2rtkp"),
        (50, "Runs of rnx2rtkp"),
        (52, "Runs of rnx2rtkp"),
        (59, "Run of rnx2rtkp"),
        (61, "Runs of rnx2rtkp"),
        (62, "Combined runs of rnx2rtkp"),
        (67, "Runs of rnx2rtkp"),
    ] {
        let later = commands
            .split_once(&format!("\n{number}. {title}"))
            .and_then(|(_, section)| section.split_once("\nSize and SHA-256:\n"))
            .and_then(|(_, rest)| rest.split_once("\nTests: "))
            .unwrap_or_else(|| panic!("commands.txt: list of section {number}"))
            .0;
        for line in later.lines().filter(|line| !line.is_empty()) {
            let [_hash, size, name] = words(line)[..] else {
                panic!("commands.txt: {line}")
            };
            let path = match name.strip_prefix("testdata/") {
                Some(relative) => testdata(relative),
                None => testdata("reference").join(name),
            };
            let stored = std::fs::metadata(path)
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .len();
            assert_eq!(stored, size.parse().expect("size"), "{name}: size");
            listed.insert(name.to_string());
        }
    }
    for name in post_files("") {
        assert!(listed.contains(&name), "{name}: no line in commands.txt");
    }
}

/// Number of files of the changed program for the post-processing runs.
const STABLE_POST_FILES: usize = 36;

/// In this run the deviations of the two programs differ by up to 0.0426 m, on lines whose
/// deviations are metres. This bound compares the two programs of the reference, never the
/// port with one of them.
const DGPS_COMBINED_FILE: &str = "post_dgps_comb.pos";

/// Largest difference of a deviation (m) in `DGPS_COMBINED_FILE`, with a float margin.
const DGPS_COMBINED_DEVIATION_BOUND: f64 = 0.043;

/// The file in which the covariance of the unchanged program collapses (variances of 0 and
/// deviations of thousands of metres, with east, north, up positions): its deviations are no
/// expected values.
const COLLAPSED_FILE: &str = "post_flags_enu.pos";

/// Largest difference of east, north and up in `COLLAPSED_FILE` (m). Largest measured: 0.0097.
const COLLAPSED_POSITION_BOUND: f64 = 0.01;

/// The one line whose Q differs: file, time of week (s), old Q and new Q.
const CHANGED_Q: (&str, &str, &str, &str) = ("post_comb_valid.pos", "173760.000", "1", "2");

/// The files whose positions are equal as numbers: x, y and z, east, north and up, or degrees,
/// minutes and seconds.
const EQUAL_POSITIONS: [&str; 4] = [
    "post_comb_enu_xyz.pos",
    "post_comb_enu.pos",
    "post_form_vel_enu.pos",
    "post_flags_over.pos",
];

/// Largest difference of a position on one axis (m). Largest measured: 0.00036. A line of a
/// combined run is the weighted mean of two directions that can be far apart, so a small change
/// of a weight moves it more than one print step.
const POSITION_DIFFERENCE_BOUND: f64 = 5e-4;

/// The same for the run `comb_valid` (m). Largest measured: 0.0095, where the two directions
/// are 4.6 deviations apart.
const VALIDATED_POSITION_BOUND: f64 = 0.01;

/// Largest difference of a velocity and of its deviation (m/s), with a float margin. Largest
/// measured: 1e-5.
const VELOCITY_BOUND: f64 = 2e-5 + 1e-9;

/// The header lines of a stored file.
fn header(name: &str) -> Vec<String> {
    read_reference_text(name)
        .lines()
        .filter(|line| line.starts_with('%'))
        .map(String::from)
        .collect()
}

/// The word `index` as a number.
fn value(words: &[&str], index: usize) -> f64 {
    words[index]
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {}", words[index]))
}

/// The distances of the positions of two solution lines on north, east and up (m).
fn distances(old: &[&str], new: &[&str]) -> [f64; 3] {
    let radius = rtklib2_core::consts::RE_WGS84;
    let latitude = value(old, 2).to_radians();
    [
        (value(new, 2) - value(old, 2)).to_radians() * radius,
        (value(new, 3) - value(old, 3)).to_radians() * radius * latitude.cos(),
        value(new, 4) - value(old, 4),
    ]
    .map(f64::abs)
}

/// Compares one line of a file of the changed program with the line of the unchanged one.
/// Returns whether it is the line of `CHANGED_Q`.
fn check_line(file: &str, old: &str, new: &str) -> bool {
    let at = format!("{file}: {new}");
    if new.ends_with("Q=0, Time mark is not valid") {
        assert_eq!(new, old, "{at}");
        return false;
    }
    let (old, new) = (words(old), words(new));
    assert_eq!(new.len(), old.len(), "{at}: words");
    let name = file.trim_start_matches("post_").trim_end_matches(".pos");
    let q = q_index(name);
    // Degrees, minutes and seconds take the words 2 to 7 in place of 2 and 3.
    let shift = q - 5;
    assert_eq!(new[..2], old[..2], "{at}: time");
    assert_eq!(new[q + 1], old[q + 1], "{at}: satellites");
    assert_eq!(new[q + 8], old[q + 8], "{at}: age");
    let changed = new[q] != old[q];
    if changed {
        assert_eq!((file, new[1], old[q], new[q]), CHANGED_Q, "{at}: Q");
    }
    if file == COLLAPSED_FILE {
        for index in 2..5 {
            let difference = (value(&new, index) - value(&old, index)).abs();
            assert!(
                difference <= COLLAPSED_POSITION_BOUND,
                "{at}: position {index}"
            );
        }
        return changed;
    }
    let deviation_bound = if file == DGPS_COMBINED_FILE {
        DGPS_COMBINED_DEVIATION_BOUND
    } else {
        BASE_LINE_DEVIATION_BOUND
    };
    for index in q + 2..q + 8 {
        let difference = (value(&new, index) - value(&old, index)).abs();
        assert!(difference <= deviation_bound, "{at}: deviation {index}");
    }
    let ratio = (value(&new, q + 9) - value(&old, q + 9)).abs();
    assert!(ratio <= RTK_RATIO_BOUND, "{at}: ratio");
    for index in q + 10..new.len() {
        let difference = (value(&new, index) - value(&old, index)).abs();
        assert!(difference <= VELOCITY_BOUND, "{at}: velocity {index}");
    }
    if EQUAL_POSITIONS.contains(&file) {
        for index in 2..5 + shift {
            assert_eq!(value(&new, index), value(&old, index), "{at}: position");
        }
    } else {
        let bound = if file == CHANGED_Q.0 {
            VALIDATED_POSITION_BOUND
        } else {
            POSITION_DIFFERENCE_BOUND
        };
        for distance in distances(&old, &new) {
            assert!(distance <= bound, "{at}: position {distance}");
        }
    }
    changed
}

#[test]
fn stable_files_are_near_the_files_of_the_unchanged_program() {
    let files: Vec<String> = stable_file_names()
        .into_iter()
        .filter(|name| name.starts_with("post_"))
        .collect();
    assert_eq!(files.len(), STABLE_POST_FILES);
    let mut changed_q = 0;
    for file in files {
        let stable = format!("stable/{file}");
        assert_eq!(header(&stable), header(&file), "{file}: header");
        let (old, new) = (body(&file), body(&stable));
        assert_eq!(new.len(), old.len(), "{file}: lines");
        assert_ne!(new, old, "{file}: equal");
        for (old, new) in old.iter().zip(&new) {
            changed_q += usize::from(check_line(&file, old, new));
        }
    }
    assert_eq!(changed_q, 1, "lines with another Q");
}

// Section 49: one station file split by system over two RINEX versions.
#[test]
fn the_files_of_two_versions_split_the_systems() {
    let read = |name: &str| {
        rtklib2_formats::rinex::read_obs_file(testdata(&format!("reference/{name}")))
            .unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    for (name, version, gps) in [
        ("post_mix_a_211.obs", 2.11, true),
        ("post_mix_b_304.obs", 3.04, false),
    ] {
        let file = read(name);
        assert_eq!(file.version, version, "{name}: version");
        assert_eq!(file.epochs.len(), 4, "{name}: epochs");
        for epoch in &file.epochs {
            assert!(!epoch.satellites.is_empty(), "{name}: satellites");
            let only = epoch
                .satellites
                .iter()
                .all(|sat| (sat.satellite.system() == rtklib2_core::sat::System::Gps) == gps);
            assert!(only, "{name}: systems");
        }
    }
}
