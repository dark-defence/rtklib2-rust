//! Checks of the stored C output of the RTK runs with integer ambiguities.
//!
//! Source of every expected number: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (section 38: option files, commands, counts
//! and line formats; section 14: the soundness counts). The test reads stored files only; it
//! does not run the engine.

mod common;

use common::{conf_entries, parse_pos_lines, read_rtk_run_file};

/// The 14 keys that each option file has after `pos2-bdsarmode`, with the default values of
/// the C program (section 38, part (a)).
const ADDED_KEYS: [(&str, &str); 14] = [
    ("pos2-arfilter", "on"),
    ("pos2-arthresmin", "3"),
    ("pos2-arthresmax", "3"),
    ("pos2-arthres2", "0"),
    ("pos2-arthres3", "1e-09"),
    ("pos2-arthres4", "1e-05"),
    ("pos2-varholdamb", "0.1"),
    ("pos2-gainholdamb", "0.01"),
    ("pos2-minfixsats", "4"),
    ("pos2-minholdsats", "5"),
    ("pos2-mindropsats", "10"),
    ("pos2-arelmask", "0"),
    ("pos2-arminfix", "20"),
    ("pos2-elmaskhold", "0"),
];

/// The starts of the line kinds of an extract, in the order of section 38, part (d). The
/// first kind is each message line `2 hh:mm:ss.ss: `.
const KINDS: [&str; 24] = [
    "2 ",
    "3 rtkpos  : time=",
    "3 udbias : obs outage counter overflow",
    "3 posvar=",
    "3 prevRatios= ",
    "3 num ambiguities used last AR: ",
    "3 Skip AR",
    "3 ddidx: ",
    "3 refSats=",
    "3 fixSats=",
    "3 N(0)=",
    "3 Qb*1000=",
    "3 N(1)=",
    "3 N(2)=",
    "3 resamb : ",
    "3 AR: exclude sat ",
    "3 AR: restore sat ",
    "3 low ratio: ",
    "3 remove sat ",
    "3 rerun AR ",
    "3 holdamb :",
    "3 holdamb: not enough sats",
    "3 Fix and hold complete",
    "3 No data for > 5 min",
];

/// What section 38 says of one run.
struct RunFacts {
    name: &'static str,
    /// The option file of section 13 or 14 that the run starts from.
    start: &'static str,
    /// The values that differ from that file and from `ADDED_KEYS`, as `key=value`.
    changes: &'static [&'static str],
    /// Solution lines with Q 1 (fixed) and Q 2 (float). No line has another Q.
    q: [usize; 2],
    /// Lines of the extract for each kind of `KINDS`.
    kinds: [usize; 24],
}

const RUNS: [RunFacts; 13] = [
    RunFacts {
        name: "gps_ar_cont",
        start: "gps_nodyn",
        changes: &["pos2-armode=continuous"],
        q: [111, 4],
        kinds: [
            5, 120, 2, 115, 115, 115, 4, 111, 111, 111, 111, 111, 111, 111, 111, 0, 0, 0, 0, 0, 0,
            0, 0, 0,
        ],
    },
    RunFacts {
        name: "gps_ar_inst",
        start: "gps_nodyn",
        changes: &["pos2-armode=instantaneous", "pos2-arthres1=10"],
        q: [114, 1],
        kinds: [
            5, 120, 0, 115, 115, 115, 1, 114, 114, 114, 114, 114, 114, 114, 114, 0, 0, 0, 0, 0, 0,
            0, 0, 0,
        ],
    },
    RunFacts {
        name: "gps_ar_hold",
        start: "gps_nodyn",
        changes: &["pos2-armode=fix-and-hold"],
        q: [111, 4],
        kinds: [
            5, 120, 2, 115, 115, 115, 4, 111, 111, 111, 111, 111, 111, 111, 111, 0, 0, 0, 0, 0, 92,
            0, 0, 0,
        ],
    },
    RunFacts {
        name: "gps_ar_iono",
        start: "gps_iono",
        changes: &["pos2-armode=continuous"],
        q: [111, 4],
        kinds: [
            5, 120, 2, 115, 115, 115, 4, 111, 111, 111, 111, 111, 111, 111, 111, 0, 0, 0, 0, 0, 0,
            0, 0, 0,
        ],
    },
    RunFacts {
        name: "gps_ar_start",
        start: "gps_nodyn",
        changes: &["pos1-posmode=static-start", "pos2-armode=continuous"],
        q: [112, 3],
        kinds: [
            5, 120, 2, 115, 115, 115, 3, 112, 112, 112, 112, 112, 112, 112, 112, 0, 0, 0, 0, 0, 0,
            0, 1, 0,
        ],
    },
    RunFacts {
        name: "gps_ar_gap",
        start: "gps_static",
        changes: &[
            "pos1-posmode=static-start",
            "pos2-armode=continuous",
            "pos2-arminfix=1",
        ],
        q: [10, 1],
        kinds: [
            0, 11, 0, 11, 11, 11, 1, 10, 10, 10, 10, 10, 10, 10, 10, 0, 0, 0, 0, 0, 0, 0, 10, 10,
        ],
    },
    RunFacts {
        name: "multi_ar_cont",
        start: "multi_static",
        changes: &[
            "pos2-armode=continuous",
            "pos2-gloarmode=on",
            "pos2-bdsarmode=on",
        ],
        q: [118, 2],
        kinds: [
            50, 120, 21, 120, 120, 120, 2, 149, 149, 149, 149, 149, 149, 149, 118, 0, 0, 31, 53,
            31, 0, 0, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_inst",
        start: "multi_l3",
        changes: &[
            "pos2-armode=instantaneous",
            "pos2-gloarmode=on",
            "pos2-arthres1=1000",
        ],
        q: [86, 34],
        kinds: [
            1795, 120, 0, 120, 120, 120, 0, 128, 128, 128, 128, 128, 128, 128, 87, 34, 22, 20, 15,
            8, 0, 0, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_part",
        start: "multi_static",
        changes: &[
            "pos2-armode=continuous",
            "pos2-gloarmode=on",
            "pos2-bdsarmode=on",
            "pos2-arfilter=off",
            "pos2-arthres=5.7",
            "pos2-arthresmin=2",
            "pos2-arthresmax=2.17",
            "pos2-arlockcnt=2",
            "pos2-minfixsats=45",
            "pos2-mindropsats=46",
            "pos2-arelmask=15.5",
        ],
        q: [105, 15],
        kinds: [
            29, 120, 21, 120, 120, 120, 2, 118, 118, 118, 115, 115, 115, 115, 105, 7, 5, 0, 0, 0,
            0, 0, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_hold",
        start: "multi_static",
        changes: &[
            "pos2-armode=fix-and-hold",
            "pos2-gloarmode=fix-and-hold",
            "pos2-bdsarmode=on",
            "pos2-arthresmin=2.5",
            "pos2-minholdsats=34",
            "pos2-varholdamb=0.01",
            "pos2-gainholdamb=0.1",
            "pos2-elmaskhold=20",
        ],
        q: [118, 2],
        kinds: [
            56, 120, 21, 120, 120, 120, 2, 136, 136, 136, 136, 136, 136, 136, 118, 0, 0, 18, 34,
            18, 99, 21, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_glo",
        start: "multi_static",
        changes: &[
            "pos2-armode=fix-and-hold",
            "pos2-gloarmode=fix-and-hold",
            "pos2-bdsarmode=on",
            "pos2-arfilter=off",
        ],
        q: [97, 23],
        kinds: [
            72, 120, 21, 120, 120, 120, 2, 134, 134, 134, 134, 134, 134, 134, 97, 21, 16, 0, 0, 0,
            22, 0, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_auto",
        start: "multi_static",
        changes: &[
            "pos2-armode=fix-and-hold",
            "pos2-gloarmode=autocal",
            "pos2-bdsarmode=on",
            "pos2-arminfix=10",
            "pos2-arthres2=0.01",
            "pos2-arthres3=1e-06",
            "pos2-arthres4=0.001",
        ],
        q: [118, 2],
        kinds: [
            44, 120, 21, 120, 120, 120, 2, 143, 143, 143, 143, 143, 143, 143, 118, 0, 0, 25, 44,
            25, 109, 0, 0, 0,
        ],
    },
    RunFacts {
        name: "multi_ar_kin",
        start: "multi_kin",
        changes: &[
            "pos2-armode=fix-and-hold",
            "pos2-gloarmode=off",
            "pos2-bdsarmode=on",
        ],
        q: [118, 2],
        kinds: [
            42, 120, 21, 120, 120, 120, 2, 132, 132, 132, 132, 132, 132, 132, 119, 0, 0, 14, 29,
            14, 99, 0, 0, 0,
        ],
    },
];

#[test]
fn option_files_differ_from_the_start_file_as_section_38_says() {
    for run in &RUNS {
        let mut expected = conf_entries(&read_rtk_run_file(run.start, ".conf"));
        let after = expected
            .iter()
            .position(|(key, _)| key == "pos2-bdsarmode")
            .expect("pos2-bdsarmode")
            + 1;
        let added = ADDED_KEYS.map(|(key, value)| (key.to_string(), value.to_string()));
        expected.splice(after..after, added);
        for change in run.changes {
            let (key, value) = change.split_once('=').expect("key=value");
            let entry = expected.iter_mut().find(|(k, _)| k == key);
            entry.unwrap_or_else(|| panic!("no key {key}")).1 = value.to_string();
        }
        let entries = conf_entries(&read_rtk_run_file(run.name, ".conf"));
        assert_eq!(entries, expected, "{}", run.name);
    }
}

#[test]
fn solution_files_have_the_q_counts_of_section_38() {
    for run in &RUNS {
        let lines = parse_pos_lines(&read_rtk_run_file(run.name, ".pos"));
        let count = |q| lines.iter().filter(|line| line.q == q).count();
        assert_eq!([count(1), count(2)], run.q, "{} Q", run.name);
        assert_eq!(lines.len(), count(1) + count(2), "{} other Q", run.name);
    }
}

#[test]
fn trace_extracts_have_the_line_kinds_of_section_38() {
    for run in &RUNS {
        let text = read_rtk_run_file(run.name, "_trace.txt");
        let mut counts = [0_usize; 24];
        for line in text.lines() {
            let kind = KINDS.iter().position(|start| line.starts_with(start));
            counts[kind.unwrap_or_else(|| panic!("{}: unknown line {line:?}", run.name))] += 1;
        }
        assert_eq!(counts, run.kinds, "{} line kinds", run.name);
    }
}
