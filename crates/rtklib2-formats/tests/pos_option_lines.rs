//! The lines with the processing options against the headers of the stored files of the
//! C program `rnx2rtkp` built from the reference commit (commands:
//! `testdata/reference/commands.txt`, sections 42 and 44; files of the folder `stable`:
//! section 45). The options of a run are read from its option file.

mod common;

use common::{header_of, option_lines_of, read_stable_or_original_text, testdata};
use rtklib2_formats::antex::read_antenna_file;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::pos::{PosOptions, PosWriter};
use rtklib2_formats::rinex::read_obs_file;

/// A stored run whose header has option lines: the C file and the option file.
struct Run {
    name: &'static str,
    conf: &'static str,
}

const fn run(name: &'static str, conf: &'static str) -> Run {
    Run { name, conf }
}

/// Of the command lines only `-ti`, `-r`, `-y` differ from the option files; none of
/// them changes a line.
#[rustfmt::skip]
const RUNS: [Run; 17] = [
    run("post_ant_name", "reference/post_ant_name.conf"),
    run("post_form_dgps", "reference/post_form_dgps.conf"),
    run("post_form_lc", "reference/post_form_lc.conf"),
    run("post_form_only_opts", "reference/post_form_only_opts.conf"),
    run("post_form_rtk", "reference/post_form_rtk.conf"),
    run("post_form_single", "reference/post_form_single.conf"),
    run("post_form_ztd", "reference/post_form_ztd.conf"),
    run("post_opt_ppk", "options/f9p_ppk.conf"),
    run("post_opt_unusual", "options/unusual.conf"),
    run("pos_write_fixed", "reference/pos_write_fixed.conf"),
    run("pos_write_moving", "reference/pos_write_moving.conf"),
    run("pos_write_opts", "reference/pos_write_opts.conf"),
    run("pos_write_ppp_fixed", "reference/pos_write_ppp_fixed.conf"),
    run("pos_write_ppp_kine", "reference/pos_write_ppp_kine.conf"),
    run("pos_write_ppp_static", "reference/pos_write_ppp_static.conf"),
    run("pos_write_single_enu", "reference/pos_write_single_enu.conf"),
    run("pos_write_systems", "reference/pos_write_systems.conf"),
];

fn set_of(conf: &str) -> OptionSet {
    read_options_file(testdata(conf)).expect("option file").0
}

/// The option lines of a run. The one run that names antenna types takes them from its
/// antenna file and the headers of its observation files.
fn lines_of_run(run: &Run) -> Vec<String> {
    let set = set_of(run.conf);
    if run.name != "post_ant_name" {
        return set.option_lines(None);
    }
    let file = read_antenna_file(testdata("antenna/igs14_cut.atx")).expect("antenna file");
    let [rover, base] = [
        "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
        "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    ]
    .map(|path| read_obs_file(testdata(path)).expect("observations").station);
    let (_, setups, _) = set.rtk_options_with_antennas(&rover, &base, &file);
    set.option_lines(Some(&setups))
}

fn c_file(run: &Run) -> String {
    read_stable_or_original_text(&format!("{}.pos", run.name))
}

#[test]
fn the_option_lines_of_each_stored_run_are_those_of_c() {
    for run in &RUNS {
        let c = c_file(run);
        let c = option_lines_of(&c);
        assert!(!c.is_empty(), "{}", run.name);
        assert_eq!(lines_of_run(run), c, "{}", run.name);
    }
}

/// The words of each line: the label and the words that the value can have.
#[rustfmt::skip]
const WORDS: [(&str, &[&str]); 12] = [
    ("pos mode", &["Single", "DGPS", "Kinematic", "Static", "Static-Start", "Moving-Base",
        "Fixed", "PPP Kinematic", "PPP Static", "PPP Fixed"]),
    ("freqs", &["L1", "L1+L2/E5b", "L1+L2/E5b+L5", "L1+L2/E5b+L5+L6"]),
    ("solution", &["Forward", "Backward", "Combined-Phase Reset", "Combined-No Phase Reset"]),
    ("dynamics", &["on", "off"]),
    ("tidecorr", &["solid", "otl", "spole"]),
    ("ionos opt", &["OFF", "Broadcast", "SBAS", "Iono-Free LC", "Estimate TEC", "IONEX TEC",
        "QZSS Broadcast"]),
    ("tropo opt", &["OFF", "Saastamoinen", "SBAS", "Estimate ZTD", "Estimate ZTD+Grad"]),
    ("ephemeris", &["Broadcast", "Precise", "Broadcast+SBAS", "Broadcast+SSR APC",
        "Broadcast+SSR CoM"]),
    ("navi sys", &["GPS", "GLONASS", "Galileo", "QZSS", "BDS", "NavIC", "SBAS"]),
    ("amb res", &["OFF", "Continuous", "Instantaneous", "Fix and Hold"]),
    ("amb glo", &["OFF", "ON", "AutoCal", "Fix and Hold"]),
    ("amb bds", &["on", "off"]),
];

/// The lines with numbers and names in place of words.
const OTHER_LABELS: [&str; 5] = ["elev mask", "val thres", "baseline", "antenna1", "antenna2"];

/// The label and the value of a line of a header.
fn parts(line: &str) -> (&str, &str) {
    let (label, value) = line.split_once(':').expect("a label");
    (label.trim_end(), value.trim())
}

/// Whether the value of a line holds the word. The lines of the tides and of the systems
/// list several words.
fn holds(label: &str, value: &str, word: &str) -> bool {
    match label {
        "tidecorr" | "navi sys" => value.split(' ').any(|part| part == word),
        _ => value == word,
    }
}

#[test]
fn each_word_and_each_line_is_in_a_stored_file_of_c() {
    let files: Vec<String> = RUNS.iter().map(c_file).collect();
    let of_c: Vec<String> = files.iter().flat_map(|c| option_lines_of(c)).collect();
    let lines: Vec<(&str, &str)> = of_c.iter().map(|line| parts(line)).collect();
    let mut reached = 0;
    for (label, words) in WORDS {
        for word in words {
            let found = lines
                .iter()
                .any(|&(at, value)| at == label && holds(label, value, word));
            assert!(found, "{label}: {word}");
            reached += 1;
        }
    }
    assert_eq!(reached, 57);
    for label in OTHER_LABELS {
        assert!(lines.iter().any(|&(at, _)| at == label), "{label}");
    }
    for &(label, _) in &lines {
        assert!(
            WORDS.iter().any(|(at, _)| *at == label) || OTHER_LABELS.contains(&label),
            "{label}"
        );
    }
}

/// Values that no stored run has, typed by hand: a line with no value to show is left
/// out. There is no `baseline` line in a moving base run with a length of 0, nor in
/// another mode with a length.
#[test]
fn lines_without_a_value_are_left_out() {
    let mut set = OptionSet::default();
    set.set("pos1-navsys", "0").expect("no system");
    set.set("pos2-arthres", "0").expect("no threshold");
    let lines = set.option_lines(None);
    assert!(lines.iter().any(|line| line == "navi sys  :"), "{lines:?}");
    for label in ["val thres", "amb glo", "amb bds", "baseline"] {
        assert!(!lines.iter().any(|line| line.starts_with(label)), "{label}");
    }
    for (mode, length) in [("movingbase", "0"), ("kinematic", "100")] {
        let mut set = OptionSet::default();
        set.set("pos1-posmode", mode).expect("a mode");
        set.set("pos2-baselen", length).expect("a length");
        let lines = set.option_lines(None);
        assert!(
            !lines.iter().any(|line| line.starts_with("baseline")),
            "{mode}: {lines:?}"
        );
    }
}

/// An antenna line holds the name and the delta of the set-up, not those of the keys.
/// The type `*` takes both from the observation header: type `ASH701945C_M    NONE` and
/// 0.004 m up. A type that the antenna file lacks has an empty name and the delta of the
/// keys.
#[test]
fn antenna_lines_hold_the_name_and_delta_of_the_set_up() {
    let mut set = OptionSet::default();
    for (key, value) in [
        ("ant1-anttype", "*"),
        ("ant1-antdele", "1"),
        ("ant1-antdeln", "2"),
        ("ant1-antdelu", "3"),
        ("ant2-anttype", "NO_SUCH_TYPE    NONE"),
        ("ant2-antdele", "0.5"),
        ("ant2-antdeln", "0.25"),
        ("ant2-antdelu", "0.125"),
    ] {
        set.set(key, value).expect("a value");
    }
    let file = read_antenna_file(testdata("antenna/igs14_cut.atx")).expect("antenna file");
    let header = testdata("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let station = read_obs_file(header).expect("observations").station;
    let (_, setups, _) = set.rtk_options_with_antennas(&station, &station, &file);
    let lines = set.option_lines(Some(&setups));
    let antennas: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with("antenna"))
        .collect();
    assert_eq!(
        antennas,
        [
            "antenna1  : ASH701945C_M    NONE  ( 0.0000  0.0000  0.0040)",
            "antenna2  :                       ( 0.5000  0.2500  0.1250)",
        ]
    );
}

/// The writer puts the lines into the header of the C file: the header of these two runs
/// is whole. The times and the base of the header are those that the C file prints; the
/// run over files of the crate `rtklib2-stream` proves them.
#[test]
fn the_writer_gives_the_whole_header_of_two_runs() {
    for name in ["post_form_rtk", "pos_write_opts"] {
        let run = RUNS.iter().find(|run| run.name == name).expect("a run");
        let c = c_file(run);
        let header: String = c
            .split_inclusive('\n')
            .take_while(|line| line.starts_with('%'))
            .collect();
        let set = set_of(run.conf);
        let mut options: PosOptions = set.pos_options().0;
        options.option_lines = set.option_lines(None);
        options.base = set.base_position();
        let head = header_of(&header);
        assert_eq!(head.is_some(), set.writes_header(), "{name}");
        let writer = PosWriter::with_options(Vec::new(), head.as_ref(), &options).expect("writer");
        assert_eq!(
            String::from_utf8(writer.into_inner()).expect("text"),
            header
        );
    }
}
