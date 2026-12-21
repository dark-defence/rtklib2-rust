//! Runs built `rtklib2 convbin` against stored C outputs. Run commands and stderr
//! facts: `testdata/reference/commands.txt`, "Public UBX log and convbin runs".
//! Help, errors and program text follow known differences KD-CB1, KD-CB2 and KD-CB3
//! of `../src/convbin/mod.rs`.
//!
//! Name and message cases: same command file, "Runs of convbin for the command line
//! program: output names, keywords, wild-cards, messages".

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/convbin/mod.rs"]
mod convbin;
mod shared;

use std::path::{MAIN_SEPARATOR, MAIN_SEPARATOR_STR, Path, PathBuf};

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

/// Workspace root, the working folder of the stored public C runs.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Width of program text: 20 characters, as the header of the stored C files has
/// it.
const PROGRAM_WIDTH: usize = 20;

/// Checks program text and run-date form, then swaps only program text for C text.
fn as_c_program(text: &str) -> String {
    let port = format!(
        "{:<PROGRAM_WIDTH$}",
        concat!("rtklib2 ", env!("CARGO_PKG_VERSION"))
    );
    let c = format!("{:<PROGRAM_WIDTH$}", "CONVBIN EX 2.5.1");
    let mut found = 0;
    let swapped = text
        .split_inclusive('\n')
        .map(|line| {
            if !convbin::is_program_line(line) {
                return line.to_owned();
            }
            found += 1;
            assert_eq!(
                line.get(..PROGRAM_WIDTH),
                Some(port.as_str()),
                "program text"
            );
            let date =
                &line[convbin::RUN_DATE_START..convbin::RUN_DATE_START + convbin::RUN_DATE_WIDTH];
            let shape: String = date
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            assert_eq!(shape, "00000000 000000 UTC ", "run date form");
            let mut swapped = line.to_owned();
            swapped.replace_range(..PROGRAM_WIDTH, &c);
            swapped
        })
        .collect();
    assert_eq!(found, 1, "program line count");
    swapped
}

/// Compares a written file with stored C text. Only input COMMENT lines change
/// when a run uses temporary copies or split inputs (C runs of "Runs of convbin for
/// the command line program" in `testdata/reference/commands.txt`).
fn assert_file_equals_c(option: &str, path: &Path, reference: &str, inputs: &[&str]) {
    let mut stored = convbin::stored_text(reference);
    if option != "-s" && !inputs.is_empty() {
        stored = convbin::with_input_comments(&stored, inputs);
    }
    assert_text_equals_c(option, path, &stored, convbin::obs_file_difference);
}

/// Compares stored C text after only the header changes recorded for that C run.
fn assert_text_equals_c(
    option: &str,
    path: &Path,
    stored: &str,
    observation_difference: impl Fn(&str, &str) -> Option<(usize, &'static str)>,
) {
    let written = std::fs::read_to_string(path).expect("written file");
    let difference = if option == "-s" {
        convbin::log_difference(&written, stored).map(|line| (line, "log line differs"))
    } else {
        let written = as_c_program(&written);
        if option == "-o" {
            observation_difference(&written, stored)
        } else {
            convbin::nav_file_difference(&written, stored)
        }
    };
    assert_eq!(difference, None, "{}", path.display());
}

/// C header lines, two empty lines, final status, CR and LF.
fn expected_stderr(lines: &[String], status: &str) -> String {
    format!("{}\n\n\n{status}\r\n", lines.join("\n"))
}

/// Copies the public input into the test folder; naming tests write only there.
fn copy_public_input(dir: &TempDir, name: &str) -> Vec<u8> {
    let bytes = common::read_bytes("raw/ubx_20080526.ubx");
    let path = dir.file(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

/// Built-command framing path; whole C u1 is oracle for intact records. Header
/// COMMENT lists retain complete-frame selection, including fragment-only inputs.
/// Sources: "UBX file fragments and rejected frames" in `commands.txt`.
#[test]
fn ubx_file_fragments_and_rejected_frames_equal_c() {
    let original = common::read_bytes("raw/ubx_20080526.ubx");
    for case in convbin::ubx_framing_cases(&original) {
        let dir = TempDir::new(&format!("ubx-framing-{}", case.name));
        let names: Vec<_> = (0..case.pieces.len())
            .map(|i| format!("p{i}.ubx"))
            .collect();
        for (name, bytes) in names.iter().zip(&case.pieces) {
            std::fs::write(dir.file(name), bytes).unwrap();
        }
        let (exit, stdout, stderr) = run_convbin(
            &[
                "-r", "ubx", "-v", "3.04", "-od", "-os", "-oi", "-o", "x.obs", "-n", "x.nav", "-s",
                "x.sbs", "*.ubx",
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(0), "{} exit: {stderr}", case.name);
        assert!(stdout.is_empty(), "{} stdout", case.name);
        assert!(stderr.contains("O=242"), "{} status: {stderr}", case.name);
        let selected: Vec<_> = case.selected.iter().map(|&i| names[i].as_str()).collect();
        assert_file_equals_c("-o", &dir.file("x.obs"), "ubx_20080526_304.obs", &selected);
        assert_file_equals_c("-n", &dir.file("x.nav"), "ubx_20080526_304.nav", &selected);
        let obs = std::fs::read_to_string(dir.file("x.obs")).unwrap();
        assert_eq!(
            convbin::parse_obs_304(&obs).unwrap().epochs.len(),
            242,
            "{} parsed count",
            case.name
        );
        if case.intact {
            assert_file_equals_c("-s", &dir.file("x.sbs"), "ubx_20080526.sbs", &[]);
        }
        for (name, bytes) in names.iter().zip(&case.pieces) {
            assert_eq!(
                std::fs::read(dir.file(name)).unwrap(),
                *bytes,
                "{} input {name}",
                case.name
            );
        }
    }
}

/// u4 prefix excluded by -ts: whole observations, aligned C XYZ and nine navigation
/// records. Complete C oracle composition belongs to convbin::ubx_u4_split_files.
#[test]
fn ubx_window_split_equals_aligned_c() {
    let bytes = common::read_bytes("raw/ubx_20080526.ubx");
    let (obs, nav) = convbin::ubx_u4_split_files();
    let obs = convbin::with_input_comments(&obs, &["p1.ubx"]);
    let nav = convbin::with_input_comments(&nav, &["p1.ubx"]);
    for cut in [36961, 36965] {
        let dir = TempDir::new(&format!("ubx-window-{cut}"));
        let pieces = convbin::ubx_fragments(&bytes, &[cut]);
        for (i, piece) in pieces.iter().enumerate() {
            std::fs::write(dir.file(&format!("p{i}.ubx")), piece).unwrap();
        }
        let (exit, stdout, stderr) = run_convbin(
            &[
                "-r",
                "ubx",
                "-v",
                "3.03",
                "-ts",
                "2008/05/26",
                "06:00:00",
                "-span",
                "0.05",
                "-tt",
                "0.01",
                "-y",
                "S",
                "-o",
                "x.obs",
                "-n",
                "x.nav",
                "*.ubx",
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(0), "cut {cut}: {stderr}");
        assert!(stdout.is_empty());
        assert!(stderr.contains("O=180 N=9"), "cut {cut}: {stderr}");
        assert_text_equals_c("-o", &dir.file("x.obs"), &obs, convbin::obs_file_difference);
        assert_text_equals_c("-n", &dir.file("x.nav"), &nav, convbin::obs_file_difference);
        let written = std::fs::read_to_string(dir.file("x.obs")).unwrap();
        assert_eq!(
            rtklib2_formats::rinex::read_obs(written.as_bytes())
                .unwrap()
                .epochs
                .len(),
            180
        );
        for (i, piece) in pieces.iter().enumerate() {
            assert_eq!(
                std::fs::read(dir.file(&format!("p{i}.ubx"))).unwrap(),
                *piece
            );
        }
    }
}

/// Immediate entries in byte order, including folders.
fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// C runs dn1 to dn6: names, retained files, bytes and stderr. Empty station files
/// are removed by KD-CB6 of `../src/convbin/mod.rs`.
#[test]
fn default_names_equal_c() {
    let cases = [
        (
            "dn1",
            [
                "ubx_20080526.obs",
                "ubx_20080526.nav",
                "",
                "",
                "",
                "",
                "",
                "",
                "ubx_20080526.sbs",
            ],
            [
                "ubx_20080526.obs",
                "ubx_20080526.nav",
                "",
                "ubx_20080526.sbs",
            ],
        ),
        (
            "dn2",
            [
                "ubx_20080526.obs",
                "ubx_20080526.nav",
                "ubx_20080526.gnav",
                "ubx_20080526.hnav",
                "ubx_20080526.qnav",
                "ubx_20080526.lnav",
                "ubx_20080526.cnav",
                "ubx_20080526.inav",
                "ubx_20080526.sbs",
            ],
            [
                "ubx_20080526.obs",
                "ubx_20080526.nav",
                "ubx_20080526.hnav",
                "ubx_20080526.sbs",
            ],
        ),
        (
            "dn3",
            [
                "%r%n0.%yO",
                "%r%n0.%yP",
                "",
                "",
                "",
                "",
                "",
                "",
                "%r%n0_%y.sbs",
            ],
            ["ABCD1470.08O", "ABCD1470.08P", "", "ABCD1470_08.sbs"],
        ),
        (
            "dn4",
            [
                "%r%n0.%yO",
                "%r%n0.%yN",
                "%r%n0.%yG",
                "%r%n0.%yH",
                "%r%n0.%yQ",
                "%r%n0.%yL",
                "%r%n0.%yC",
                "%r%n0.%yI",
                "%r%n0_%y.sbs",
            ],
            [
                "ABCD1470.08O",
                "ABCD1470.08N",
                "ABCD1470.08H",
                "ABCD1470_08.sbs",
            ],
        ),
        (
            "dn5",
            [
                "UBX_20080506.obs",
                "UBX_20080506.nav",
                "",
                "",
                "",
                "",
                "",
                "",
                "UBX_20080506.sbs",
            ],
            [
                "UBX_20080506.obs",
                "UBX_20080506.nav",
                "",
                "UBX_20080506.sbs",
            ],
        ),
        (
            "dn6",
            ["x.obs", "y.nav", "", "", "", "", "", "", ""],
            ["x.obs", "y.nav", "", ""],
        ),
    ];
    let labels = [
        "->rinex obs : ",
        "->rinex nav : ",
        "->rinex gnav: ",
        "->rinex hnav: ",
        "->rinex qnav: ",
        "->rinex lnav: ",
        "->rinex cnav: ",
        "->rinex inav: ",
        "->sbas log  : ",
    ];
    for (name, header_names, kept_names) in cases {
        let dir = TempDir::new(&format!("convbin_{name}"));
        let input = ["testdata", "raw", "ubx_20080526.ubx"].join(MAIN_SEPARATOR_STR);
        let original = copy_public_input(&dir, &input);
        let pattern = ["testdata", "raw", "UBX_200805*6.UBX"].join(MAIN_SEPARATOR_STR);
        let argument = if name == "dn5" { &pattern } else { &input };
        let version_2 = matches!(name, "dn2" | "dn4");
        let version = if version_2 { "2.11" } else { "3.04" };
        let mut args = vec!["-v", version, "-od", "-os", "-oi", "-d", "out"];
        if name != "dn5" {
            args.extend(["-r", "ubx"]);
        }
        if matches!(name, "dn3" | "dn4") {
            args.extend(["-c", "ABCD"]);
        }
        let explicit_nav = format!("sub{MAIN_SEPARATOR}y.nav");
        if name == "dn6" {
            args.extend(["-o", "x.obs", "-n", &explicit_nav]);
        }
        args.push(argument);
        let mut lines = vec![format!("input file  : {argument} (u-blox UBX)")];
        for (label, file) in labels
            .iter()
            .zip(header_names)
            .filter(|(_, file)| !file.is_empty())
        {
            lines.push(format!("{label}out{MAIN_SEPARATOR}{file}"));
        }
        let status = match name {
            "dn2" | "dn4" => "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=18 H=4 S=482 ",
            "dn6" => "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ",
            _ => "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 S=482 ",
        };
        assert_eq!(
            run_convbin(&args, &dir.0),
            (Some(0), String::new(), expected_stderr(&lines, status)),
            "{name}"
        );
        let obs = if version_2 {
            "ubx_20080526_211.obs"
        } else {
            "ubx_20080526_304.obs"
        };
        let nav = if version_2 {
            "ubx_20080526_211.nav"
        } else {
            "ubx_20080526_304.nav"
        };
        let expected = [
            ("-o", obs),
            ("-n", nav),
            ("-h", "ubx_20080526_211.hnav"),
            ("-s", "ubx_20080526.sbs"),
        ];
        for (file, (option, reference)) in kept_names
            .iter()
            .zip(expected)
            .filter(|(file, _)| !file.is_empty())
        {
            assert_file_equals_c(
                option,
                &dir.file(&format!("out/{file}")),
                reference,
                &[&input],
            );
        }
        let mut kept: Vec<_> = kept_names
            .into_iter()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        kept.sort();
        assert_eq!(names_in(&dir.file("out")), kept, "{name}");
        assert!(
            std::fs::read(dir.file(&input)).unwrap() == original,
            "input unchanged: {name}"
        );
    }
}

/// C runs kw1 and kw2: start time wins; otherwise the first decoded time is used.
#[test]
fn keyword_names_equal_c() {
    for (name, limited) in [("kw1", true), ("kw2", false)] {
        let dir = TempDir::new(&format!("convbin_{name}"));
        let input = "testdata/raw/ubx_20080526.ubx";
        let original = copy_public_input(&dir, input);
        let mut args = vec!["-r", "ubx"];
        if limited {
            args.extend([
                "-v",
                "3.03",
                "-ts",
                "2008/05/26",
                "06:00:00",
                "-span",
                "0.05",
                "-tt",
                "0.01",
                "-y",
                "S",
                "-x",
                "S29",
                "-c",
                "XY",
            ]);
        } else {
            args.extend(["-v", "3.04", "-od", "-os", "-oi"]);
        }
        // Output option, stderr label, path pattern, resolved path and C file.
        let files: &[(&str, &str, &str, &str, &str)] = if limited {
            &[
                (
                    "-o",
                    "->rinex obs : ",
                    "out/%Y%m%d_%h%M%S_%r.obs",
                    "out/20080526_060000_XY.obs",
                    "ubx_20080526_u4.obs",
                ),
                (
                    "-n",
                    "->rinex nav : ",
                    "out/sub/%H%t_%W_%D_%n_%y.nav",
                    "out/sub/g00_1481_1_147_08.nav",
                    "ubx_20080526_u4.nav",
                ),
                (
                    "-s",
                    "->sbas log  : ",
                    "out/%r_log.sbs",
                    "out/XY_log.sbs",
                    "ubx_20080526_u7.sbs",
                ),
            ]
        } else {
            &[
                (
                    "-o",
                    "->rinex obs : ",
                    "out/sub/%Y%m%d_%h%M%S_%r.obs",
                    "out/sub/20080526_055924_0000.obs",
                    "ubx_20080526_304.obs",
                ),
                (
                    "-n",
                    "->rinex nav : ",
                    "out/sub/%n_%W_%D_%y.nav",
                    "out/sub/147_1481_1_08.nav",
                    "ubx_20080526_304.nav",
                ),
            ]
        };
        let mut lines = vec![format!("input file  : {input} (u-blox UBX)")];
        for (option, label, pattern, _, _) in files {
            args.extend([option, pattern]);
            lines.push(format!("{label}{pattern}"));
        }
        args.push(input);
        let status = if limited {
            "2008/05/26 06:00:00-05/26 06:02:59: O=180 N=18 S=180 "
        } else {
            "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 "
        };
        assert_eq!(
            run_convbin(&args, &dir.0),
            (Some(0), String::new(), expected_stderr(&lines, status)),
            "{name}"
        );
        for (option, _, _, path, reference) in files {
            assert_file_equals_c(option, &dir.file(path), reference, &[input]);
        }
        let mut root_names = if limited {
            vec!["20080526_060000_XY.obs", "XY_log.sbs", "sub"]
        } else {
            vec!["sub"]
        };
        root_names.sort();
        assert_eq!(names_in(&dir.file("out")), root_names);
        let mut sub_names = if limited {
            vec!["g00_1481_1_147_08.nav"]
        } else {
            vec!["20080526_055924_0000.obs", "147_1481_1_08.nav"]
        };
        sub_names.sort();
        assert_eq!(names_in(&dir.file("out/sub")), sub_names);
        assert!(
            std::fs::read(dir.file(input)).unwrap() == original,
            "input unchanged: {name}"
        );
    }
}

/// C run si1: suffix preserves the input; written files retain its given name.
#[test]
fn output_named_as_input_gets_suffix() {
    let dir = TempDir::new("convbin_si1");
    let original = copy_public_input(&dir, "log.ubx");
    let lines = [
        "input file  : log.ubx (u-blox UBX)",
        "->rinex obs : log.ubx",
        "->rinex nav : log.nav",
    ]
    .map(str::to_owned);
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ";
    assert_eq!(
        run_convbin(
            &[
                "-r", "ubx", "-v", "3.04", "-od", "-os", "-oi", "-o", "log.ubx", "-n", "log.nav",
                "log.ubx"
            ],
            &dir.0
        ),
        (Some(0), String::new(), expected_stderr(&lines, status))
    );
    assert_file_equals_c(
        "-o",
        &dir.file("log.ubx_"),
        "ubx_20080526_304.obs",
        &["log.ubx"],
    );
    assert_file_equals_c(
        "-n",
        &dir.file("log.nav"),
        "ubx_20080526_304.nav",
        &["log.ubx"],
    );
    assert_eq!(names_in(&dir.0), ["log.nav", "log.ubx", "log.ubx_"]);
    assert!(
        std::fs::read(dir.file("log.ubx")).unwrap() == original,
        "input unchanged"
    );
}

/// C run wc1: case folded matching, byte order, hidden names and folders skipped.
#[test]
fn wildcard_inputs_equal_c() {
    // Cut in NMEA text between frames, as recorded for the C run wc1.
    const SPLIT_AT: usize = 131_072;
    let dir = TempDir::new("convbin_wc1");
    let bytes = common::read_bytes("raw/ubx_20080526.ubx");
    std::fs::write(dir.file("P1.UBX"), &bytes[..SPLIT_AT]).unwrap();
    std::fs::write(dir.file("p2.ubx"), &bytes[SPLIT_AT..]).unwrap();
    std::fs::write(dir.file(".p0.ubx"), &bytes).unwrap();
    std::fs::write(dir.file("notes.txt"), &bytes).unwrap();
    std::fs::create_dir(dir.file("p3.ubx")).unwrap();
    let lines = [
        "input file  : *.Ubx (u-blox UBX)",
        "->rinex obs : x.obs",
        "->rinex nav : x.nav",
        "->sbas log  : x.sbs",
    ]
    .map(str::to_owned);
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 S=482 ";
    assert_eq!(
        run_convbin(
            &[
                "-r", "ubx", "-v", "3.04", "-od", "-os", "-oi", "-o", "x.obs", "-n", "x.nav", "-s",
                "x.sbs", "*.Ubx"
            ],
            &dir.0
        ),
        (Some(0), String::new(), expected_stderr(&lines, status))
    );
    for (option, name, reference) in [
        ("-o", "x.obs", "ubx_20080526_304.obs"),
        ("-n", "x.nav", "ubx_20080526_304.nav"),
        ("-s", "x.sbs", "ubx_20080526.sbs"),
    ] {
        assert_file_equals_c(option, &dir.file(name), reference, &["P1.UBX", "p2.ubx"]);
    }
    assert_eq!(
        names_in(&dir.0),
        [
            ".p0.ubx",
            "P1.UBX",
            "notes.txt",
            "p2.ubx",
            "p3.ubx",
            "x.nav",
            "x.obs",
            "x.sbs"
        ]
    );
    for (name, original) in [
        ("P1.UBX", &bytes[..SPLIT_AT]),
        ("p2.ubx", &bytes[SPLIT_AT..]),
        (".p0.ubx", bytes.as_slice()),
        ("notes.txt", bytes.as_slice()),
    ] {
        assert!(std::fs::read(dir.file(name)).unwrap() == original, "{name}");
    }
}

/// C run si2 status and file size; input preservation follows KD-CB6 of
/// `../src/convbin/mod.rs`. C removes the input instead of the empty output.
#[test]
fn empty_output_with_the_input_name_keeps_the_input() {
    let dir = TempDir::new("convbin_si2");
    let original = copy_public_input(&dir, "log.ubx");
    let lines = [
        "input file  : log.ubx (u-blox UBX)",
        "->rinex obs : x.obs",
        "->rinex qnav: log.ubx",
    ]
    .map(str::to_owned);
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 ";
    assert_eq!(
        run_convbin(
            &[
                "-r", "ubx", "-v", "2.11", "-o", "x.obs", "-q", "log.ubx", "log.ubx"
            ],
            &dir.0
        ),
        (Some(0), String::new(), expected_stderr(&lines, status))
    );
    // Observation size of the stored C run si2, including its header.
    const OBS_SIZE: u64 = 105_114;
    assert_eq!(
        std::fs::metadata(dir.file("x.obs")).unwrap().len(),
        OBS_SIZE
    );
    assert_eq!(names_in(&dir.0), ["log.ubx", "x.obs"]);
    assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
}

/// File safety property, KD-CB5 of `../src/convbin/mod.rs`: known aliases refuse
/// before reservation. Input bytes and folder entries stay unchanged.
#[test]
fn same_file_is_refused() {
    for (name, observation, navigation, message) in [
        (
            "input",
            "./log.ubx",
            "x.nav",
            "output names an input file: ./log.ubx",
        ),
        (
            "outputs",
            "x.obs",
            "./x.obs",
            "two outputs name one file: x.obs ./x.obs",
        ),
    ] {
        let dir = TempDir::new(&format!("convbin_alias_{name}"));
        let original = copy_public_input(&dir, "log.ubx");
        let lines = [
            "input file  : log.ubx (u-blox UBX)".to_owned(),
            format!("->rinex obs : {observation}"),
            format!("->rinex nav : {navigation}"),
        ];
        assert_eq!(
            run_convbin(
                &["-r", "ubx", "-o", observation, "-n", navigation, "log.ubx"],
                &dir.0
            ),
            (Some(1), String::new(), expected_stderr(&lines, message)),
            "{name}"
        );
        assert_eq!(names_in(&dir.0), ["log.ubx"], "{name}");
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
    }
}

/// Independent filesystem oracle, in a sibling namespace owned by this test.
/// Exclusive creation plus byte reads decides aliases without library path logic.
fn output_names_alias(dir: &TempDir, first: &str, second: &str) -> bool {
    use std::fs::OpenOptions;
    use std::io::{ErrorKind, Write};
    let first_path = dir.file("oracle").join(first);
    let second_path = dir.file("oracle").join(second);
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&first_path)
        .unwrap();
    file.write_all(b"first").unwrap();
    drop(file);
    let alias = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&second_path)
    {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            assert_eq!(std::fs::read(&second_path).unwrap(), b"first");
            true
        }
        Ok(mut file) => {
            file.write_all(b"second").unwrap();
            assert_eq!(std::fs::read(&first_path).unwrap(), b"first");
            assert_eq!(std::fs::read(&second_path).unwrap(), b"second");
            false
        }
        Err(error) => panic!("oracle open: {error}"),
    };
    eprintln!("output aliases {first:?} {second:?}: {alias}");
    alias
}

/// Both branches run conversion; a distinct namespace must keep valid C outputs.
fn check_output_pair(dir: &TempDir, observation: &str, navigation: &str, alias: bool) {
    let original = copy_public_input(dir, "log.ubx");
    let lines = [
        "input file  : log.ubx (u-blox UBX)".to_owned(),
        format!("->rinex obs : {observation}"),
        format!("->rinex nav : {navigation}"),
    ];
    let status = if alias {
        format!("two outputs name one file: {observation} {navigation}")
    } else {
        "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ".to_owned()
    };
    assert_eq!(
        run_convbin(
            &[
                "-r",
                "ubx",
                "-v",
                "3.04",
                "-od",
                "-os",
                "-oi",
                "-o",
                observation,
                "-n",
                navigation,
                "log.ubx"
            ],
            &dir.0
        ),
        (
            Some(if alias { 1 } else { 0 }),
            String::new(),
            expected_stderr(&lines, &status)
        )
    );
    if alias {
        assert!(!dir.file(observation).exists() && !dir.file(navigation).exists());
    } else {
        assert_file_equals_c(
            "-o",
            &dir.file(observation),
            "ubx_20080526_304.obs",
            &["log.ubx"],
        );
        assert_file_equals_c(
            "-n",
            &dir.file(navigation),
            "ubx_20080526_304.nav",
            &["log.ubx"],
        );
    }
    assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
}

/// Filesystem aliases refuse with complete rollback; distinct case/Unicode paths
/// succeed. Missing parents and missing/.. preserve actual open semantics.
#[test]
fn filesystem_output_aliases_are_refused() {
    for (name, first, second) in [
        ("case", "x.obs", "X.OBS"),
        ("unicode", "\u{e9}.obs", "e\u{301}.obs"),
        ("case_nested", "new/deep/x.obs", "NEW/deep/X.OBS"),
        ("unicode_nested", "new/\u{e9}.obs", "NEW/e\u{301}.obs"),
        ("case_up", "missing/../new/deep/x.obs", "NEW/deep/X.OBS"),
        (
            "unicode_up",
            "missing/../\u{e9}/deep/\u{e9}.obs",
            "e\u{301}/deep/e\u{301}.obs",
        ),
    ] {
        let dir = TempDir::new(&format!("convbin_filesystem_{name}"));
        let alias = output_names_alias(&dir, first, second);
        check_output_pair(&dir, first, second, alias);
        if alias {
            assert_eq!(names_in(&dir.0), ["log.ubx", "oracle"]);
        }
    }
}

/// A later alias preserves existing bytes and removes earlier reservations.
/// Known difference KD-CB5 of `../src/convbin/mod.rs`: rule of rtklib2.
#[test]
fn late_output_alias_preserves_existing_bytes() {
    for (name, first, second) in [
        ("case", "keep/new/x.gnav", "keep/NEW/X.GNAV"),
        ("unicode", "keep/new/\u{e9}.gnav", "keep/new/e\u{301}.gnav"),
    ] {
        let dir = TempDir::new(&format!("convbin_late_{name}"));
        let alias = output_names_alias(&dir, first, second);
        let original = copy_public_input(&dir, "log.ubx");
        std::fs::create_dir_all(dir.file("keep")).unwrap();
        std::fs::write(dir.file("keep/sentinel"), b"keep").unwrap();
        std::fs::write(dir.file("sentinel.obs"), b"sentinel").unwrap();
        let lines = [
            "input file  : log.ubx (u-blox UBX)".to_owned(),
            "->rinex obs : sentinel.obs".to_owned(),
            "->rinex nav : early.nav".to_owned(),
            format!("->rinex gnav: {first}"),
            format!("->rinex hnav: {second}"),
        ];
        let status = if alias {
            format!("two outputs name one file: {first} {second}")
        } else {
            "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=18 H=4 ".to_owned()
        };
        assert_eq!(
            run_convbin(
                &[
                    "-r",
                    "ubx",
                    "-v",
                    "2.11",
                    "-od",
                    "-os",
                    "-oi",
                    "-o",
                    "sentinel.obs",
                    "-n",
                    "early.nav",
                    "-g",
                    first,
                    "-h",
                    second,
                    "log.ubx"
                ],
                &dir.0
            ),
            (
                Some(if alias { 1 } else { 0 }),
                String::new(),
                expected_stderr(&lines, &status)
            )
        );
        if alias {
            assert_eq!(
                std::fs::read(dir.file("sentinel.obs")).unwrap(),
                b"sentinel"
            );
            assert!(!dir.file("early.nav").exists());
            assert_eq!(names_in(&dir.file("keep")), ["sentinel"]);
            assert_eq!(
                names_in(&dir.0),
                ["keep", "log.ubx", "oracle", "sentinel.obs"]
            );
        } else {
            assert_file_equals_c(
                "-o",
                &dir.file("sentinel.obs"),
                "ubx_20080526_211.obs",
                &["log.ubx"],
            );
            assert_file_equals_c(
                "-n",
                &dir.file("early.nav"),
                "ubx_20080526_211.nav",
                &["log.ubx"],
            );
            assert_file_equals_c(
                "-h",
                &dir.file(second),
                "ubx_20080526_211.hnav",
                &["log.ubx"],
            );
            assert!(!dir.file(first).exists());
        }
        assert_eq!(std::fs::read(dir.file("keep/sentinel")).unwrap(), b"keep");
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
    }
}

#[test]
fn distinct_output_controls_equal_c() {
    for (name, observation, navigation, existing) in [
        ("ascii", "x.obs", "y.nav", false),
        ("unicode", "\u{e9}.obs", "\u{e9}.nav", false),
        ("parents", "a/x.obs", "b/x.obs", false),
        ("existing", "x.obs", "y.nav", true),
    ] {
        let dir = TempDir::new(&format!("convbin_distinct_{name}"));
        assert!(!output_names_alias(&dir, observation, navigation));
        if existing {
            std::fs::write(dir.file(observation), b"sentinel").unwrap();
        }
        check_output_pair(&dir, observation, navigation, false);
    }
}

// Known difference KD-CB5 of `../src/convbin/mod.rs`: rule of rtklib2.
#[test]
fn preparation_open_failure_preserves_existing_output() {
    let dir = TempDir::new("convbin_prepare_open_error");
    let original = copy_public_input(&dir, "log.ubx");
    std::fs::write(dir.file("old.obs"), b"sentinel").unwrap();
    std::fs::write(dir.file("file"), b"blocker").unwrap();
    let lines = [
        "input file  : log.ubx (u-blox UBX)",
        "->rinex obs : old.obs",
        "->rinex nav : file/x.nav",
        "->rinex gnav: later/x.gnav",
    ]
    .map(str::to_owned);
    assert_eq!(
        run_convbin(
            &[
                "-r",
                "ubx",
                "-o",
                "old.obs",
                "-n",
                "file/x.nav",
                "-g",
                "later/x.gnav",
                "log.ubx"
            ],
            &dir.0
        ),
        (
            Some(1),
            String::new(),
            expected_stderr(&lines, "file open error: file/x.nav")
        )
    );
    assert_eq!(std::fs::read(dir.file("old.obs")).unwrap(), b"sentinel");
    assert_eq!(std::fs::read(dir.file("file")).unwrap(), b"blocker");
    assert_eq!(names_in(&dir.0), ["file", "log.ubx", "old.obs"]);
    assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
}

// Known difference KD-CB5 of `../src/convbin/mod.rs`: rule of rtklib2.
#[test]
fn final_open_failure_removes_later_reservations() {
    for existing in [false, true] {
        let dir = TempDir::new(&format!("convbin_final_open_error_{existing}"));
        let original = copy_public_input(&dir, "log.ubx");
        std::fs::create_dir(dir.file("blocked")).unwrap();
        std::fs::write(dir.file("blocked/sentinel"), b"keep").unwrap();
        if existing {
            std::fs::write(dir.file("ok.obs"), b"sentinel").unwrap();
        }
        let lines = [
            "input file  : log.ubx (u-blox UBX)",
            "->rinex obs : ok.obs",
            "->rinex nav : blocked",
            "->rinex gnav: later/x.gnav",
        ]
        .map(str::to_owned);
        assert_eq!(
            run_convbin(
                &[
                    "-r",
                    "ubx",
                    "-o",
                    "ok.obs",
                    "-n",
                    "blocked",
                    "-g",
                    "later/x.gnav",
                    "log.ubx"
                ],
                &dir.0
            ),
            (
                Some(1),
                String::new(),
                expected_stderr(&lines, "file open error: blocked")
            )
        );
        assert!(std::fs::read(dir.file("ok.obs")).unwrap().is_empty());
        assert_eq!(
            std::fs::read(dir.file("blocked/sentinel")).unwrap(),
            b"keep"
        );
        assert_eq!(names_in(&dir.0), ["blocked", "log.ubx", "ok.obs"]);
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
    }
}

#[cfg(unix)]
#[test]
fn linked_output_paths_follow_the_same_identity_rules() {
    use std::os::unix::fs::symlink;
    for (name, first, second) in [
        ("case", "link/x.obs", "target/X.OBS"),
        ("unicode", "link/\u{e9}.obs", "target/e\u{301}.obs"),
        ("distinct", "link/x.obs", "target/y.nav"),
    ] {
        let dir = TempDir::new(&format!("convbin_folder_link_{name}"));
        for prefix in ["", "oracle/"] {
            std::fs::create_dir_all(dir.file(&format!("{prefix}target"))).unwrap();
            symlink("target", dir.file(&format!("{prefix}link"))).unwrap();
        }
        std::fs::write(dir.file("target/sentinel"), b"keep").unwrap();
        let alias = output_names_alias(&dir, first, second);
        check_output_pair(&dir, first, second, alias);
        assert!(
            std::fs::symlink_metadata(dir.file("link"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(dir.file("target/sentinel")).unwrap(), b"keep");
        if alias {
            assert_eq!(names_in(&dir.file("target")), ["sentinel"]);
        }
    }
    for (name, observation, navigation, target) in [
        ("leaf", "obs-link", "y.nav", "target.obs"),
        (
            "later_leaf",
            "missing/early.obs",
            "nav-link",
            "missing/target.nav",
        ),
    ] {
        let dir = TempDir::new(&format!("convbin_leaf_link_{name}"));
        let link = if name == "leaf" {
            "obs-link"
        } else {
            "nav-link"
        };
        symlink(target, dir.file(link)).unwrap();
        check_output_pair(&dir, observation, navigation, false);
        assert!(
            std::fs::symlink_metadata(dir.file(link))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(dir.file(target).is_file());
    }
}

// The open of the link fails and makes no folder, as in RTKLIB-EX (source, read).
#[cfg(unix)]
#[test]
fn dangling_link_target_parents_are_not_created() {
    use std::os::unix::fs::symlink;
    for (name, target) in [
        ("deep", "missing/target.obs"),
        ("up", "missing/../target.obs"),
    ] {
        let dir = TempDir::new(&format!("convbin_dangling_{name}"));
        let original = copy_public_input(&dir, "log.ubx");
        symlink(target, dir.file("obs-link")).unwrap();
        let lines = [
            "input file  : log.ubx (u-blox UBX)",
            "->rinex obs : obs-link",
            "->rinex nav : later/y.nav",
        ]
        .map(str::to_owned);
        assert_eq!(
            run_convbin(
                &[
                    "-r",
                    "ubx",
                    "-o",
                    "obs-link",
                    "-n",
                    "later/y.nav",
                    "log.ubx"
                ],
                &dir.0
            ),
            (
                Some(1),
                String::new(),
                expected_stderr(&lines, "file open error: obs-link")
            )
        );
        assert!(!dir.file("missing").exists() && !dir.file("later").exists());
        assert!(!dir.file("target.obs").exists());
        assert!(
            std::fs::symlink_metadata(dir.file("obs-link"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
    }
}

// Known difference KD-CB5 of `../src/convbin/mod.rs`: rule of rtklib2.
#[cfg(unix)]
#[test]
fn link_loop_identity_failure_preserves_existing_bytes() {
    let dir = TempDir::new("convbin_link_loop");
    let original = copy_public_input(&dir, "log.ubx");
    std::fs::write(dir.file("old.obs"), b"sentinel").unwrap();
    std::os::unix::fs::symlink("loop", dir.file("loop")).unwrap();
    let (code, stdout, stderr) = run_convbin(
        &["-r", "ubx", "-o", "old.obs", "-n", "loop", "log.ubx"],
        &dir.0,
    );
    assert_eq!(code, Some(1));
    assert!(stdout.is_empty());
    assert!(stderr.contains("file identity error: loop:"));
    assert_eq!(std::fs::read(dir.file("old.obs")).unwrap(), b"sentinel");
    assert!(
        std::fs::symlink_metadata(dir.file("loop"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(names_in(&dir.0), ["log.ubx", "loop", "old.obs"]);
    assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
}

// Known difference KD-CB5 of `../src/convbin/mod.rs`: rule of rtklib2.
#[test]
fn existing_input_aliases_preserve_bytes() {
    for name in ["absolute", "link", "hard_link"] {
        if !cfg!(unix) && name != "absolute" {
            continue;
        }
        let dir = TempDir::new(&format!("convbin_input_{name}"));
        let original = copy_public_input(&dir, "log.ubx");
        let output = if name == "absolute" {
            dir.file("log.ubx").to_str().unwrap().to_owned()
        } else {
            "alias.ubx".to_owned()
        };
        #[cfg(unix)]
        match name {
            "link" => std::os::unix::fs::symlink("log.ubx", dir.file(&output)).unwrap(),
            "hard_link" => std::fs::hard_link(dir.file("log.ubx"), dir.file(&output)).unwrap(),
            _ => {}
        }
        let lines = [
            "input file  : log.ubx (u-blox UBX)".to_owned(),
            format!("->rinex obs : {output}"),
            "->rinex nav : y.nav".to_owned(),
        ];
        assert_eq!(
            run_convbin(
                &["-r", "ubx", "-o", &output, "-n", "y.nav", "log.ubx"],
                &dir.0
            ),
            (
                Some(1),
                String::new(),
                expected_stderr(&lines, &format!("output names an input file: {output}"))
            )
        );
        assert!(!dir.file("y.nav").exists());
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
        assert!(std::fs::read(dir.file(&output)).unwrap() == original);
    }
}

/// C runs er1 to er5: exact error bytes and no output files.
#[test]
fn errors_equal_c() {
    let cases: &[(&str, &[&str], &str)] = &[
        (
            "er1",
            &["-r", "ubx", "-o", "x.obs", "testdata/raw/ubx_%Y.ubx"],
            concat!(
                "input file  : testdata/raw/ubx_%Y.ubx (u-blox UBX)\n",
                "->rinex obs : x.obs\n\n",
                "no time for input file: testdata/raw/ubx_%Y.ubx\r\n"
            ),
        ),
        (
            "er2",
            &["-r", "ubx", "-o", "x.obs", "testdata/raw/none.ubx"],
            concat!(
                "input file  : testdata/raw/none.ubx (u-blox UBX)\n",
                "->rinex obs : x.obs\n\n",
                "no input file: testdata/raw/none.ubx\r\n"
            ),
        ),
        (
            "er3",
            &["-o", "x.obs", "testdata/raw/none.ubx"],
            "input format can not be recognized\n",
        ),
        ("er4", &[], "no input file\n"),
        (
            "er5",
            &["-r", "xyz", "-o", "x.obs", "testdata/raw/ubx_20080526.ubx"],
            "input format can not be recognized\n",
        ),
    ];
    for (name, args, stderr) in cases {
        let dir = TempDir::new(&format!("convbin_{name}"));
        assert_eq!(
            run_convbin(args, &dir.0),
            (Some(1), String::new(), (*stderr).to_owned()),
            "{name}"
        );
        assert!(names_in(&dir.0).is_empty(), "{name}");
    }
}

/// C run fo1: open failure after scanning. Earlier files stay empty here
/// (KD-CB5 of `../src/convbin/mod.rs`); C writes their headers.
#[test]
fn open_error_equals_c() {
    let dir = TempDir::new("convbin_fo1");
    let original = copy_public_input(&dir, "log.ubx");
    std::fs::write(dir.file("file"), []).unwrap();
    let lines = [
        "input file  : log.ubx (u-blox UBX)",
        "->rinex obs : ok.obs",
        "->rinex nav : file/x.nav",
    ]
    .map(str::to_owned);
    assert_eq!(
        run_convbin(
            &["-r", "ubx", "-o", "ok.obs", "-n", "file/x.nav", "log.ubx"],
            &dir.0
        ),
        (
            Some(1),
            String::new(),
            expected_stderr(&lines, "file open error: file/x.nav")
        )
    );
    assert!(std::fs::read(dir.file("ok.obs")).unwrap().is_empty());
    assert_eq!(names_in(&dir.0), ["file", "log.ubx", "ok.obs"]);
    assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
}

/// C runs ei1 and ei2: missing keyword time fails; empty plain outputs are removed.
#[test]
fn empty_input_equals_c() {
    for (name, observation, navigation, code, message) in [
        ("ei1", "%Y.obs", "", 1, "no time for output path: %Y.obs"),
        ("ei2", "x.obs", "x.nav", 0, ": "),
    ] {
        let dir = TempDir::new(&format!("convbin_{name}"));
        std::fs::write(dir.file("empty.ubx"), []).unwrap();
        let mut args = vec!["-r", "ubx", "-o", observation];
        let mut lines = vec![
            "input file  : empty.ubx (u-blox UBX)".to_owned(),
            format!("->rinex obs : {observation}"),
        ];
        if !navigation.is_empty() {
            args.extend(["-n", navigation]);
            lines.push(format!("->rinex nav : {navigation}"));
        }
        args.push("empty.ubx");
        assert_eq!(
            run_convbin(&args, &dir.0),
            (Some(code), String::new(), expected_stderr(&lines, message)),
            "{name}"
        );
        assert_eq!(names_in(&dir.0), ["empty.ubx"], "{name}");
        assert!(std::fs::read(dir.file("empty.ubx")).unwrap().is_empty());
    }
}

/// C runs tm1 and tm2: stored time-mark bytes and counts without a trailing blank.
#[test]
fn time_marks_equal_c() {
    for (name, limited, status) in [
        (
            "tm1",
            false,
            "2008/05/26 05:59:25-05/26 05:59:48: O=24 N=9 T=8",
        ),
        ("tm2", true, "2008/05/26 05:59:25-05/26 05:59:40: O=16 T=4"),
    ] {
        let dir = TempDir::new(&format!("convbin_{name}"));
        let original = common::read_bytes("raw/ubx_20080526_tm2.ubx");
        std::fs::write(dir.file("log.ubx"), &original).unwrap();
        let mut args = vec!["-r", "ubx", "-v", "3.04", "-o", "x.obs", "-n", "x.nav"];
        if limited {
            args.extend(["-te", "2008/05/26", "05:59:41"]);
        }
        args.push("log.ubx");
        let lines = [
            "input file  : log.ubx (u-blox UBX)",
            "->rinex obs : x.obs",
            "->rinex nav : x.nav",
        ]
        .map(str::to_owned);
        assert_eq!(
            run_convbin(&args, &dir.0),
            (Some(0), String::new(), expected_stderr(&lines, status)),
            "{name}"
        );
        if limited {
            assert!(!std::fs::read(dir.file("x.obs")).unwrap().is_empty());
            assert_eq!(names_in(&dir.0), ["log.ubx", "x.obs"]);
        } else {
            assert_file_equals_c(
                "-o",
                &dir.file("x.obs"),
                "ubx_20080526_tm2_304.obs",
                &["log.ubx"],
            );
            assert_eq!(names_in(&dir.0), ["log.ubx", "x.nav", "x.obs"]);
        }
        assert!(std::fs::read(dir.file("log.ubx")).unwrap() == original);
    }
}

/// C run u8 keeps an empty navigation output in a read-only folder. Its bytes and
/// status match C; the removal message follows KD-CB5 of `../src/convbin/mod.rs`.
/// If user can create a file there (root), check only exit code and status.
#[cfg(unix)]
#[test]
fn removal_failure_keeps_the_file() {
    use std::os::unix::fs::PermissionsExt;
    // POSIX folder modes: read and search for all; then write for the owner again.
    const READ_ONLY: u32 = 0o555;
    const WRITABLE: u32 = 0o755;
    struct RestoreFolder<'a>(&'a Path);
    impl Drop for RestoreFolder<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(WRITABLE));
        }
    }

    let dir = TempDir::new("convbin_remove_error");
    copy_public_input(&dir, "log.ubx");
    let folder = dir.file("h");
    std::fs::create_dir(&folder).unwrap();
    let navigation = folder.join("x.hnav");
    std::fs::write(&navigation, []).unwrap();
    let restore = RestoreFolder(&folder);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(READ_ONLY)).unwrap();
    let probe = folder.join("probe");
    let can_create = std::fs::write(&probe, []).is_ok();
    if can_create {
        std::fs::remove_file(probe).unwrap();
    }
    let path = navigation.to_str().unwrap();
    let result = run_convbin(
        &[
            "-r", "ubx", "-v", "3.04", "-od", "-os", "-oi", "-o", "x.obs", "-n", "x.nav", "-h",
            path, "log.ubx",
        ],
        &dir.0,
    );
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(WRITABLE)).unwrap();
    drop(restore);
    let lines = [
        "input file  : log.ubx (u-blox UBX)".to_owned(),
        "->rinex obs : x.obs".to_owned(),
        "->rinex nav : x.nav".to_owned(),
        format!("->rinex hnav: {path}"),
    ];
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ";
    let last = if can_create {
        status.to_owned()
    } else {
        assert_file_equals_c("-h", &navigation, "ubx_20080526_304.hnav", &["log.ubx"]);
        format!("file remove error: {path}\n{status}")
    };
    assert_eq!(
        result,
        (Some(0), String::new(), expected_stderr(&lines, &last))
    );
}

struct PublicRun {
    name: &'static str,
    options: &'static [&'static str],
    /// Output option, stderr label, file name and stored C file.
    /// Empty stored name checks presence only.
    files: &'static [(&'static str, &'static str, &'static str, &'static str)],
    status: &'static str,
}

/// Runs a stored public case with explicit output paths in a temporary folder.
fn assert_public_run(run: &PublicRun) {
    let dir = TempDir::new(&format!("convbin_{}", run.name));
    let mut args: Vec<String> = run.options.iter().map(|s| (*s).to_owned()).collect();
    let mut lines = vec!["input file  : testdata/raw/ubx_20080526.ubx (u-blox UBX)".to_owned()];
    for (option, label, name, _) in run.files {
        let output = dir.file(name).to_str().unwrap().to_owned();
        args.extend([(*option).to_owned(), output.clone()]);
        lines.push(format!("{label}{output}"));
    }
    args.push("testdata/raw/ubx_20080526.ubx".to_owned());
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    assert_eq!(
        run_convbin(&args, &workspace()),
        (Some(0), String::new(), expected_stderr(&lines, run.status)),
        "{}",
        run.name
    );
    for (option, _, name, reference) in run.files {
        if reference.is_empty() {
            assert!(dir.file(name).is_file(), "{}: {name}", run.name);
        } else {
            assert_file_equals_c(option, &dir.file(name), reference, &[]);
        }
    }
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), run.files.len());
}

/// C run sm1: enabling G and S, then removing S, matches the stored mask output.
#[test]
fn signal_mask_equals_c() {
    assert_public_run(&PublicRun {
        name: "sm1",
        options: &[
            "-r",
            "ubx",
            "-v",
            "3.04",
            "-od",
            "-os",
            "-oi",
            "-ts",
            "2008/05/26",
            "06:00:00",
            "-te",
            "2008/05/26",
            "06:00:10",
            "-mask",
            "GL1C,,SL1C",
            "-nomask",
            "SL1C",
        ],
        files: &[("-o", "->rinex obs : ", "x.obs", "ubx_20080526_m1.obs")],
        status: "2008/05/26 06:00:00-05/26 06:00:09: O=10 ",
    });
}

/// Run h1 of "Changed copy of the public UBX log with half-cycle flags and convbin
/// runs with -halfc" in `testdata/reference/commands.txt`: stored bytes and counts.
#[test]
fn half_cycle_option_equals_c() {
    assert_public_run(&PublicRun {
        name: "h1",
        options: &["-r", "ubx", "-v", "3.04", "-od", "-os", "-oi", "-halfc"],
        files: &[
            (
                "-o",
                "->rinex obs : ",
                "x.obs",
                "ubx_20080526_304_halfc.obs",
            ),
            ("-n", "->rinex nav : ", "x.nav", ""),
        ],
        status: "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ",
    });
}

/// C run ro1 adds an options COMMENT line to the u1 files. The refused ro2 option
/// follows KD-CS4 of `rtklib2_formats::convert::options`; no output may be opened.
#[test]
fn receiver_options_equal_c() {
    let dir = TempDir::new("convbin_ro1");
    let observation = dir.file("x.obs");
    let navigation = dir.file("x.nav");
    let obs = observation.to_str().unwrap();
    let nav = navigation.to_str().unwrap();
    let lines = [
        "input file  : testdata/raw/ubx_20080526.ubx (u-blox UBX)".to_owned(),
        format!("->rinex obs : {obs}"),
        format!("->rinex nav : {nav}"),
    ];
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ";
    assert_eq!(
        run_convbin(
            &[
                "-r",
                "ubx",
                "-ro",
                "-MULTICODE",
                "-v",
                "3.04",
                "-od",
                "-os",
                "-oi",
                "-o",
                obs,
                "-n",
                nav,
                "testdata/raw/ubx_20080526.ubx"
            ],
            &workspace()
        ),
        (Some(0), String::new(), expected_stderr(&lines, status))
    );
    for (option, path, reference) in [
        ("-o", &observation, "ubx_20080526_304.obs"),
        ("-n", &navigation, "ubx_20080526_304.nav"),
    ] {
        let stored = convbin::stored_text(reference);
        let format = stored
            .lines()
            .find(|line| line.starts_with("format: "))
            .unwrap();
        let with_options = stored.replacen(
            &format!("{format}\n"),
            &format!(
                "{format}\n{}\n",
                convbin::l80("options: -MULTICODE", "COMMENT")
            ),
            1,
        );
        assert_text_equals_c(option, path, &with_options, convbin::obs_file_difference);
    }
    assert_eq!(names_in(&dir.0), ["x.nav", "x.obs"]);

    let refused = TempDir::new("convbin_ro2");
    let original = copy_public_input(&refused, "log.ubx");
    assert_eq!(
        run_convbin(
            &[
                "-r", "ubx", "-ro", "-EPHALL", "-o", "x.obs", "-n", "x.nav", "log.ubx"
            ],
            &refused.0
        ),
        (
            Some(2),
            String::new(),
            "receiver option '-EPHALL': not supported\n".to_owned()
        )
    );
    assert_eq!(names_in(&refused.0), ["log.ubx"]);
    assert!(std::fs::read(refused.file("log.ubx")).unwrap() == original);
}

/// C run fq1: warnings precede file names; slot 1 gets channel 1, and -f 1 keeps
/// the u1 bytes except for that GLONASS header line.
#[test]
fn glonass_channels_equal_c() {
    let dir = TempDir::new("convbin_fq1");
    let observation = dir.file("x.obs");
    let navigation = dir.file("x.nav");
    let obs = observation.to_str().unwrap();
    let nav = navigation.to_str().unwrap();
    let lines = [
        "input file  : testdata/raw/ubx_20080526.ubx (u-blox UBX)".to_owned(),
        format!("->rinex obs : {obs}"),
        format!("->rinex nav : {nav}"),
    ];
    let status = "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ";
    let stderr = format!(
        "GLONASS R02 fcn invalid 'x'\nGLONASS R04 fcn 9 out of range [-7 to 6]\n{}",
        expected_stderr(&lines, status)
    );
    assert_eq!(
        run_convbin(
            &[
                "-r",
                "ubx",
                "-v",
                "3.04",
                "-od",
                "-os",
                "-oi",
                "-f",
                "1",
                "--glofcn",
                "1,x,,9",
                "-o",
                obs,
                "-n",
                nav,
                "testdata/raw/ubx_20080526.ubx"
            ],
            &workspace()
        ),
        (Some(0), String::new(), stderr)
    );
    let stored = convbin::stored_text("ubx_20080526_304.obs");
    let line = stored
        .lines()
        .find(|line| line.contains("GLONASS SLOT / FRQ #"))
        .unwrap();
    let with_channel =
        stored.replacen(line, &convbin::l80("  1 R01  1", "GLONASS SLOT / FRQ #"), 1);
    assert_text_equals_c(
        "-o",
        &observation,
        &with_channel,
        convbin::obs_file_difference,
    );
    assert_file_equals_c("-n", &navigation, "ubx_20080526_304.nav", &[]);
    assert_eq!(names_in(&dir.0), ["x.nav", "x.obs"]);
}

/// Public C files and final counts, by the stored commands and shared comparisons.
#[test]
fn public_runs_equal_c() {
    let runs = [
        PublicRun {
            name: "u1",
            options: &["-r", "ubx", "-v", "3.04", "-od", "-os", "-oi"],
            files: &[
                (
                    "-o",
                    "->rinex obs : ",
                    "ubx_20080526_304.obs",
                    "ubx_20080526_304.obs",
                ),
                (
                    "-n",
                    "->rinex nav : ",
                    "ubx_20080526_304.nav",
                    "ubx_20080526_304.nav",
                ),
            ],
            status: "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 ",
        },
        PublicRun {
            name: "u3",
            options: &[
                "-r",
                "ubx",
                "-v",
                "3.04",
                "-od",
                "-os",
                "-oi",
                "-ts",
                "2008/05/26",
                "05:59:30",
                "-te",
                "2008/05/26",
                "06:03:20",
                "-ti",
                "2",
                "-hc",
                "RTKLIB2_TEST",
                "-hm",
                "MARKER",
                "-hn",
                "0001",
                "-ht",
                "GEODETIC",
                "-ho",
                "OBSERVER/AGENCY",
                "-hr",
                "0001/RECEIVER/1.0",
                "-ha",
                "0001/ANTENNA",
                "-hp",
                "1000.0/2000.0/3000.0",
                "-hd",
                "0.1/0.2/0.3",
                "-x",
                "G05",
                "-sortsats",
            ],
            files: &[
                (
                    "-o",
                    "->rinex obs : ",
                    "ubx_20080526_u3.obs",
                    "ubx_20080526_u3.obs",
                ),
                (
                    "-n",
                    "->rinex nav : ",
                    "ubx_20080526_u3.nav",
                    "ubx_20080526_u3.nav",
                ),
            ],
            status: "2008/05/26 05:59:30-05/26 06:03:18: O=115 N=18 ",
        },
        PublicRun {
            name: "u4",
            options: &[
                "-r",
                "ubx",
                "-v",
                "3.03",
                "-ts",
                "2008/05/26",
                "06:00:00",
                "-span",
                "0.05",
                "-tt",
                "0.01",
                "-y",
                "S",
            ],
            files: &[
                (
                    "-o",
                    "->rinex obs : ",
                    "ubx_20080526_u4.obs",
                    "ubx_20080526_u4.obs",
                ),
                (
                    "-n",
                    "->rinex nav : ",
                    "ubx_20080526_u4.nav",
                    "ubx_20080526_u4.nav",
                ),
            ],
            status: "2008/05/26 06:00:00-05/26 06:02:59: O=180 N=18 ",
        },
        PublicRun {
            name: "u5",
            options: &["-r", "ubx", "-v", "3.04", "-od", "-os", "-oi"],
            files: &[
                ("-o", "->rinex obs : ", "u5.obs", "ubx_20080526_304.obs"),
                ("-n", "->rinex nav : ", "u5.nav", "ubx_20080526_304.nav"),
                (
                    "-s",
                    "->sbas log  : ",
                    "ubx_20080526.sbs",
                    "ubx_20080526.sbs",
                ),
            ],
            status: "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=22 S=482 ",
        },
        PublicRun {
            name: "u6",
            options: &["-r", "ubx", "-v", "2.11", "-od", "-os", "-oi"],
            files: &[
                ("-o", "->rinex obs : ", "u6.obs", "ubx_20080526_211.obs"),
                ("-n", "->rinex nav : ", "u6.nav", "ubx_20080526_211.nav"),
                (
                    "-h",
                    "->rinex hnav: ",
                    "ubx_20080526_211.hnav",
                    "ubx_20080526_211.hnav",
                ),
            ],
            status: "2008/05/26 05:59:25-05/26 06:03:26: O=242 N=18 H=4 ",
        },
        PublicRun {
            name: "u7",
            options: &[
                "-r",
                "ubx",
                "-v",
                "3.03",
                "-ts",
                "2008/05/26",
                "06:00:00",
                "-span",
                "0.05",
                "-tt",
                "0.01",
                "-y",
                "S",
                "-x",
                "S29",
            ],
            files: &[
                ("-o", "->rinex obs : ", "u7.obs", "ubx_20080526_u4.obs"),
                ("-n", "->rinex nav : ", "u7.nav", "ubx_20080526_u4.nav"),
                (
                    "-s",
                    "->sbas log  : ",
                    "ubx_20080526_u7.sbs",
                    "ubx_20080526_u7.sbs",
                ),
            ],
            status: "2008/05/26 06:00:00-05/26 06:02:59: O=180 N=18 S=180 ",
        },
    ];
    for run in runs {
        assert_public_run(&run);
    }
}

/// Help exits 0 as RTKLIB-EX does; the version text and the help text (program name
/// in the synopsis, no `-ot`, `-ol` or `-trace`) are known difference KD-CB2 and
/// the option errors are KD-CB1 of `../src/convbin/mod.rs`: rule of rtklib2.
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
    for name in ["-ot", "-ol", "-trace"] {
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
/// Exit code 2 for an option error is known difference KD-CB1 of
/// `../src/convbin/mod.rs`: rule of rtklib2.
#[test]
fn option_errors_exit_2() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["-tr", "2009/xx/18", "23:07:00"],
            "value of -tr is not a time: 2009/xx/18 23:07:00",
        ),
        (&["-ot"], "option not supported: -ot"),
        (&["-ol"], "option not supported: -ol"),
        (&["-trace", "2"], "option not supported: -trace"),
        (&["-r", "rtcm2"], "input format not supported: rtcm2"),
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
    let input = dir.file("x.rtcm2");
    std::fs::write(&input, b"input stays").unwrap();
    assert_eq!(
        run_convbin(&["-o", "out.obs", "-n", "out.nav", "x.rtcm2"], &dir.0),
        (
            Some(2),
            String::new(),
            "input format not supported: rtcm2\n".to_owned()
        )
    );
    assert_eq!(std::fs::read(input).unwrap(), b"input stays");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn rtcm_time_sources_equal_c() {
    use rtklib2_core::time::Time;
    use rtklib2_formats::timetag::{TagHeader, encode_header};
    use std::fs::{File, FileTimes};
    use std::time::{Duration, UNIX_EPOCH};
    let original = common::read_bytes("rtcm/testglo_head_no1020.rtcm3");
    for row in convbin::rtcm_case_rows("rtcm3_file_time_cases.tsv") {
        let name = row["case"].as_str();
        let dir = TempDir::new(&format!("rtcm-time-{name}"));
        let wildcard = name.starts_with("first_match_");
        let names = if wildcard {
            vec!["part_a.rtcm3", "part_b.rtcm3"]
        } else {
            vec!["time.rtcm3"]
        };
        let bytes = if name == "te_over_tag" {
            common::read_rtcm3_frames(&original, 4096)
                .0
                .iter()
                .filter(|frame| matches!(frame.number(), 1004 | 1012))
                .flat_map(|frame| frame.to_bytes())
                .collect()
        } else {
            original.clone()
        };
        for (index, input) in names.iter().enumerate() {
            std::fs::write(dir.file(input), &bytes).unwrap();
            let modified = if index == 0 {
                convbin::rtcm_case_time(&row["mtime_utc"])
            } else {
                convbin::rtcm_case_time("2020/01/01 00:00:00")
            };
            File::options()
                .write(true)
                .open(dir.file(input))
                .unwrap()
                .set_times(FileTimes::new().set_modified(
                    UNIX_EPOCH + Duration::new(modified.secs().try_into().unwrap(), 987_654_321),
                ))
                .unwrap();
            if name == "mtime_only" {
                continue;
            }
            let tag_path = dir.file(&format!("{input}.tag"));
            if name == "tag_unreadable_directory" {
                std::fs::create_dir(tag_path).unwrap();
                continue;
            }
            let whole: i64 = if index == 1 {
                1_546_732_799
            } else {
                row["tag_whole_s"].parse().unwrap_or(1_357_430_399)
            };
            let fraction = match name {
                "tag_fraction_week" => 1.25,
                "tag_fraction_nan" => f64::NAN,
                _ => 0.75,
            };
            let mut tag = encode_header(&TagHeader::new(
                "EX".into(),
                0,
                Time::from_parts(whole, 0.0).unwrap(),
            ))
            .to_vec();
            tag[68..].copy_from_slice(&fraction.to_le_bytes());
            if name == "tag_prefix7" {
                tag[7..14].copy_from_slice(b"changed");
            }
            if name == "tag_bad_prefix" {
                tag[..7].copy_from_slice(b"BADTAG!");
            }
            if matches!(name, "tag_short67" | "tag_minimum68") {
                tag.truncate(row["tag_bytes"].parse().unwrap());
            }
            std::fs::write(tag_path, tag).unwrap();
        }
        let mut args = vec![
            "-r",
            "rtcm3",
            "-v",
            "3.04",
            "-od",
            "-os",
            "-oi",
            "-o",
            "time_%Y%m%d_%h%M%S.obs",
        ];
        if row["options"] != "-" {
            args.extend(row["options"].split(';'));
        }
        args.push(if wildcard { "part_*.rtcm3" } else { names[0] });
        let (exit, stdout, stderr) = run_convbin(&args, &dir.0);
        assert_eq!(exit, Some(row["exit"].parse().unwrap()), "{name}: {stderr}");
        assert!(stdout.is_empty());
        let output = dir.file(&row["output_name"]);
        assert!(output.is_file(), "{name}: C keyword basename");
        let written = std::fs::read_to_string(output).unwrap();
        assert_eq!(
            convbin::observation_body(&written).unwrap(),
            convbin::rtcm_case_body(&row["body_sha256"]),
            "{name}: exact C body"
        );
        assert!(
            stderr.contains(&row["status"].replace(',', " ")),
            "{name}: C status"
        );
        if name == "first_match_explicit_a" {
            let fallback = TempDir::new("rtcm-time-first-match-fallback");
            let mut no_reference = args.clone();
            let at = no_reference
                .iter()
                .position(|value| *value == "-tr")
                .unwrap();
            no_reference.drain(at..at + 3);
            no_reference.splice(0..0, ["-d", fallback.0.to_str().unwrap()]);
            let (exit, stdout, stderr) = run_convbin(&no_reference, &dir.0);
            assert_eq!(exit, Some(0), "first byte-sorted fallback: {stderr}");
            assert!(stdout.is_empty());
            let names: Vec<_> = std::fs::read_dir(&fallback.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            assert_eq!(names, [row["output_name"].as_str()], "C fallback basename");
            let written = std::fs::read_to_string(fallback.file(&row["output_name"])).unwrap();
            assert_eq!(
                convbin::observation_body(&written).unwrap(),
                convbin::rtcm_case_body(&row["body_sha256"])
            );
        }
    }
}

#[test]
fn public_rtcm_formats_equal_c() {
    for (name, version, date, clock) in [
        ("testglo", "3.04", "2009/12/18", "23:07:00"),
        ("testglo", "2.11", "2009/12/18", "23:07:00"),
        ("GMSD7_20121014", "3.04", "2012/10/13", "23:59:44"),
        ("GMSD7_20121014", "2.11", "2012/10/13", "23:59:44"),
        ("GMSD7_20121014_bdt", "3.04", "2012/10/13", "23:59:44"),
    ] {
        for explicit in [false, true] {
            let dir = TempDir::new(&format!("rtcm-public-{name}-{version}-{explicit}"));
            let input = format!("{name}.rtcm3");
            std::fs::write(
                dir.file(&input),
                common::read_bytes(&format!("rtcm/{input}")),
            )
            .unwrap();
            let mut args = vec![
                "-tr",
                date,
                clock,
                "-v",
                version,
                "-od",
                "-os",
                "-oi",
                "-o",
                "output.obs",
                "-n",
                "output.nav",
            ];
            if explicit {
                args.extend(["-r", "rtcm3"]);
            }
            if version == "2.11" {
                args.extend(["-g", "output.gnav"]);
            }
            args.push(&input);
            let (exit, stdout, stderr) = run_convbin(&args, &dir.0);
            assert_eq!(exit, Some(0), "{name} {version}: {stderr}");
            assert!(stdout.is_empty());
            let suffix = version.replace('.', "");
            let stored = convbin::with_input_comments(
                &convbin::stored_text(&format!("{name}_{suffix}.obs")),
                &[&input],
            );
            assert_text_equals_c("-o", &dir.file("output.obs"), &stored, |written, stored| {
                convbin::public_rtcm_obs_file_difference(name, written, stored)
            });
            assert_file_equals_c(
                "-n",
                &dir.file("output.nav"),
                &format!("{name}_{suffix}.nav"),
                &[&input],
            );
            if version == "2.11" {
                assert_file_equals_c(
                    "-g",
                    &dir.file("output.gnav"),
                    &format!("{name}_{suffix}.gnav"),
                    &[&input],
                );
            }
        }
    }
}

// Known difference KD-CB7 of `../src/convbin/mod.rs`: an input with no usable time
// is an error with exit code 1, and a zero tag time falls through to the file
// time. This is the rule of rtklib2; RTKLIB-EX accepts a zero tag time. The output
// and the input stay as they were.
#[test]
fn rtcm_time_failure_keeps_files() {
    use rtklib2_core::time::Time;
    use rtklib2_formats::timetag::{TagHeader, encode_header};
    use std::fs::{File, FileTimes};
    use std::time::{Duration, UNIX_EPOCH};
    let dir = TempDir::new("rtcm-no-time");
    let original = common::read_bytes("rtcm/testglo_head_no1020.rtcm3");
    let input = dir.file("input.rtcm3");
    std::fs::write(&input, &original).unwrap();
    std::fs::write(dir.file("output.obs"), b"sentinel").unwrap();
    let zero = Time::from_parts(0, 0.0).unwrap();
    std::fs::write(
        dir.file("input.rtcm3.tag"),
        encode_header(&TagHeader::new("test".into(), 0, zero)),
    )
    .unwrap();
    let file = File::options().write(true).open(&input).unwrap();
    file.set_times(FileTimes::new().set_modified(UNIX_EPOCH))
        .unwrap();
    let (exit, _, stderr) =
        run_convbin(&["-r", "rtcm3", "-o", "output.obs", "input.rtcm3"], &dir.0);
    assert_eq!(exit, Some(1));
    assert!(
        stderr.ends_with("no time for RTCM 3 data: give -tr\r\n"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(dir.file("output.obs")).unwrap(), b"sentinel");
    assert_eq!(std::fs::read(&input).unwrap(), original);
    let (exit, _, stderr) = run_convbin(
        &[
            "-r",
            "rtcm3",
            "-tr",
            "2009/12/18",
            "23:07:00",
            "-o",
            "output.obs",
            "input%Y.rtcm3",
        ],
        &dir.0,
    );
    assert_eq!(exit, Some(1));
    assert!(stderr.contains("no time for input file: input%Y.rtcm3"));
    assert_eq!(std::fs::read(dir.file("output.obs")).unwrap(), b"sentinel");
    let mtime = convbin::rtcm_case_time("2016/12/31 23:59:50");
    file.set_times(
        FileTimes::new()
            .set_modified(UNIX_EPOCH + Duration::from_secs(mtime.secs().try_into().unwrap())),
    )
    .unwrap();
    let (exit, _, stderr) = run_convbin(
        &[
            "-r",
            "rtcm3",
            "-od",
            "-os",
            "-oi",
            "-o",
            "output.obs",
            "input.rtcm3",
        ],
        &dir.0,
    );
    assert_eq!(exit, Some(0), "zero tag fallback policy: {stderr}");
    let row = convbin::rtcm_case_rows("rtcm3_file_time_cases.tsv")
        .into_iter()
        .find(|row| row["case"] == "mtime_only")
        .unwrap();
    let written = std::fs::read_to_string(dir.file("output.obs")).unwrap();
    assert_eq!(
        convbin::observation_body(&written).unwrap(),
        convbin::rtcm_case_body(&row["body_sha256"])
    );
}

#[test]
fn rtcm_station_options_and_events_equal_c() {
    let blocks = convbin::stored_text("station_handover_header_cases.txt");
    for block in blocks.split("case ").skip(1) {
        let (name, rest) = block.split_once('\n').unwrap();
        let expected = rest.strip_suffix("end\n").unwrap();
        let fixture = match name {
            "zero_position_hp" => "equipment_zero",
            "bias_only" => "bias",
            _ => "equipment",
        };
        let dir = TempDir::new(&format!("rtcm-station-{name}"));
        std::fs::write(
            dir.file("header.rtcm3"),
            convbin::rtcm_station_case(fixture),
        )
        .unwrap();
        let mut args = vec![
            "-r",
            "rtcm3",
            "-tr",
            "2009/12/18",
            "23:07:00",
            "-od",
            "-os",
            "-oi",
            "-o",
            "output.obs",
        ];
        args.extend(match name {
            "all_empty" | "station_height" | "bias_only" => vec![],
            "marker_name" => vec!["-hm", "CUSTOM"],
            "marker_number" => vec!["-hn", "NUMBER"],
            "marker_type" => vec!["-ht", "GEODETIC"],
            "observer" => vec!["-ho", "OBSERVER"],
            "observer_agency" => vec!["-ho", "OBSERVER/AGENCY"],
            "receiver_serial" => vec!["-hr", "SERIAL"],
            "receiver_all" => vec!["-hr", "SERIAL/TYPE/VERSION"],
            "antenna_serial" => vec!["-ha", "SERIAL"],
            "antenna_third" => vec!["-ha", "SERIAL/TYPE/7"],
            "antenna_repeat" => vec!["-ha", "SERIAL/TYPE/7", "-ha", "REPLACED"],
            "station_over_hp" | "zero_position_hp" => vec!["-hp", "1/2/3"],
            "option_delta" => vec!["-hd", "1/2/3"],
            _ => panic!("unknown stored station option case"),
        });
        args.push("header.rtcm3");
        let (exit, _, stderr) = run_convbin(&args, &dir.0);
        assert_eq!(exit, Some(0), "{name}: {stderr}");
        let written = as_c_program(&std::fs::read_to_string(dir.file("output.obs")).unwrap());
        assert_eq!(
            convbin::rtcm_station_extract(&written),
            expected,
            "{name}: exact C fields/events"
        );
    }
}

#[test]
fn rtcm_input_call_names_and_masks_equal_c() {
    for row in convbin::rtcm_case_rows("rtcm3_input_call_cases.tsv") {
        if row["kind"] != "rule" {
            continue;
        }
        let name = row["case"].as_str();
        let dir = TempDir::new(&format!("rtcm-call-{name}"));
        for (input, bytes) in convbin::rtcm_input_call_inputs(name) {
            std::fs::write(dir.file(&input), bytes).unwrap();
        }
        let output = if row["present"] == "0" {
            "call.obs"
        } else {
            "call_%Y%m%d_%h%M%S.obs"
        };
        let (exit, _, stderr) = run_convbin(
            &[
                "-r",
                "rtcm3",
                "-tr",
                "2009/12/18",
                "23:06:30",
                "-od",
                "-os",
                "-oi",
                "-o",
                output,
                "part_*.rtcm3",
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(row["exit"].parse().unwrap()), "{name}: {stderr}");
        if row["present"] == "0" {
            assert!(!dir.file("call.obs").exists(), "C absent output");
            continue;
        }
        let written = std::fs::read_to_string(dir.file(&row["output_name"])).unwrap();
        assert_eq!(
            convbin::observation_body(&written).unwrap(),
            convbin::rtcm_case_body(&row["body_sha256"]),
            "{name}: C body"
        );
        let selected: Vec<_> = written
            .lines()
            .filter_map(|line| {
                line.get(..60)?
                    .trim_end()
                    .strip_prefix("log: ")
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            selected.join(","),
            row["replay_open"],
            "{name}: C file mask comments"
        );
    }
}

#[test]
fn ubx_ignores_rtcm_reference_time() {
    let dir = TempDir::new("ubx-rtcm-reference");
    copy_public_input(&dir, "input.ubx");
    std::fs::create_dir(dir.file("input.ubx.tag")).unwrap();
    let (exit, _, stderr) = run_convbin(
        &[
            "-r",
            "ubx",
            "-tr",
            "2019/01/05",
            "23:59:59",
            "-od",
            "-os",
            "-oi",
            "-o",
            "output.obs",
            "input.ubx",
        ],
        &dir.0,
    );
    assert_eq!(exit, Some(0), "{stderr}");
    assert_file_equals_c(
        "-o",
        &dir.file("output.obs"),
        "ubx_20080526_304.obs",
        &["input.ubx"],
    );
}

/// Built-command receiver options, using C runs o1 to o6 of section 23 in
/// `commands.txt`. Full navigation or observation text remains the oracle.
#[test]
fn rtcm_receiver_options_equal_c() {
    let dir = TempDir::new("rtcm-receiver-options");
    let all = TempDir::new("rtcm-receiver-all");
    let input = "testglo.rtcm3";
    std::fs::write(dir.file(input), common::read_bytes("rtcm/testglo.rtcm3")).unwrap();
    let (exit, _, stderr) = run_convbin(
        &[
            "-r",
            "rtcm3",
            "-tr",
            "2009/12/18",
            "23:07:00",
            "-v",
            "2.11",
            "-d",
            all.0.to_str().unwrap(),
            "-od",
            "-os",
            "-oi",
            "-ro",
            "-EPHALL",
            "-n",
            "all.nav",
            "-g",
            "all.gnav",
            input,
        ],
        &dir.0,
    );
    assert_eq!(exit, Some(0), "{stderr}");
    assert_eq!(names_in(&all.0), ["all.gnav", "all.nav"]);
    for (option, name) in [("-n", "nav"), ("-g", "gnav")] {
        assert_file_equals_c(
            option,
            &all.file(&format!("all.{name}")),
            &format!("testglo_211_ephall.{name}"),
            &[input],
        );
    }
    let input = "GMSD7_20121014_bdt.rtcm3";
    std::fs::write(
        dir.file(input),
        common::read_bytes(&format!("rtcm/{input}")),
    )
    .unwrap();
    for (version, receiver, stored) in [
        (
            "2.11",
            "-GL2X -RL1P",
            "GMSD7_20121014_bdt_head_codes_211.obs",
        ),
        ("3.04", "-INVPRR", "GMSD7_20121014_bdt_head_invprr_304.obs"),
    ] {
        let output = TempDir::new("rtcm-receiver-option");
        let (exit, _, stderr) = run_convbin(
            &[
                "-r",
                "rtcm3",
                "-tr",
                "2012/10/13",
                "23:59:44",
                "-te",
                "2012/10/13",
                "23:59:53",
                "-v",
                version,
                "-d",
                output.0.to_str().unwrap(),
                "-od",
                "-os",
                "-oi",
                "-ro",
                receiver,
                "-o",
                "option.obs",
                input,
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(0), "{receiver}: {stderr}");
        assert_eq!(names_in(&output.0), ["option.obs"]);
        assert_file_equals_c("-o", &output.file("option.obs"), stored, &[input]);
    }
}

/// The stored C lists of runs o2 and o3 retain satellite, time of clock, IODnav
/// and data source. Parse the real command's navigation with the shared owner.
#[test]
fn rtcm_galileo_options_equal_c_lists() {
    let dir = TempDir::new("rtcm-galileo-options");
    std::fs::write(
        dir.file("input.rtcm3"),
        common::read_bytes("reference/rnx2rtcm_eph.rtcm3"),
    )
    .unwrap();
    for (receiver, list) in [
        ("-EPHALL -GALINAV", "rnx2rtcm_eph_inav_e.txt"),
        ("-GALFNAV", "rnx2rtcm_eph_fnav_e.txt"),
    ] {
        let output = TempDir::new("rtcm-galileo-output");
        let (exit, _, stderr) = run_convbin(
            &[
                "-r",
                "rtcm3",
                "-tr",
                "2026/10/27",
                "00:00:00",
                "-v",
                "3.04",
                "-d",
                output.0.to_str().unwrap(),
                "-ro",
                receiver,
                "-n",
                "output.nav",
                "input.rtcm3",
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(0), "{receiver}: {stderr}");
        assert_eq!(names_in(&output.0), ["output.nav"]);
        let written = std::fs::read_to_string(output.file("output.nav")).unwrap();
        let records = convbin::parse_nav_304(&written).unwrap().galileo;
        let stored = convbin::stored_text(list);
        let expected: Vec<_> = stored.lines().collect();
        assert_eq!(records.len(), expected.len(), "C Galileo list count");
        for (record, line) in records.iter().zip(expected) {
            assert_eq!(line.len(), 61, "C list width");
            assert_eq!(format!("E{:02}", record.prn), &line[..3]);
            let toc: Vec<f64> = line[4..23]
                .split_whitespace()
                .map(|field| field.parse().unwrap())
                .collect();
            assert_eq!(record.toc.as_slice(), toc);
            for (index, field) in [(3, &line[23..42]), (20, &line[42..61])] {
                assert_eq!(
                    record.values[index].value,
                    convbin::parse_nav_value(field.trim()).unwrap().value,
                    "C IODnav or data source"
                );
            }
        }
    }
}

/// C runs s1 and s2 in section 23: another station writes no observation file;
/// accepting station 611 keeps the complete d1 observation body. Both navigation
/// bodies match d1 with the shared navigation print-step comparison.
#[test]
fn rtcm_station_receiver_option_reaches_command() {
    let dir = TempDir::new("rtcm-station-option");
    std::fs::write(
        dir.file("input.rtcm3"),
        common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"),
    )
    .unwrap();
    for station in ["-STA=612", "-STA=611"] {
        let output = TempDir::new("rtcm-station-output");
        let (exit, _, stderr) = run_convbin(
            &[
                "-r",
                "rtcm3",
                "-tr",
                "2012/10/13",
                "23:59:44",
                "-v",
                "3.04",
                "-d",
                output.0.to_str().unwrap(),
                "-od",
                "-os",
                "-oi",
                "-ro",
                station,
                "-o",
                "station.obs",
                "-n",
                "station.nav",
                "input.rtcm3",
            ],
            &dir.0,
        );
        assert_eq!(exit, Some(0), "{station}: {stderr}");
        let written = std::fs::read_to_string(output.file("station.nav")).unwrap();
        let stored = convbin::stored_text("GMSD7_20121014_bdt_304.nav");
        assert_eq!(
            convbin::nav_file_difference(
                convbin::observation_body(&written).unwrap(),
                convbin::observation_body(&stored).unwrap()
            ),
            None,
            "C station-option navigation body"
        );
        if station == "-STA=612" {
            assert_eq!(names_in(&output.0), ["station.nav"], "C s1 output set");
        } else {
            assert_eq!(
                names_in(&output.0),
                ["station.nav", "station.obs"],
                "C s2 output set"
            );
            let written = std::fs::read_to_string(output.file("station.obs")).unwrap();
            assert_eq!(
                convbin::observation_body(&written),
                convbin::observation_body(&convbin::stored_text("GMSD7_20121014_bdt_304.obs"))
            );
        }
    }
}
