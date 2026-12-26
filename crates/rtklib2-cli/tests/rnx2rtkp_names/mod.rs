//! Names with `*` and key words, rover and base station lists and several
//! outputs in one call. Expected files: those of the C program, commands of
//! `testdata/reference/commands.txt`, section 42. The refused calls follow from
//! the rules of `rtklib2_stream::post_files`.

use super::*;

/// The hour of the runs with key words of time.
const HOUR: [&str; 6] = ["-ts", "2005/4/2", "0:00:00", "-te", "2005/4/2", "1:00:00"];

/// Compares the output `port` with the C file `c_name`.
fn assert_c_output(port: &Path, c_name: &str) {
    let c = read_stable_or_original_text(c_name);
    let port = as_c_program(&text(port), &c);
    assert_c_file(c_name, &port, &c, true);
}

/// A name of the test data as an absolute name, which may hold key words.
fn absolute(name: &str) -> String {
    utf8(&workspace().join(name))
}

/// Patterns in quotes are taken by the program itself; the header shows them as
/// given.
#[test]
fn a_pattern_gives_the_file_of_c() {
    let wild = [
        "-k",
        "testdata/reference/post_base_llh.conf",
        "-ti",
        "900",
        "testdata/rinex/0759092*.05o",
        "testdata/rinex/3040092*.05o",
        "testdata/rinex/07*.05n",
    ];
    let last = check("wild", &wild, "post_wild.pos");
    assert!(last.starts_with("solutions: "), "{last}");
}

#[test]
fn one_command_with_two_rovers_gives_the_two_files_of_c() {
    let folder = TempDir::new("two-rovers");
    let output = utf8(&folder.file("post_key_%r_%b_%Y%m%d%h.pos"));
    let options = [
        "-k",
        "testdata/reference/post_base_llh.conf",
        "-o",
        &output,
        "-ti",
        "900",
        "--rover",
        "0759 3040",
        "--base",
        "3040",
    ];
    let inputs = [
        "testdata/rinex/%r%n0.%yo",
        "testdata/rinex/%b%n0.%yo",
        "testdata/rinex/07590920.05n",
    ];
    let (code, stdout, stderr) = run_in(&workspace(), &join(&[&options, &HOUR, &inputs]));
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    for (line, rover) in lines.iter().zip(["0759", "3040"]) {
        let name = format!("post_key_{rover}_3040_2005040200.pos");
        let port = folder.file(&name);
        let start = format!("{}: solutions: 4 of ", utf8(&port));
        assert!(line.starts_with(&start), "{line}");
        assert_c_output(&port, &name);
    }
}

#[test]
fn a_run_with_marks_and_a_key_word_name_writes_the_events_file_of_c() {
    let folder = TempDir::new("key-marks");
    let output = utf8(&folder.file("%r.pos"));
    let args = [
        "-k",
        "testdata/reference/post_mark_single.conf",
        "-o",
        &output,
        "--rover",
        "304",
        "testdata/reference/ubx_20080526_tm2_%r.obs",
        "testdata/reference/ubx_20080526_304.nav",
    ];
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(0), "{stderr}");
    assert_c_output(&folder.file("304.pos"), "post_mark_single.pos");
    assert_events(
        "key-marks",
        &text(&folder.file("304_events.pos")),
        "post_mark_single_events.pos",
        false,
    );
}

/// Two stations that would write one file are refused before a file is made. The
/// events file of `out.%r` is `out_events.pos` for both rovers.
#[test]
fn two_stations_with_one_output_name_are_refused() {
    let folder = TempDir::new("one-name");
    let inputs = ["%r0920.05o", "%b0920.05o", "07590920.05n"]
        .map(|name| absolute(&format!("testdata/rinex/{name}")));
    let rovers = "the rovers 0759, 3040";
    let both = "the rovers 0759, 3040 and the base stations 3040, 0759";
    for (output, base, collision, stations, keywords) in [
        ("out.pos", "3040", "out.pos", rovers, "%r"),
        ("out.%r", "3040", "out_events.pos", rovers, "%r"),
        ("out.pos", "3040 0759", "out.pos", both, "%r and %b"),
    ] {
        let mut args = vec!["-o", output, "--rover", "0759 3040", "--base", base];
        args.extend(inputs.iter().map(String::as_str));
        let (code, _, stderr) = run_in(&folder.0, &args);
        assert_eq!(code, Some(1), "{output}: {stderr}");
        assert_eq!(
            stderr,
            format!(
                "output {collision}: {stations} would write it; put {keywords} into the name \
                 of -o before its extension, as the events file is named without the extension\n"
            )
        );
        assert!(contents(&folder.0).is_empty(), "{output}");
    }
}

/// The files of a pattern are joined in the order of the bytes of their names,
/// so `B` stands before `a`, and the header of the last one gives the base
/// position.
#[test]
fn the_files_of_a_pattern_come_in_the_order_of_their_bytes() {
    let folder = TempDir::new("pattern-order");
    let base = text(&workspace().join(GPS[1]));
    assert!(base.contains("-3978242.4348"));
    std::fs::write(folder.file("base_B.obs"), &base).unwrap();
    let moved = base.replace("-3978242.4348", "-3978200.0000");
    std::fs::write(folder.file("base_a.obs"), moved).unwrap();
    std::fs::copy(workspace().join(GPS[0]), folder.file("rover.obs")).unwrap();
    std::fs::write(folder.file("o.conf"), "ant2-postype=rinexhead\n").unwrap();
    let nav = absolute(GPS[2]);
    let position = |base: &str| {
        let args = ["-k", "o.conf", "-i", "rover.obs", base, &nav];
        let (code, stdout, stderr) = run_in(&folder.0, &args);
        assert_eq!(code, Some(0), "{base}: {stderr}");
        let line = stdout.lines().find(|line| line.starts_with("% ref pos"));
        line.expect("a base position").to_owned()
    };
    assert_ne!(position("base_B.obs"), position("base_a.obs"));
    assert_eq!(position("base_*.obs"), position("base_a.obs"));
}

#[test]
fn a_pattern_with_no_file_is_named() {
    let folder = TempDir::new("no-match");
    let nav = absolute(GPS[2]);
    let (code, _, stderr) = run_in(&folder.0, &["-p", "0", "-o", "out", "gone*.obs", &nav]);
    assert_eq!(code, Some(1));
    assert_eq!(stderr, "cannot open gone*.obs: no file of this name\n");
    assert!(contents(&folder.0).is_empty());
}

#[test]
fn a_file_of_a_span_that_is_not_there_is_named_and_the_run_goes_on() {
    let folder = TempDir::new("span-missing");
    std::fs::copy(workspace().join(GPS[0]), folder.file("rover_00.obs")).unwrap();
    let options = ["-p", "0", "-sys", "G", "-o", "out.pos"];
    let span = ["-ts", "2005/4/2", "0:00:00", "-te", "2005/4/2", "1:30:00"];
    let nav = absolute(GPS[2]);
    let inputs = ["rover_%h.obs", nav.as_str()];
    let (code, _, stderr) = run_in(&folder.0, &join(&[&options, &span, &inputs]));
    assert_eq!(code, Some(0), "{stderr}");
    let said = "file not found, left out: rover_01.obs\nsolutions: 115 of 120 epochs\n";
    assert_eq!(stderr, said);
    let args = join(&[&options[..4], &span, &inputs]);
    let (code, stdout, stderr) = run_in(&folder.0, &args);
    assert_eq!((code, stderr.as_str()), (Some(0), said));
    assert_eq!(lines_of(&stdout, false).len(), 115);
}

/// Without `-o` the text of one run goes to standard output; several runs need a
/// file.
#[test]
fn standard_output_takes_one_run() {
    let inputs = ["testdata/rinex/%r0920.05o", "testdata/rinex/07590920.05n"];
    let one = join(&[&SINGLE, &["--rover", "0759"], &inputs]);
    let (code, stdout, stderr) = run_in(&workspace(), &one);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("% inp file  : testdata/rinex/07590920.05o\n"));
    assert_eq!(lines_of(&stdout, false).len(), 115);
    let two = join(&[&SINGLE, &["--rover", "0759 3040"], &inputs]);
    let (code, stdout, stderr) = run_in(&workspace(), &two);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert_eq!(stderr, "several runs need an output file (-o)\n");
}

/// A single point run takes `--base` as every run does: the names go into `%b`,
/// and two of them need two output files. With no `%b` in an input, one name has
/// no effect and several are an error.
#[test]
fn a_single_point_run_takes_the_station_lists_as_names_only() {
    let folder = TempDir::new("lists");
    let output = utf8(&folder.file("%b.pos"));
    let args = [
        "--base",
        "0759 3040",
        "-o",
        &output,
        "testdata/rinex/07590920.05o",
        "testdata/rinex/%b0920.05o",
        "testdata/rinex/07590920.05n",
    ];
    let (code, _, stderr) = run_in(&workspace(), &join(&[&SINGLE, &args]));
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stderr.lines().count(), 2, "{stderr}");
    let body = |name: &str| lines_of(&text(&folder.file(name)), false).concat();
    assert_eq!(body("0759.pos"), body("3040.pos"));

    let plain = ["testdata/rinex/07590920.05o", "testdata/rinex/07590920.05n"];
    for list in ["3040", "  "] {
        let args = join(&[&SINGLE, &["--rover", list, "--base", list], &plain]);
        assert_eq!(run_in(&workspace(), &args).0, Some(0), "{list}");
    }
    for (option, keyword) in [("--rover", "%r"), ("--base", "%b")] {
        let args = join(&[&SINGLE, &[option, "0759 3040"], &plain]);
        let (code, _, stderr) = run_in(&workspace(), &args);
        assert_eq!(code, Some(1));
        assert_eq!(
            stderr,
            format!("several names in {option} and no input name with {keyword}\n")
        );
    }
    let args = join(&[&SINGLE, &["testdata/rinex/%r0920.05o", plain[1]]]);
    let (code, _, stderr) = run_in(&workspace(), &args);
    assert_eq!(code, Some(1));
    assert_eq!(
        stderr,
        "testdata/rinex/%r0920.05o: no name for %r (--rover)\n"
    );
}

/// The names of the files of a folder.
fn names_in(folder: &Path) -> Vec<String> {
    let files = contents(folder).into_iter();
    files.map(|(name, _)| name).collect()
}

/// An error of one output is its own line, the other outputs are done and the
/// exit code is 1. A file of an earlier call at the name of the failed one
/// stays, and the line says so.
#[test]
fn a_rover_with_no_file_is_named_and_the_others_run() {
    let folder = TempDir::new("one-fails");
    let output = utf8(&folder.file("%r.pos"));
    std::fs::write(folder.file("9999.pos"), "old").unwrap();
    let args = [
        "--rover",
        "0759 9999 3040",
        "-o",
        &output,
        "testdata/rinex/%r0920.05o",
        "testdata/rinex/07590920.05n",
    ];
    let (code, _, stderr) = run_in(&workspace(), &join(&[&SINGLE, &args]));
    assert_eq!(code, Some(1), "{stderr}");
    let [first, failed, last] = ["0759", "9999", "3040"].map(|rover| {
        let name = format!("{rover}.pos");
        utf8(&folder.file(&name))
    });
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        [
            format!("{first}: solutions: 115 of 120 epochs"),
            format!(
                "{failed}: cannot open testdata/rinex/99990920.05o: no file of this name; \
                 the file of an earlier call stays"
            ),
            format!("{last}: solutions: 115 of 120 epochs"),
        ]
    );
    let mut names = [first, failed, last];
    names.sort();
    assert_eq!(names_in(&folder.0), names);
    assert_eq!(text(&folder.file("9999.pos")), "old");
}

/// A rover file that is no RINEX fails its own output, first or last: the other
/// output is the file of the C program.
#[test]
fn a_rover_file_that_is_garbage_fails_its_output_only() {
    let folder = TempDir::new("garbage");
    for name in [
        "testdata/rinex/30400920.05o",
        "testdata/rinex/07590920.05n",
        "testdata/reference/post_base_llh.conf",
    ] {
        let copy = folder.file(name);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(workspace().join(name), copy).unwrap();
    }
    std::fs::write(folder.file("testdata/rinex/99990920.05o"), "garbage\n").unwrap();
    for rovers in ["9999 3040", "3040 9999"] {
        let options = [
            "-k",
            "testdata/reference/post_base_llh.conf",
            "-o",
            "post_key_%r_%b_%Y%m%d%h.pos",
            "-ti",
            "900",
            "--rover",
            rovers,
            "--base",
            "3040",
        ];
        let inputs = [
            "testdata/rinex/%r%n0.%yo",
            "testdata/rinex/%b%n0.%yo",
            "testdata/rinex/07590920.05n",
        ];
        let (code, _, stderr) = run_in(&folder.0, &join(&[&options, &HOUR, &inputs]));
        assert_eq!(code, Some(1), "{rovers}: {stderr}");
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 2, "{stderr}");
        for (line, rover) in lines.iter().zip(rovers.split(' ')) {
            let start = format!("post_key_{rover}_3040_2005040200.pos: ");
            let said = line.strip_prefix(&start).expect(line);
            if rover == "3040" {
                assert!(said.starts_with("solutions: 4 of "), "{line}");
            } else {
                assert!(said.contains("testdata/rinex/99990920.05o"), "{line}");
                assert!(!said.contains("earlier call"), "{line}");
                assert!(!folder.file(&start[..start.len() - 2]).exists());
            }
        }
        let name = "post_key_3040_3040_2005040200.pos";
        assert_c_output(&folder.file(name), name);
    }
}

/// A base with no position fails the output of that base only.
#[test]
fn a_base_with_no_position_fails_its_output_only() {
    let folder = TempDir::new("base-position");
    let base = text(&workspace().join(GPS[1]));
    let without: String = base
        .split_inclusive('\n')
        .filter(|line| !line.contains("APPROX POSITION XYZ"))
        .collect();
    std::fs::write(folder.file("here.obs"), base).unwrap();
    std::fs::write(folder.file("gone.obs"), without).unwrap();
    std::fs::write(folder.file("o.conf"), "ant2-postype=rinexhead\n").unwrap();
    let (rover, nav) = (absolute(GPS[0]), absolute(GPS[2]));
    let args = [
        "-k",
        "o.conf",
        "-i",
        "--base",
        "gone here",
        "-o",
        "%b.pos",
        &rover,
        "%b.obs",
        &nav,
    ];
    let (code, _, stderr) = run_in(&folder.0, &args);
    assert_eq!(code, Some(1), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines[0], "gone.pos: gone.obs: no position in the header");
    assert!(lines[1].starts_with("here.pos: solutions: "), "{stderr}");
    assert!(!folder.file("gone.pos").exists());
    assert!(folder.file("here.pos").exists());
}

/// Two names of one file under two texts: the second run is refused, as its
/// output is that of the first one.
#[test]
fn an_output_of_an_earlier_run_is_not_written_over() {
    let folder = TempDir::new("two-texts");
    let output = utf8(&folder.file("%r.pos"));
    let args = [
        "--rover",
        "0759 ./0759",
        "-o",
        &output,
        "testdata/rinex/%r0920.05o",
        "testdata/rinex/07590920.05n",
    ];
    let (code, _, stderr) = run_in(&workspace(), &join(&[&SINGLE, &args]));
    assert_eq!(code, Some(1), "{stderr}");
    let second = utf8(&folder.file("./0759.pos"));
    let refused =
        format!("{second}: output names an input file or an output of an earlier run: {second}");
    assert_eq!(stderr.lines().last(), Some(refused.as_str()), "{stderr}");
    assert_eq!(lines_of(&text(&folder.file("0759.pos")), false).len(), 115);
}

/// A second name of the file that the first run made is no file of an earlier
/// call, also when the second run fails before it makes its outputs.
#[test]
fn a_file_of_the_same_call_under_another_text_is_not_an_earlier_one() {
    let folder = TempDir::new("same-file");
    std::fs::copy(workspace().join(GPS[0]), folder.file("r_0759.obs")).unwrap();
    let nav = absolute(GPS[2]);
    let args = ["--rover", "0759 ./0759", "-o", "%r.pos", "r_%r.obs", &nav];
    let (code, _, stderr) = run_in(&folder.0, &join(&[&SINGLE, &args]));
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr.lines().last(),
        Some("./0759.pos: cannot open r_./0759.obs: no file of this name"),
        "{stderr}"
    );
}

/// The files of a span that are not there are named also when the output fails.
#[test]
fn missing_files_are_named_for_a_failed_output() {
    let folder = TempDir::new("missing-failed");
    let base = text(&workspace().join(GPS[1]));
    let without: String = base
        .split_inclusive('\n')
        .filter(|line| !line.contains("APPROX POSITION XYZ"))
        .collect();
    std::fs::write(folder.file("gone.obs"), without).unwrap();
    std::fs::write(folder.file("o.conf"), "ant2-postype=rinexhead\n").unwrap();
    std::fs::copy(workspace().join(GPS[0]), folder.file("rover_00.obs")).unwrap();
    let nav = absolute(GPS[2]);
    let span = ["-ts", "2005/4/2", "0:00:00", "-te", "2005/4/2", "1:30:00"];
    let args = ["-k", "o.conf", "-o", "out.pos", "rover_%h.obs", "gone.obs"];
    let (code, _, stderr) = run_in(&folder.0, &join(&[&span, &args, &[&nav]]));
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "file not found, left out: rover_01.obs\ngone.obs: no position in the header\n"
    );
}

/// The status file of each output is that of a call with its rover alone; the
/// old one of a rover with no data stays.
#[test]
fn each_output_has_the_status_file_of_its_rover_alone() {
    let together = TempDir::new("status-together");
    let alone = TempDir::new("status-alone");
    let conf = utf8(&alone.file("o.conf"));
    std::fs::write(&conf, "out-outopt=on\n").unwrap();
    std::fs::write(together.file("9999.pos.stat"), "old").unwrap();
    let run = |folder: &TempDir, rovers: &str| {
        let output = utf8(&folder.file("%r.pos"));
        let options = ["-k", &conf, "-y", "1", "-o", &output, "--rover", rovers];
        let inputs = ["testdata/rinex/%r0920.05o", "testdata/rinex/07590920.05n"];
        run_in(&workspace(), &join(&[&SINGLE, &options, &inputs]))
    };
    let (code, _, stderr) = run(&together, "0759 9999 3040");
    assert_eq!(code, Some(1), "{stderr}");
    for rover in ["0759", "3040"] {
        assert_eq!(run(&alone, rover).0, Some(0), "{rover}");
        for name in [format!("{rover}.pos"), format!("{rover}.pos.stat")] {
            let expected = text(&alone.file(&name));
            assert!(!expected.is_empty(), "{name}");
            assert_eq!(text(&together.file(&name)), expected, "{name}");
        }
    }
    assert_eq!(text(&together.file("9999.pos.stat")), "old");
    assert!(!together.file("9999.pos").exists());
}
