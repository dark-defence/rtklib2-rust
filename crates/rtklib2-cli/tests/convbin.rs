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
