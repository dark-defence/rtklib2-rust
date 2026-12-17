//! Runs built `rtklib2 convbin` against stored C outputs. Run commands and stderr
//! facts: `testdata/reference/commands.txt`, "Public UBX log and convbin runs".
//! Help, errors and program text follow known differences KD-CB1, KD-CB2 and KD-CB3
//! of `../src/convbin/mod.rs`.

mod shared;

use std::path::Path;

use shared::{TempDir, program};

/// Runs the command in `folder`, with both output streams captured.
fn run_convbin(args: &[&str], folder: &Path) -> (Option<i32>, String, String) {
    let output = program()
        .arg("convbin")
        .args(args)
        .current_dir(folder)
        .output()
        .expect("run convbin");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("standard output text"),
        String::from_utf8(output.stderr).expect("standard error text"),
    )
}

/// Help exits 0 as C; version text and option errors follow the command rules.
#[test]
fn help_and_version() {
    let dir = TempDir::new("convbin_help");
    let folder = dir.file("");
    let (code, stdout, help) = run_convbin(&["--help"], &folder);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
    assert!(help.starts_with("\n Synopsis\n\n rtklib2 convbin [option ...] file\n"));
    assert!(help.ends_with('\n'));
    let words: Vec<_> = help.split_ascii_whitespace().collect();
    for name in [
        "-ts",
        "-te",
        "-ti",
        "-tt",
        "-span",
        "-r",
        "-ro",
        "-f",
        "-hc",
        "-hm",
        "-hn",
        "-ht",
        "-ho",
        "-hr",
        "-ha",
        "-hp",
        "-hd",
        "-v",
        "-od",
        "-os",
        "-oi",
        "-halfc",
        "-sortsats",
        "-mask",
        "-nomask",
        "-x",
        "-y",
        "--glofcn",
        "-d",
        "-c",
        "-o",
        "-n",
        "-g",
        "-h",
        "-q",
        "-l",
        "-b",
        "-i",
        "-s",
    ] {
        assert!(words.contains(&name), "help lacks {name}");
    }
    for name in ["-tr", "-ot", "-ol", "-trace", "rtcm"] {
        assert!(!help.contains(name), "help names {name}");
    }
    for args in [&["-h"][..], &["x.ubx", "-h"]] {
        assert_eq!(
            run_convbin(args, &folder),
            (Some(0), String::new(), help.clone()),
            "{args:?}"
        );
    }
    assert_eq!(
        run_convbin(&["--version"], &folder),
        (
            Some(0),
            String::new(),
            format!("rtklib2 {}\n", env!("CARGO_PKG_VERSION"))
        )
    );
    for (args, message) in [
        (&["-zz"][..], "unknown option: -zz\n"),
        (&["-r", "ubx", "-o"], "option needs a value: -o\n"),
    ] {
        assert_eq!(
            run_convbin(args, &folder),
            (Some(2), String::new(), message.to_owned()),
            "{args:?}"
        );
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

/// Option errors name the bad option or value and write no output file.
#[test]
fn option_errors_exit_2() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["-tr", "2009/12/18", "23:07:00"],
            "option not supported: -tr",
        ),
        (&["-ot"], "option not supported: -ot"),
        (&["-ol"], "option not supported: -ol"),
        (&["-trace", "2"], "option not supported: -trace"),
        (&["-r", "rtcm3"], "input format not supported: rtcm3"),
        (&["-v", "4.00"], "rinex version not supported: 4.00"),
        (&["-f", "0"], "value of -f is out of range: 0"),
        (&["-f", "x"], "value of -f is not a whole number: x"),
        (&["-ti", "x"], "value of -ti is not a number: x"),
        (
            &["-ts", "2008/xx/26", "06:00:00"],
            "value of -ts is not a time: 2008/xx/26 06:00:00",
        ),
        (&["-x", "Z99"], "satellite not valid: Z99"),
        (&["-y", "GPS"], "system not valid: GPS"),
        (
            &["-mask", "GL9Z"],
            "value of -mask: signal mask token 'GL9Z' is not valid",
        ),
        (
            &["-ro", "-EPHALL"],
            "receiver option '-EPHALL': not supported",
        ),
        (&["first.ubx"], "second input file: x.ubx"),
    ];
    for (index, (options, message)) in cases.iter().enumerate() {
        let dir = TempDir::new(&format!("convbin_option_error_{index}"));
        let mut args = vec!["-r", "ubx", "-o", "out.obs", "-n", "out.nav"];
        args.extend_from_slice(options);
        args.push("x.ubx");
        assert_eq!(
            run_convbin(&args, &dir.0),
            (Some(2), String::new(), format!("{message}\n")),
            "{options:?}"
        );
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "{options:?}");
    }
    let dir = TempDir::new("convbin_unsupported_extension");
    let input = dir.file("x.rtcm3");
    std::fs::write(&input, b"input stays").unwrap();
    assert_eq!(
        run_convbin(&["-o", "out.obs", "-n", "out.nav", "x.rtcm3"], &dir.0),
        (
            Some(2),
            String::new(),
            "input format not supported: rtcm3\n".to_owned()
        )
    );
    assert_eq!(std::fs::read(input).unwrap(), b"input stays");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}
