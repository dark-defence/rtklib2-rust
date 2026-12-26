// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! Tests of the arguments of `rnx2rtkp`. Expected values: the source of RTKLIB-EX,
//! read, and the known differences of the module documentation of
//! `rnx2rtkp/mod.rs`.

use rtklib2_core::time::CalendarFields;
use rtklib2_formats::options::read_options;

use super::super::front;
use super::*;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

/// Parses `args` to the arguments of a run.
fn config(args: &[&str]) -> Config {
    match parse(&strings(args)) {
        Ok(Command::Run(config)) => *config,
        other => panic!("not a run: {other:?}"),
    }
}

fn error_text(args: &[&str]) -> String {
    parse(&strings(args)).unwrap_err().to_string()
}

/// The exit code and the text of a program that is done.
fn done(args: &[&str]) -> (u8, String) {
    let mut messages = Vec::new();
    let code = front(&strings(args), &mut messages).unwrap_err();
    (code, String::from_utf8(messages).unwrap())
}

/// Arguments and the keys with their texts that they set.
type Row = (
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);

/// Each option that sets keys, alone: its keys and texts. Source: RTKLIB-EX
/// source, read.
#[test]
fn each_option_sets_its_keys() {
    let rows: &[Row] = &[
        (&["-p", "3"], &[("pos1-posmode", "3")]),
        (&["-p", "kinematic"], &[("pos1-posmode", "kinematic")]),
        (&["-m", "12.5"], &[("pos1-elmask", "12.5")]),
        (&["-v", "0"], &[("pos2-arthres", "0")]),
        (&["-d", "1"], &[("out-timendec", "1")]),
        (&["-sys", "G"], &[("pos1-navsys", "1")]),
        (&["-sys", "G,R,E,J,C,I"], &[("pos1-navsys", "125")]),
        (&["-sys", "C,C"], &[("pos1-navsys", "32")]),
        (&["-f", "1"], &[("pos1-frequency", "1")]),
        (&["-f", "4"], &[("pos1-frequency", "4")]),
        (&["-b"], &[("pos1-soltype", "backward")]),
        (&["-c"], &[("pos1-soltype", "combined")]),
        (&["-i"], &[("pos2-armode", "instantaneous")]),
        (&["-h", "a"], &[("pos2-armode", "fix-and-hold")]),
        (&["-e"], &[("out-solformat", "xyz")]),
        (&["-a"], &[("out-solformat", "enu")]),
        (&["-n"], &[("out-solformat", "nmea")]),
        (&["-g"], &[("out-degform", "dms")]),
        (&["-t"], &[("out-timeform", "hms")]),
        (&["-u"], &[("out-timesys", "utc")]),
    ];
    for (args, changes) in rows {
        let found = config(args).changes;
        let found: Vec<_> = found
            .iter()
            .map(|(key, text)| (*key, text.as_str()))
            .collect();
        assert_eq!(found, *changes, "{args:?}");
    }
}

fn changes(args: &[&str]) -> Vec<(&'static str, String)> {
    config(args).changes
}

fn keys(rows: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    rows.iter()
        .map(|(key, text)| (*key, (*text).to_owned()))
        .collect()
}

/// `-r` and `-l` set the position of the rover and of the base, and `-bl` the
/// baseline. Source: RTKLIB-EX source, read.
#[test]
fn positions_set_rover_and_base() {
    for (option, kind) in [("-r", "xyz"), ("-l", "llh")] {
        let expected = keys(&[
            ("ant1-postype", kind),
            ("ant2-postype", kind),
            ("ant1-pos1", "-1.5"),
            ("ant2-pos1", "-1.5"),
            ("ant1-pos2", "2"),
            ("ant2-pos2", "2"),
            ("ant1-pos3", "3e3"),
            ("ant2-pos3", "3e3"),
        ]);
        assert_eq!(changes(&[option, "-1.5", "2", "3e3"]), expected);
    }
    let expected = keys(&[("pos2-baselen", "100"), ("pos2-basesig", "0.5")]);
    assert_eq!(changes(&["-bl", "100", "0.5"]), expected);
}

/// The level of `-y`. Source: RTKLIB-EX source, read.
#[test]
fn status_level_sets_its_word() {
    for (level, word) in [
        ("-1", "off"),
        ("0", "off"),
        ("1", "state"),
        ("2", "residual"),
        ("9", "residual"),
    ] {
        assert_eq!(changes(&["-y", level]), keys(&[("out-outstat", word)]));
    }
}

/// Fields that a time leaves out keep the start values, also those of an earlier
/// option; the end of a day is 23:59:59. Source: RTKLIB-EX source, read.
#[test]
fn span_and_step_are_read() {
    let at =
        |fields: [f64; 6]| Some(Time::from_calendar(CalendarFields::from_raw(fields)).unwrap());
    let config1 = config(&[
        "-ts", "2005/4/2", "0:10", "-te", "2005/5", "1", "-ti", "900",
    ]);
    assert_eq!(config1.start, at([2005.0, 4.0, 2.0, 0.0, 10.0, 0.0]));
    assert_eq!(config1.end, at([2005.0, 5.0, 31.0, 1.0, 59.0, 59.0]));
    assert_eq!(config1.interval, 900.0);
    let config2 = config(&["-ts", "2005", "1", "-te", "2005/3", "2:3:4.5"]);
    assert_eq!(config2.start, at([2005.0, 1.0, 1.0, 1.0, 0.0, 0.0]));
    assert_eq!(config2.end, at([2005.0, 3.0, 31.0, 2.0, 3.0, 4.5]));
    let again = config(&["-ts", "2005/4/2", "6", "-ts", "2006", "7"]);
    assert_eq!(again.start, at([2006.0, 4.0, 2.0, 7.0, 0.0, 0.0]));
    let same = config(&["-te", "2005/1/1", "0:0:0", "-ts", "2005/1/1", "0"]);
    assert_eq!(same.start, same.end);
    let none = config(&[]);
    assert_eq!((none.start, none.end, none.interval), (None, None, 0.0));
    assert_eq!(config(&["-ti", "0"]).interval, 0.0);
}

/// Known difference KD-RX1: RTKLIB-EX reads the leading numbers of these texts,
/// moves a date that does not exist, or ends with an error text and exit code 0.
#[test]
fn times_and_positions_that_c_would_take_are_errors() {
    for (date, time) in [
        ("2005-04-02", "0:10:00"),
        ("2005/13/1", "0"),
        ("2005/4/31", "0"),
        ("2005/2/29", "0"),
        ("2005/4/1.5", "0"),
        ("2005/4/2", "24:00"),
        ("2005/4/2", "0:60"),
        ("2005/4/2", "0:0:60"),
        ("2005/4/2", "-1"),
        ("2005/4/2", "noon"),
    ] {
        let expected = format!("value of -ts is not a time: {date} {time}");
        assert_eq!(error_text(&["-ts", date, time]), expected);
        assert_eq!(done(&["-ts", date, time]).0, 2);
    }
    let backward = ["-te", "2005/1/1", "0", "-ts", "2005/1/2", "0"];
    assert_eq!(
        error_text(&backward),
        "the time of -te is before the time of -ts"
    );
    for (args, text) in [
        (&["-ti", "-1"][..], "value of -ti is below 0: -1"),
        (&["-ti", "5m"], "value of -ti is not a number: 5m"),
        (&["-y", "1.5"], "value of -y is not a whole number: 1.5"),
        (&["-ts", "2005/1/1"], "option needs a value: -ts"),
        (&["-r", "1", "2"], "option needs a value: -r"),
        (&["-l", "1"], "option needs a value: -l"),
        (&["-bl", "1"], "option needs a value: -bl"),
    ] {
        assert_eq!(error_text(args), text);
    }
    for args in [
        &["-r", "1", "nan", "3"][..],
        &["-l", "1", "2", "3m"],
        &["-bl", "1", "inf"],
    ] {
        let found = error_text(args);
        let start = format!("value of {} is not usable: ", args[0]);
        assert!(found.starts_with(&start), "{found}");
    }
}

/// The set of `args`, where an option file of the name `n` holds the text `n` of
/// `files`.
fn set_of(args: &[&str], files: &[(&str, &str)]) -> OptionSet {
    let read = |path: &str| {
        let (_, text) = files.iter().find(|(name, _)| *name == path).unwrap();
        Ok(read_options(text.as_bytes()).unwrap().0)
    };
    config(args).option_set(read).unwrap()
}

fn value_of(set: &OptionSet, key: &str) -> String {
    set.get(key).unwrap().to_string()
}

/// Without `-k` only these keys differ from the default set. Source: RTKLIB-EX
/// source, read.
#[test]
fn start_values_are_those_of_c() {
    let set = set_of(&[], &[]);
    let defaults = OptionSet::default();
    let changed: Vec<_> = set
        .iter()
        .filter(|(key, value)| defaults.get(key) != Some(value))
        .map(|(key, value)| (key, value.to_string()))
        .collect();
    let expected = [
        ("pos2-gloarmode", "on"),
        ("out-timeform", "tow"),
        ("ant2-postype", "single"),
    ]
    .map(|(key, value)| (key, value.to_owned()));
    assert_eq!(changed, expected);
    // The default systems are already those of a run: GPS, GLONASS, Galileo and
    // BeiDou.
    assert_eq!(value_of(&set, "pos1-navsys"), "45");
}

/// A later option wins, and an option changes what a file says, also when `-k`
/// comes after it. Of two files the second counts. Source: RTKLIB-EX source, read.
#[test]
fn options_change_the_start_values_or_the_last_file() {
    assert_eq!(
        value_of(&set_of(&["-e", "-a"], &[]), "out-solformat"),
        "enu"
    );
    let both = set_of(&["-r", "1", "2", "3", "-l", "4", "5", "6"], &[]);
    for (key, value) in [("ant1-postype", "llh"), ("ant2-postype", "llh")] {
        assert_eq!(value_of(&both, key), value);
    }
    assert_eq!(value_of(&both, "ant1-pos1"), "4");
    assert_eq!(value_of(&both, "ant2-pos3"), "6");
    let files = [
        ("1", "pos1-elmask =33\npos1-posmode =static\n"),
        ("2", "pos1-elmask =22\n"),
    ];
    let set = set_of(&["-m", "11", "-k", "1"], &files);
    assert_eq!(value_of(&set, "pos1-elmask"), "11");
    assert_eq!(value_of(&set, "pos1-posmode"), "static");
    // A file replaces the start values too.
    assert_eq!(value_of(&set, "ant2-postype"), "llh");
    assert_eq!(value_of(&set, "out-timeform"), "hms");
    let set = set_of(&["-k", "1", "-k", "2"], &files);
    assert_eq!(value_of(&set, "pos1-elmask"), "22");
    assert_eq!(value_of(&set, "pos1-posmode"), "kinematic");
}

/// A set that names no system gets the four default systems. Source: RTKLIB-EX
/// source, read.
#[test]
fn no_system_in_a_file_gives_the_default_systems() {
    let files = [("1", "pos1-navsys =0\n"), ("2", "pos1-navsys =1\n")];
    assert_eq!(value_of(&set_of(&["-k", "1"], &files), "pos1-navsys"), "45");
    assert_eq!(value_of(&set_of(&["-k", "2"], &files), "pos1-navsys"), "1");
    let set = set_of(&["-k", "1", "-sys", "R"], &files);
    assert_eq!(value_of(&set, "pos1-navsys"), "4");
}

/// Each file is read, in order, and the first that fails ends the run.
#[test]
fn every_option_file_is_read() {
    let mut read_files = Vec::new();
    let result = config(&["-k", "1", "-k", "2", "-k", "3"]).option_set(|path| {
        read_files.push(path.to_owned());
        match path {
            "2" => Err(OptionError("no file".to_owned())),
            _ => Ok(OptionSet::default()),
        }
    });
    assert_eq!(result.unwrap_err().to_string(), "no file");
    assert_eq!(read_files, ["1", "2"]);
}

/// A status level above 0 with no output file is an error, also from an option
/// file.
#[test]
fn a_status_file_needs_an_output_file() {
    let files = [("1", "out-outstat =state\n")];
    for (args, wanted) in [
        (&["-y", "1"][..], true),
        (&["-y", "2"], true),
        (&["-k", "1"], true),
        (&["-y", "1", "-o", ""], true),
        (&["-y", "0"], false),
        (&["-k", "1", "-y", "0"], false),
        (&["-y", "1", "-o", "out"], false),
        (&[], false),
    ] {
        let result = config(args).check_status_output(&set_of(args, &files));
        let expected = match wanted {
            true => Err("a status file needs an output file (-o)"),
            false => Ok(()),
        };
        assert_eq!(result, expected, "{args:?}");
    }
}

/// The separator goes on as typed: RTKLIB-EX copies the argument.
#[test]
fn separator_is_kept_as_typed() {
    for text in [";", ", ", "\\t", "#", ""] {
        assert_eq!(config(&["-s", text]).separator.as_deref(), Some(text));
    }
    assert_eq!(config(&[]).separator, None);
}

/// Known difference KD-RX1: RTKLIB-EX takes a part of these texts, or nothing of
/// them, and goes on.
#[test]
fn values_that_c_would_cut_or_skip_are_errors() {
    for (option, text) in [
        ("-m", "15deg"),
        ("-m", "nan"),
        ("-m", "inf"),
        ("-v", " 3"),
        ("-d", "1.5"),
        ("-p", "10"),
        ("-p", "kine"),
        ("-p", ""),
    ] {
        let start = format!("value of {option} is not usable: {text} (option ");
        let found = error_text(&[option, text]);
        assert!(found.starts_with(&start), "{found}");
        assert_eq!(done(&[option, text]).0, 2);
    }
    for text in ["GR", "S", "g", "G,", "G,,R", ""] {
        assert_eq!(
            error_text(&["-sys", text]),
            format!("value of -sys is not a list of systems (G,R,E,J,C,I): {text}")
        );
    }
    for text in ["0", "5"] {
        let expected = format!("value of -f is out of range: {text}");
        assert_eq!(error_text(&["-f", text]), expected);
    }
    assert_eq!(
        error_text(&["-f", "l1"]),
        "value of -f is not a whole number: l1"
    );
    assert_eq!(error_text(&["-m"]), "option needs a value: -m");
}

/// The help is the same text for each way to ask for it, with exit code 0. `-h` with
/// more arguments is an option.
#[test]
fn help_and_version_are_done_with_exit_code_zero() {
    for args in [&["-?"][..], &["--help"], &["-h"], &["a.obs", "-?"]] {
        assert_eq!(done(args), (0, HELP_TEXT.to_owned()), "{args:?}");
    }
    let version = format!("rtklib2 {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(done(&["--version"]), (0, version));
    assert_eq!(config(&["-h", "a.obs"]).inputs, ["a.obs"]);
    assert_eq!(config(&["a.obs", "-h"]).inputs, ["a.obs"]);
}

/// Each option of the parser starts a line of the help; no other option does.
#[test]
fn help_names_each_option_of_the_parser() {
    let names = [
        "-?",
        "-k",
        "-o",
        "-ts",
        "-te",
        "-ti",
        "-p",
        "-m",
        "-sys",
        "-f",
        "-v",
        "-b",
        "-c",
        "-i",
        "-h",
        "-bl",
        "-e",
        "-a",
        "-n",
        "-g",
        "-t",
        "-u",
        "-d",
        "-s",
        "-r",
        "-l",
        "--rover",
        "--base",
        "-y",
        "--version",
    ];
    let listed: Vec<&str> = HELP_TEXT
        .lines()
        .filter_map(|line| line.strip_prefix("     -"))
        .map(|line| line.split(' ').next().unwrap_or_default())
        .collect();
    let expected: Vec<&str> = names.iter().map(|name| &name[1..]).collect();
    assert_eq!(listed, expected);
}

/// Every `-k` file is kept, the last `-o` counts, `-o ""` is standard output, and
/// there is no limit of the inputs (RTKLIB-EX keeps 16).
#[test]
fn file_names_are_kept() {
    let config1 = config(&[
        "a", "-k", "1.conf", "-o", "x", "b", "-k", "2.conf", "-o", "y",
    ]);
    assert_eq!(config1.option_files, ["1.conf", "2.conf"]);
    assert_eq!(config1.output.as_deref(), Some("y"));
    assert_eq!(config1.inputs, ["a", "b"]);
    assert_eq!(config(&["-o", "x", "-o", ""]).output, None);
    assert_eq!(config(&[]).output, None);
    let many: Vec<String> = (1..=17).map(|file| file.to_string()).collect();
    let names: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(config(&names).inputs, many);
}

/// Blanks stand between the names of `--rover` and `--base`; a list of blanks
/// only is empty, and the last list counts.
#[test]
fn station_lists_are_split_at_blanks() {
    let config1 = config(&["--rover", " 0759  3040 ", "--base", "a,b", "x"]);
    assert_eq!(config1.rovers, ["0759", "3040"]);
    assert_eq!(config1.bases, ["a,b"]);
    let config2 = config(&["--rover", "a b", "--rover", "  ", "--base", ""]);
    assert!(config2.rovers.is_empty() && config2.bases.is_empty());
}

/// An unknown option, an option with no value and an option that this program does
/// not have are errors with exit code 2; a command line with no input file is an
/// error with exit code 1.
#[test]
fn errors_name_the_option() {
    for (args, text) in [
        (&["-q"][..], "unknown option: -q"),
        (&["-", "a"], "unknown option: -"),
        (&["a", "-o"], "option needs a value: -o"),
        (&["-k"], "option needs a value: -k"),
        (&["-x", "3", "a"], "option not supported: -x"),
        (&["a", "--rover"], "option needs a value: --rover"),
        (&["a", "--base"], "option needs a value: --base"),
        (&["--rover", "r s r", "a"], "name given twice in --rover: r"),
        (&["--base", "b  b", "a"], "name given twice in --base: b"),
    ] {
        assert_eq!(error_text(args), text);
        assert_eq!(done(args), (2, format!("{text}\n")), "{args:?}");
    }
    let no_input = (1, "error : no input file\n".to_owned());
    assert_eq!(done(&[]), no_input);
    assert_eq!(done(&["-o", "out"]), no_input);
}

/// A `-te` date with no day ends on the last day of its month. The month lengths are
/// those of the calendar; the other fields are the ones of the texts.
#[test]
fn an_end_date_with_no_day_is_the_last_day_of_the_month() {
    for (date, expected) in [
        ("2005/4", [2005.0, 4.0, 30.0]),
        ("2005/2", [2005.0, 2.0, 28.0]),
        ("2008/2", [2008.0, 2.0, 29.0]),
        ("2005/1", [2005.0, 1.0, 31.0]),
        ("2005", [2005.0, 12.0, 31.0]),
    ] {
        let end = config(&["-te", date, "23"]).end.expect("an end");
        let fields = end.to_calendar().into_array();
        assert_eq!(fields[..3], expected, "{date}");
        assert_eq!(fields[3..], [23.0, 59.0, 59.0], "{date}");
    }
    assert!(error_text(&["-te", "2005/13", "0"]).contains("-te"));
}
