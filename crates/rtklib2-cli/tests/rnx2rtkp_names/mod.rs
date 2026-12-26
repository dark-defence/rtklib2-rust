//! Names with `*` and key words, rover and base station lists and several
//! outputs in one call. Expected files: those of the C program, commands of
//! `testdata/reference/commands.txt`, section 42. The refused calls follow from
//! the rules of `rtklib2_stream::post_files`.

use super::*;

/// Two hours of the span of the run of the key words.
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
