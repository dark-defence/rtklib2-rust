// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! Tests of the arguments of `rnx2rtkp`. Expected values: the source of RTKLIB-EX,
//! read, and the known differences of the module documentation of
//! `rnx2rtkp/mod.rs`.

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

/// Each option that sets keys, alone: its keys and texts. Source: RTKLIB-EX
/// source, read.
#[test]
fn each_option_sets_its_keys() {
    let rows: &[(&[&str], &[(&str, &str)])] = &[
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
        (&["--rover", "r", "a"], "option not supported: --rover"),
        (&["--base", "b", "a"], "option not supported: --base"),
    ] {
        assert_eq!(error_text(args), text);
        assert_eq!(done(args), (2, format!("{text}\n")), "{args:?}");
    }
    let no_input = (1, "error : no input file\n".to_owned());
    assert_eq!(done(&[]), no_input);
    assert_eq!(done(&["-o", "out"]), no_input);
}
