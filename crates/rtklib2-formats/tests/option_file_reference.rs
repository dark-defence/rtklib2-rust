//! The reader and the writer of option files on the stored option files.
//!
//! `testdata/options/unusual.conf` holds lines that RTKLIB-EX reads in a doubtful way;
//! its texts of RTKLIB-EX name the lines 7, 11 and 14. `testdata/options/opts1.conf`
//! and `testdata/options/rtknavi_example.conf` are files of the RTKLIB-EX repository.
//! `testdata/options/lists_written.conf` is the file that holds the values of
//! `testdata/options/lists.conf` in their written form; its values and texts do not
//! come from the code under test. The key lines of `testdata/options/f9p_ppk.conf` and
//! `testdata/options/rtknavi_example.conf` are text of RTKLIB programs. Each assert
//! message names the stored file.
//!
//! The options that a set gives to the engines are compared with the options that the
//! other RTK tests read from the same files by code of their own, and those give the
//! text of RTKLIB-EX (`rtk_harness`). The expected lists of values that the library
//! cannot do are typed by hand from the lines of each file. The runs of `lists.conf`
//! and `unusual.conf` are compared with `testdata/reference/options_lists.pos` and
//! `post_opt_unusual.pos`, output of RTKLIB-EX (`commands.txt`, the section on option
//! files). The way back takes the options of those tests into a set and reads them
//! from its written form. The writer options of the stored files of the forms of a
//! solution file are typed by hand from their lines.

mod common;
mod rtk_harness;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, RTK_DYNAMICS_RUN, RTK_FIX_RUNS, RTK_OPTION_RUNS,
    RTK_RUNS, assert_pos_values, header_of, option_lines_of, parse_pos_lines, read_bytes,
    read_reference_text, str1_epochs, str1_nav, testdata,
};
use rtk_harness::{
    WHOLE_C_TEXT_RULE, pair_options, pos_solution_lines, pos_solution_text_lines, read_rtk_run,
    rtk_run_inputs, take_time_step,
};
use rtklib2_core::rtk::Rtk;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_formats::options::{
    OptionNoteKind as Kind, OptionSet, UnsupportedOption, read_options, read_options_file,
};
use rtklib2_formats::pos::{
    PosAngleForm, PosForm, PosOptions, PosTimeForm, PosTimeSystem, PosWriter,
};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The names of the stored option files, below `testdata/`.
fn stored_files() -> Vec<String> {
    let mut names = Vec::new();
    for folder in ["options", "reference"] {
        for entry in std::fs::read_dir(testdata(folder)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".conf") {
                names.push(format!("{folder}/{name}"));
            }
        }
    }
    names.sort();
    names
}

fn written(set: &OptionSet) -> String {
    let mut file = Vec::new();
    set.write(&mut file, "rtklib2 options").unwrap();
    String::from_utf8(file).unwrap()
}

/// Read, write and read: an equal set and no note. The written files stay in a folder
/// of the build, so that RTKLIB-EX can read them (section of `commands.txt` on option
/// files).
#[test]
fn each_stored_file_is_read_back_from_its_written_form() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("written-options");
    std::fs::create_dir_all(&folder).unwrap();
    println!("written option files: {}", folder.display());
    let names = stored_files();
    assert!(names.len() >= 105, "{} stored option files", names.len());
    let mut used = BTreeSet::new();
    for name in names {
        let (set, _) = read_options_file(testdata(&name)).unwrap();
        let file = name.rsplit('/').next().unwrap();
        assert!(used.insert(file.to_owned()), "{name}: name used twice");
        let path = folder.join(file);
        std::fs::write(&path, written(&set)).unwrap();
        let (read, notes) = read_options_file(&path).unwrap();
        assert_eq!(notes, [], "{name}");
        assert_eq!(read, set, "{name}");
    }
}

#[test]
fn hand_written_lists_are_written_as_the_written_file() {
    let (set, _) = read_options_file(testdata("options/lists.conf")).unwrap();
    let expected = String::from_utf8(read_bytes("options/lists_written.conf")).unwrap();
    assert_eq!(written(&set), expected, "lists.conf");
}

/// The key lines of a file that differ from the lines of the written form of its set,
/// as pairs of the text of the file and the written text; and the count of key lines.
fn other_lines(name: &str) -> (usize, Vec<(String, String)>) {
    let (set, _) = read_options_file(testdata(name)).unwrap();
    let ours = written(&set);
    let text = String::from_utf8(read_bytes(name)).unwrap();
    let key = |line: &str| line.split('=').next().unwrap().trim_end().to_owned();
    let mut count = 0;
    let mut other = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || !line.contains('=') {
            continue;
        }
        count += 1;
        let written = ours.lines().find(|ours| key(ours) == key(line)).unwrap();
        if written != line {
            other.push((line.to_owned(), written.to_owned()));
        }
    }
    (count, other)
}

/// The other lines have the comment text of an older version of RTKLIB.
#[test]
fn files_of_rtklib_programs_keep_their_key_lines() {
    let pair = |file: &str, ours: &str| (file.to_owned(), ours.to_owned());
    let tides = pair(
        "pos1-tidecorr      =off        # (0:off,1:on,2:otl)",
        "pos1-tidecorr      =0          # (1:solid+2:otl+4:spole)",
    );
    let limit = |number: &str| {
        let line = format!("pos2-rejionno      ={number}          # (m");
        pair(&format!("{line})"), &format!("{line} (DEPRECATED))"))
    };
    let expected = (125, vec![tides, limit("2")]);
    assert_eq!(
        other_lines("options/f9p_ppk.conf"),
        expected,
        "f9p_ppk.conf"
    );
    let expected = (125, vec![limit("1")]);
    let name = "options/rtknavi_example.conf";
    assert_eq!(other_lines(name), expected, "rtknavi_example.conf");
}

fn notes(name: &str) -> Vec<(usize, Kind)> {
    let (_, notes) = read_options_file(testdata(name)).unwrap();
    notes
        .into_iter()
        .map(|note| (note.line, note.kind))
        .collect()
}

fn read_as(key: &'static str, written: &str, used: &str) -> Kind {
    Kind::ValueReadAs {
        key,
        written: written.into(),
        used: used.into(),
    }
}

fn part(name: &str, key: &'static str) -> Kind {
    Kind::PartOfKey {
        name: name.into(),
        key,
    }
}

fn not_used(key: &'static str, value: &str) -> Kind {
    Kind::ValueNotUsed {
        key,
        value: value.into(),
    }
}

#[test]
fn unusual_file_gives_its_notes() {
    let expected = [
        (4, part("frequency", "pos1-frequency")),
        (6, Kind::Repeated { key: "pos1-elmask" }),
        (6, read_as("pos1-elmask", "17.5deg", "17.5")),
        (7, not_used("pos1-dynamics", " off")),
        (8, read_as("pos1-ionoopt", "brd", "brdc")),
        (10, read_as("pos1-soltype", "", "forward")),
        (11, Kind::NoEqualSign),
        (
            12,
            Kind::UnknownKey {
                name: "pos9-unknown".into(),
            },
        ),
        (
            13,
            Kind::UnknownKey {
                name: "  pos1-navsys".into(),
            },
        ),
        (14, not_used("pos2-armode", "hold")),
        (15, Kind::Repeated { key: "pos2-armode" }),
        (18, read_as("out-timeform", "h", "hms")),
    ];
    assert_eq!(notes("options/unusual.conf"), expected, "unusual.conf");
}

#[test]
fn stored_files_of_runs_give_no_note() {
    let mut names: Vec<String> = std::fs::read_dir(testdata("reference"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".conf"))
        .map(|name| format!("reference/{name}"))
        .collect();
    assert!(names.len() >= 99, "{} stored option files", names.len());
    names.extend([
        "options/f9p_ppk.conf".into(),
        "options/rtknavi_example.conf".into(),
    ]);
    for name in names {
        assert_eq!(notes(&name), [], "{name}");
    }
}

#[test]
fn old_file_gives_two_notes() {
    let expected = [
        (8, part("pos1-snrmask", "pos1-snrmask_r")),
        (
            44,
            Kind::UnknownKey {
                name: "stats-errratio".into(),
            },
        ),
    ];
    assert_eq!(notes("options/opts1.conf"), expected, "opts1.conf");
}

#[test]
fn hand_written_lists_give_the_values_of_the_written_file() {
    let expected = [
        (3, part("exclsat", "pos1-exclsats")),
        (
            3,
            read_as(
                "pos1-exclsats",
                "G11,G12 +E14 5 194 g13 C99 R14x E21 +E21 +E23 E23",
                "G05 G11 R14 +E14 +E21 E23 J02",
            ),
        ),
        (
            5,
            read_as(
                "pos1-snrmask_L1",
                ",, 38.5,40.25 , 41,x,43",
                "38.5,40.25,41,0,43,0,0,0,0",
            ),
        ),
        (7, read_as("pos1-navsys", "61+2", "61")),
        (8, read_as("stats-snrmax", "+46.5dB", "46.5")),
        (12, read_as("out-timesys", "u", "utc")),
    ];
    assert_eq!(notes("options/lists.conf"), expected, "lists.conf");
    let (lists, _) = read_options_file(testdata("options/lists.conf")).unwrap();
    let (written, notes) = read_options_file(testdata("options/lists_written.conf")).unwrap();
    assert_eq!(notes, [], "lists_written.conf");
    for ((key, value), (_, other)) in lists.iter().zip(written.iter()) {
        assert_eq!(value, other, "lists.conf: {key}");
    }
    assert_eq!(lists, written, "lists.conf");
}

/// The path below `testdata/` of a stored option file of `reference`: the file of the
/// folder `stable` where that one is there, as for the stored output.
fn reference_conf(name: &str) -> String {
    let stable = format!("reference/stable/{name}");
    if testdata(&stable).exists() {
        stable
    } else {
        format!("reference/{name}")
    }
}

fn read_set(name: &str) -> OptionSet {
    read_options_file(testdata(name)).unwrap().0
}

fn keys(list: &[UnsupportedOption]) -> String {
    let keys: Vec<&str> = list.iter().map(|option| option.key).collect();
    keys.join(" ")
}

/// The runs whose option files ask for `fix-and-hold`, with the keys that the list of
/// each then holds.
const HOLD_RUNS: [(&str, &str); 5] = [
    ("gps_ar_hold", "pos2-armode"),
    ("multi_ar_auto", "pos2-armode pos2-gloarmode"),
    ("multi_ar_glo", "pos2-armode pos2-gloarmode"),
    ("multi_ar_hold", "pos2-armode pos2-gloarmode"),
    ("multi_ar_kin", "pos2-armode"),
];

#[test]
fn rtk_options_and_base_of_each_stored_rtk_run_are_those_of_the_harness() {
    let runs: Vec<&str> = RTK_RUNS
        .iter()
        .chain(&RTK_OPTION_RUNS)
        .chain(&RTK_FIX_RUNS)
        .chain([&RTK_DYNAMICS_RUN])
        .copied()
        .collect();
    for name in &runs {
        let set = read_set(&reference_conf(&format!("rtk_{name}.conf")));
        let run = read_rtk_run(name);
        let (options, unsupported) = set.rtk_options();
        assert_eq!(keys(&unsupported), "", "{name}");
        assert_eq!(options, pair_options(&run), "{name}");
        let base = set
            .base_position()
            .map(|p| p.into_array().map(f64::to_bits));
        let expected = run.base_position.into_array().map(f64::to_bits);
        assert_eq!(base, Some(expected), "{name}");
    }
    for (name, expected) in HOLD_RUNS {
        let set = read_set(&reference_conf(&format!("rtk_{name}.conf")));
        assert_eq!(keys(&set.rtk_options().1), expected, "{name}");
    }
    let stored = stored_files()
        .iter()
        .filter(|name| name.starts_with("reference/rtk_"))
        .count();
    assert_eq!(stored, runs.len() + HOLD_RUNS.len(), "stored rtk_*.conf");
}

/// The way back: the options of each stored RTK run that the library can do, set in
/// a set, written and read, give equal options and an empty list.
#[test]
fn rtk_options_of_each_stored_run_come_back_from_a_written_set() {
    let runs = RTK_RUNS
        .iter()
        .chain(&RTK_OPTION_RUNS)
        .chain(&RTK_FIX_RUNS)
        .chain([&RTK_DYNAMICS_RUN]);
    for name in runs {
        let options = pair_options(&read_rtk_run(name));
        let mut set = OptionSet::default();
        set.set_rtk_options(&options);
        let (read, unsupported) = read_again(&set).rtk_options();
        assert_eq!(keys(&unsupported), "", "{name}");
        assert_eq!(read, options, "{name}");
    }
}

/// A stored file with the keys of the list of the engine options (those of
/// `spp_options` for a single point run, else of `rtk_options`), of `post_options` and
/// of `unsupported`.
type FileLists = (&'static str, &'static str, &'static str, &'static str);

#[rustfmt::skip]
const FILE_LISTS: [FileLists; 15] = [
    ("options/f9p_ppk.conf",
        "pos1-soltype pos2-armode pos2-gloarmode ant2-postype",
        "pos1-soltype pos2-armode pos2-gloarmode ant2-postype",
        "pos1-soltype pos2-armode pos2-gloarmode out-outopt out-outstat ant2-postype"),
    ("reference/post_ant_name.conf",
        "ant1-anttype ant1-antdele ant1-antdeln ant1-antdelu \
         ant2-anttype ant2-antdele ant2-antdeln ant2-antdelu",
        "ant1-anttype ant1-antdele ant1-antdeln ant1-antdelu \
         ant2-anttype ant2-antdele ant2-antdeln ant2-antdelu",
        "out-outopt ant1-anttype ant1-antdele ant1-antdeln ant1-antdelu \
         ant2-anttype ant2-antdele ant2-antdeln ant2-antdelu"),
    ("reference/post_base_file.conf", "ant2-postype", "ant2-postype", "ant2-postype"),
    ("reference/post_form_dgps.conf", "pos1-posmode", "pos1-posmode",
        "pos1-posmode out-outopt"),
    ("reference/post_form_lc.conf", "pos1-soltype", "", "out-outopt"),
    ("reference/post_form_single.conf", "", "", "out-outopt"),
    ("options/lists.conf", "", "", "out-outopt"),
    ("reference/post_form_rtk.conf", "", "", "out-outopt"),
    ("reference/post_back_float.conf", "pos1-soltype", "", ""),
    ("reference/post_back_fix.conf", "pos1-soltype", "", ""),
    ("reference/post_comb_float.conf", "pos1-soltype", "pos1-soltype", "pos1-soltype"),
    ("reference/post_one_fore.conf", "", "out-solstatic", "out-solstatic"),
    ("reference/post_one_comb.conf", "pos1-soltype", "pos1-soltype out-solstatic",
        "pos1-soltype out-solstatic"),
    ("reference/rtk_gps_nodyn.conf", "", "", ""),
    ("options/unusual.conf", "", "", "out-outopt"),
];

#[test]
fn unsupported_values_of_stored_files() {
    for (name, engine, post, all) in FILE_LISTS {
        let path = match name.strip_prefix("reference/") {
            Some(file) => reference_conf(file),
            None => name.to_owned(),
        };
        let set = read_set(&path);
        let single = set.get("pos1-posmode").unwrap().to_string() == "single";
        let list = if single {
            set.spp_options().1
        } else {
            set.rtk_options().1
        };
        assert_eq!(keys(&list), engine, "{name}");
        assert_eq!(keys(&set.post_options().1), post, "{name}");
        assert_eq!(keys(&set.unsupported()), all, "{name}");
    }
}

#[test]
fn options_with_an_empty_list_are_accepted_by_the_engine() {
    let mut accepted = 0;
    for name in stored_files() {
        let (options, unsupported) = read_set(&name).rtk_options();
        if unsupported.is_empty() {
            assert!(Rtk::new(options).is_ok(), "{name}");
            accepted += 1;
        }
    }
    assert!(accepted >= 34, "{accepted} files");
}

/// A stored option file of the forms of a solution file with the writer options that
/// differ from the default, and the keys that the writer cannot do. Both are typed by
/// hand from the lines of the file. `pos_write_enu_dms` has no `out-timeform`, so its
/// times are date and time, as in the solution file of RTKLIB-EX for it.
type WriterCase = (&'static str, fn(&mut PosOptions), &'static str);

fn dms(options: &mut PosOptions) {
    options.angle_form = PosAngleForm::DegreesMinutesSeconds;
}

fn baseline(options: &mut PosOptions) {
    options.form = PosForm::Baseline;
}

fn ecef(options: &mut PosOptions) {
    options.form = PosForm::Ecef;
}

fn unchanged(_: &mut PosOptions) {}

fn velocity(options: &mut PosOptions) {
    options.velocity = true;
}

#[rustfmt::skip]
const WRITER_CASES: [WriterCase; 26] = [
    ("pos_form_geoid", unchanged, "out-height"),
    ("pos_form_jst", |o| o.time_system = PosTimeSystem::Jst, ""),
    ("pos_write_dms_south", |o| { dms(o); velocity(o); o.separator = ";".into(); }, ""),
    ("pos_write_enu_dms", |o| {
        baseline(o);
        dms(o);
        velocity(o);
        (o.time_system, o.time_form) = (PosTimeSystem::Jst, PosTimeForm::Calendar);
    }, ""),
    ("pos_write_fixed", unchanged, "out-outopt"),
    ("pos_write_limit", |o| o.max_deviation = Some(0.34), ""),
    ("pos_write_moving", baseline, "out-outopt"),
    ("pos_write_opts", ecef, "out-outopt"),
    ("pos_write_ppp_fixed", unchanged, "out-outopt"),
    ("pos_write_ppp_kine", unchanged, "out-outopt"),
    ("pos_write_ppp_static", unchanged, "out-outopt"),
    ("pos_write_single_enu", baseline, "out-outopt"),
    ("pos_write_systems", ecef, "out-outopt"),
    ("pos_write_vel_llh", velocity, ""),
    ("pos_write_vel_xyz", |o| { ecef(o); velocity(o); }, ""),
    ("post_form_bare", unchanged, ""),
    ("post_form_dec0", |o| o.time_decimals = 0, ""),
    ("post_form_dec12", |o| {
        (o.time_form, o.time_decimals) = (PosTimeForm::Calendar, 12);
    }, ""),
    ("post_form_dgps", unchanged, "out-outopt"),
    ("post_form_lc", unchanged, "out-outopt"),
    ("post_form_maxstd", |o| o.max_deviation = Some(0.6), ""),
    ("post_form_only_opts", unchanged, "out-outopt"),
    ("post_form_rtk", unchanged, "out-outopt"),
    ("post_form_single", unchanged, "out-outopt"),
    ("post_form_vel_enu", |o| { baseline(o); velocity(o); }, ""),
    ("post_form_ztd", unchanged, "out-outopt"),
];

/// The stored option files without a header.
const NO_HEADER: [&str; 3] = ["pos_write_opts", "post_form_bare", "post_form_only_opts"];

#[test]
fn writer_options_of_each_stored_file_of_the_forms() {
    let forms = ["pos_form_", "post_form_", "pos_write_"];
    let stored = stored_files()
        .iter()
        .filter_map(|name| name.strip_prefix("reference/"))
        .filter(|name| forms.iter().any(|form| name.starts_with(form)))
        .count();
    assert_eq!(stored, WRITER_CASES.len(), "stored files of the forms");
    for (name, change, unsupported) in WRITER_CASES {
        let set = read_set(&reference_conf(&format!("{name}.conf")));
        let mut expected = PosOptions::default();
        change(&mut expected);
        let (options, list) = set.pos_options();
        assert_eq!(options, expected, "{name}");
        assert_eq!(keys(&list), unsupported, "{name}");
        assert_eq!(set.writes_header(), !NO_HEADER.contains(&name), "{name}");
    }
}

/// The set that the reader makes of the written form of a set.
fn read_again(set: &OptionSet) -> OptionSet {
    read_options(written(set).as_bytes()).unwrap().0
}

/// The set of a stored file, and the set of the text that the writer makes of it.
fn read_and_written(name: &str) -> [OptionSet; 2] {
    let set = read_set(name);
    let again = read_again(&set);
    [set, again]
}

/// The solution lines of a text of RTKLIB-EX with date and time columns, with the GPS
/// week and the time of week in their place, as `parse_pos_lines` reads them. `week`
/// and `first` are those of the first line, `step` is the time between two lines (s);
/// the fields of the text are separated by `separator`, blanks for `None`.
fn with_week_time(
    text: &str,
    separator: Option<char>,
    week: i32,
    first: u32,
    step: u32,
) -> Vec<common::PosLine> {
    let lines = text.lines().filter(|line| !line.starts_with('%'));
    let rebuilt: Vec<String> = lines
        .zip(0..)
        .map(|(line, index)| {
            let values: Vec<&str> = match separator {
                Some(separator) => line.split(separator).map(str::trim).skip(1).collect(),
                None => line.split_whitespace().skip(2).collect(),
            };
            format!("{week} {} {}", first + step * index, values.join(" "))
        })
        .collect();
    parse_pos_lines(&rebuilt.join("\n"))
}

/// The single point run of `lists.conf` on every tenth epoch of the observation file
/// of station STR1 against the output of RTKLIB-EX for that file.
#[test]
fn single_point_run_of_the_lists_file_is_that_of_c() {
    for set in read_and_written("options/lists.conf") {
        let (options, unsupported) = set.spp_options();
        assert_eq!(unsupported, []);
        assert_lists_run(options);
    }
}

/// The same run with options that went the way back into a default set and were
/// written and read.
#[test]
fn single_point_run_of_the_options_set_back_is_that_of_c() {
    let mut set = OptionSet::default();
    set.set_spp_options(&read_set("options/lists.conf").spp_options().0);
    let (options, unsupported) = read_again(&set).spp_options();
    assert_eq!(unsupported, []);
    assert_lists_run(options);
}

fn assert_lists_run(options: SppOptions) {
    // The file has UTC: its first line is at 172800 s of GPS week 2442.
    let text = read_reference_text("options_lists.pos");
    let lines = with_week_time(&text, Some(';'), 2442, 172_800, 300);
    assert_eq!(lines.len(), 12);
    let nav = str1_nav();
    let mut spp = Spp::new(options);
    let epochs = str1_epochs();
    let solutions: Vec<Solution> = epochs
        .iter()
        .step_by(10)
        .map(|epoch| spp.solve(epoch, &nav).unwrap())
        .collect();
    assert_eq!(solutions.len(), lines.len());
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert_pos_values(
            "lists: ",
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
    }
}

/// The RTK run of `unusual.conf` with a time step of 1200 s on the data of the run
/// `gps_static` against the output of RTKLIB-EX for that file.
#[test]
fn rtk_run_of_the_unusual_file_is_that_of_c() {
    let text = read_reference_text("post_opt_unusual.pos");
    let lines = with_week_time(&text, None, 1316, 518_400, 1200);
    assert_eq!(lines.len(), 3);
    let [rover, base, nav] = rtk_run_inputs("gps_static");
    let nav = read_nav_file(testdata(nav)).unwrap();
    let [rover, base] = [rover, base].map(|path| {
        let mut epochs = read_obs_file(testdata(path)).unwrap().epochs;
        take_time_step(&mut epochs, 1200.0);
        epochs
    });
    assert_eq!((rover.len(), base.len()), (3, 3));
    for set in read_and_written("options/unusual.conf") {
        let (options, unsupported) = set.rtk_options();
        assert_eq!(unsupported, []);
        let base_position = set.base_position().unwrap();
        let mut rtk = Rtk::new(options).unwrap();
        let solutions: Vec<Solution> = rover
            .iter()
            .zip(&base)
            .map(|(rover, base)| {
                assert!((rover.time - base.time).abs() < 0.025);
                rtk.solve(rover, base, &base_position, &nav).unwrap()
            })
            .collect();
        let mut largest = Largest::default();
        for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
            assert_pos_values(
                "unusual: ",
                index,
                solution,
                line,
                &mut largest,
                POSITION_BOUND,
                DEVIATION_BOUND,
            );
            let age = solution.age.unwrap();
            assert_eq!(format!("{age:.2}"), format!("{:.2}", line.age), "{index}");
        }
        // The text of the values: the port writes the week and the time of week.
        let values = |line: &str| {
            line.split_whitespace()
                .skip(2)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let references: Vec<&Solution> = solutions.iter().collect();
        let port: Vec<String> = pos_solution_lines(&references)
            .iter()
            .map(|line| values(line))
            .collect();
        let c: Vec<String> = pos_solution_text_lines(&text)
            .into_iter()
            .map(values)
            .collect();
        let equal = port.iter().zip(&c).filter(|(a, b)| a == b).count();
        println!(
            "unusual: lines with the whole C text: {equal} of {}",
            c.len()
        );
        if WHOLE_C_TEXT_RULE {
            assert_eq!(port, c);
        }
        assert_written_by_the_writer(&set, &solutions, &text);
    }
}

/// The solutions of the run of `unusual.conf` written with the options of its set: the
/// header lines are those of RTKLIB-EX, and in a release build on macOS ARM64 the
/// whole text is. The program, file and time lines of the header and the option lines
/// are taken from the stored file.
fn assert_written_by_the_writer(set: &OptionSet, solutions: &[Solution], text: &str) {
    let (mut options, unsupported) = set.pos_options();
    assert_eq!(keys(&unsupported), "out-outopt", "unusual.conf");
    options.base = set.base_position();
    options.option_lines = option_lines_of(text);
    let header = header_of(text).filter(|_| set.writes_header());
    let mut writer = PosWriter::with_options(Vec::new(), header.as_ref(), &options).unwrap();
    for solution in solutions {
        writer.write(solution).unwrap();
    }
    let written = String::from_utf8(writer.into_inner()).unwrap();
    let comments = |text: &str| {
        let lines = text.lines().filter(|line| line.starts_with('%'));
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(comments(&written), comments(text), "unusual.conf");
    assert_eq!(written.lines().count(), text.lines().count());
    if WHOLE_C_TEXT_RULE {
        assert_eq!(written, text);
    }
}
