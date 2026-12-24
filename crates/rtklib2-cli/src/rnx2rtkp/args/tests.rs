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

/// The help is the same text for each way to ask for it, with exit code 0. `-h` with
/// more arguments is an option.
#[test]
fn help_and_version_are_done_with_exit_code_zero() {
    for args in [&["-?"][..], &["--help"], &["-h"], &["a.obs", "-?"]] {
        assert_eq!(done(args), (0, HELP_TEXT.to_owned()), "{args:?}");
    }
    let version = format!("rtklib2 {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(done(&["--version"]), (0, version));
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
