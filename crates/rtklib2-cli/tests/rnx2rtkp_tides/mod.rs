//! Runs with tides: the files of the C program `rnx2rtkp` (commands of
//! `testdata/reference/commands.txt`, section 73), the paths of the Earth orientation
//! files and the messages of known difference KD-RX10 of `../../src/rnx2rtkp/mod.rs`.
//! The observations are those of two made-up stations 3,500 km apart.

use super::*;

/// The inputs of every run.
const INPUTS: [&str; 3] = [
    "testdata/tides/longa.obs",
    "testdata/tides/longb.obs",
    "testdata/rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// The lines of the option files of section 73 for the files of the tides.
const ERP_LINE: &str = "file-eopfile       =testdata/tides/eop2026_*.erp";
const BLQ_LINE: &str = "file-blqfile       =testdata/tides/loading.blq";

/// One run with the option file `conf` and more arguments: exit code 0, the solution
/// lines and standard error without its last line, which counts the solutions.
fn run_conf(folder: &TempDir, conf: &str, arguments: &[&str]) -> (String, String) {
    let output = utf8(&folder.file("out.pos"));
    let conf_file = folder.file("run.conf");
    std::fs::write(&conf_file, conf).unwrap();
    let conf_file = utf8(&conf_file);
    let mut all = vec!["-k", conf_file.as_str(), "-o", output.as_str()];
    all.extend_from_slice(arguments);
    all.extend_from_slice(&INPUTS);
    let (code, _, stderr) = run_in(&workspace(), &all);
    assert_eq!(code, Some(0), "{stderr}");
    let lines = lines_of(&text(&folder.file("out.pos")), false).concat();
    let messages: Vec<&str> = stderr.lines().collect();
    let (last, messages) = messages.split_last().expect("the line of the solutions");
    assert_eq!(*last, "solutions: 20 of 20 epochs");
    (lines, messages.join("\n"))
}

fn stored_conf(run: &str) -> String {
    text(&workspace().join(format!("testdata/reference/rtk_tides_{run}.conf")))
}

/// The option file of the run `run` with other files of the tides.
fn with_files(run: &str, erp: &str, blq: &str) -> String {
    let conf = stored_conf(run);
    assert!(conf.contains(ERP_LINE) && conf.contains(BLQ_LINE));
    conf.replace(ERP_LINE, &format!("file-eopfile       ={erp}"))
        .replace(BLQ_LINE, &format!("file-blqfile       ={blq}"))
}

/// The six runs equal the C files: header, times, Q and ns, and positions and deviations
/// within the bounds. No message is written.
#[test]
fn static_runs() {
    for run in [
        "static0",
        "static1",
        "static2",
        "static4",
        "static7",
        "kinematic7",
    ] {
        let folder = TempDir::new(&format!("tides-{run}"));
        let output = utf8(&folder.file("out.pos"));
        let conf = format!("testdata/reference/rtk_tides_{run}.conf");
        let mut all = vec!["-k", conf.as_str(), "-o", output.as_str()];
        all.extend_from_slice(&INPUTS);
        let (code, stdout, stderr) = run_in(&workspace(), &all);
        assert_eq!((code, stdout.as_str()), (Some(0), ""), "{run}: {stderr}");
        assert_eq!(stderr, "solutions: 20 of 20 epochs\n", "{run}");
        let c = read_reference_text(&format!("rtk_tides_{run}.pos"));
        let port = as_c_program(&text(&folder.file("out.pos")), &c);
        assert_eq!(lines_of(&port, true), lines_of(&c, true), "{run}: header");
        // The C files come from Linux, so no word is held as text.
        assert_lines(run, &port, &c, false);
    }
}

/// The base every 90 s: the run interpolates the base to the rover time, with two filter
/// iterations more, and its post-fit test drops satellites when a pass has other tides. The
/// C file is that of the run with every third epoch of the base file.
#[test]
fn thinned_base() {
    let folder = TempDir::new("tides-thinned");
    let all = text(&workspace().join(INPUTS[1]));
    let mut epochs = 0;
    let thinned: String = all
        .split_inclusive('\n')
        .filter(|line| {
            epochs += usize::from(line.starts_with('>'));
            epochs == 0 || (epochs - 1) % 3 == 0
        })
        .collect();
    assert_eq!((epochs, thinned.matches("\n>").count()), (20, 7));
    std::fs::write(folder.file("longb_90s.obs"), thinned).unwrap();
    let base = utf8(&folder.file("longb_90s.obs"));
    let output = utf8(&folder.file("out.pos"));
    let conf = "testdata/reference/rtk_tides_thinned7.conf";
    let all = ["-k", conf, "-o", &output, INPUTS[0], &base, INPUTS[2]];
    let (code, stdout, stderr) = run_in(&workspace(), &all);
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{stderr}");
    assert_eq!(stderr, "solutions: 19 of 20 epochs\n");
    let c = read_reference_text("rtk_tides_thinned7.pos");
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    // The C file names the file by the path of its run.
    let port = port.replace(&base, "testdata/tides/longb_90s.obs");
    assert_eq!(lines_of(&port, true), lines_of(&c, true), "header");
    assert_lines("thinned7", &port, &c, false);
}

/// ERP records far from the run are named: before the first and after the last record by
/// more than 1 day. The dates are those of UTC; the run is from 2026-10-27 (MJD 61340) less
/// 18 s to 552 s past it.
#[test]
fn a_run_more_than_1_day_outside_the_erp_dates_is_named() {
    let folder = TempDir::new("tides-dates");
    let records = text(&workspace().join("testdata/tides/eop2026_1.erp"));
    let (header, record) = records
        .split_once("61338.50")
        .expect("the first record of the file");
    let record = record.split_inclusive('\n').next().expect("its line");
    let outside = "tides: the run is more than 1 day outside the dates of the ERP data";
    // The one record of each file, and the message of the run.
    for (mjd, expected) in [
        ("61339.0000", outside),
        // The first epoch is MJD 61339.99979.
        ("61340.9997", ""),
        ("61340.9999", outside),
        // The last epoch is MJD 61340.00639.
        ("61339.0065", ""),
        ("61339.0063", outside),
        ("61350.0000", outside),
    ] {
        std::fs::write(folder.file("one.erp"), format!("{header}{mjd}{record}")).unwrap();
        let path = utf8(&folder.file("one.erp"));
        let conf = with_files("static1", &path, "");
        let (_, messages) = run_conf(&folder, &conf, &[]);
        assert_eq!(messages, expected, "{mjd}");
    }
}

/// The ERP records of two files that a path with a key word and `*` names are those of one
/// file that holds both. A `.txt` file that the path matches too is not read.
#[test]
fn key_words_and_pattern() {
    let folder = TempDir::new("tides-pattern");
    let part = |name: &str| text(&workspace().join("testdata/tides").join(name));
    let (first, second) = (part("eop2026_1.erp"), part("eop2026_2.erp"));
    // Records that would move the stations, at a date between those of the two files.
    let other = first.replace("61339.50   183000   340200", "61340.00   983000   940200");
    assert_ne!(other, first);
    std::fs::write(folder.file("eop_2026_a.erp"), &first).unwrap();
    std::fs::write(folder.file("eop_2026_b.erp"), &second).unwrap();
    std::fs::write(folder.file("eop_2026_c.txt"), &other).unwrap();
    std::fs::write(folder.file("joined.erp"), format!("{first}{second}")).unwrap();
    std::fs::write(folder.file("first.erp"), &first).unwrap();
    std::fs::write(folder.file("other.erp"), format!("{first}{second}{other}")).unwrap();
    let blq = "testdata/tides/loading.blq";
    let start = ["-ts", "2026/10/27", "00:00:00"];
    let run = |erp: &str| {
        let path = utf8(&folder.file(erp));
        run_conf(&folder, &with_files("static7", &path, blq), &start)
    };
    let joined = run("joined.erp");
    assert_eq!(joined.1, "");
    assert_eq!(run("eop_%Y_*"), joined);
    // Each of the two files counts, and the records of the .txt file would.
    assert_ne!(run("first.erp").0, joined.0);
    assert_ne!(run("other.erp").0, joined.0);
}

/// Each case of KD-RX10 is named, and the run goes on.
#[test]
fn what_the_files_do_not_give_is_named() {
    let folder = TempDir::new("tides-messages");
    let erp = "testdata/tides/eop2026_*.erp";
    let blq = "testdata/tides/loading.blq";
    let run = |erp: &str, blq: &str| run_conf(&folder, &with_files("static7", erp, blq), &[]);
    let complete = run(erp, blq);
    assert_eq!(complete.1, "");

    let none = "tides: no ERP data: UT1-UTC is 0 and there is no pole tide";
    let without = run("", blq);
    assert_eq!(without.1, none);
    assert_eq!(run("no-such-file.erp", blq), without);

    // Records of 2012.
    let (_, messages) = run("testdata/earth/igs17127.erp", blq);
    assert_eq!(
        messages,
        "tides: the run is more than 1 day outside the dates of the ERP data"
    );

    let missing = run(erp, "no-such-file.blq");
    let lines: Vec<&str> = missing.1.lines().collect();
    assert_eq!(lines.len(), 2, "{}", missing.1);
    for (line, receiver) in lines.iter().zip(["rover", "base"]) {
        let start = format!("{receiver}: no-such-file.blq: BLQ file not readable: ");
        assert!(line.starts_with(&start), "{line}");
    }
    assert_ne!(missing.0, complete.0);

    // A BLQ file with the loading of the base only: its rover has none.
    let all = text(&workspace().join(blq));
    let at = all.find("  LONGB").expect("the base of the file");
    let base_only = utf8(&folder.file("base.blq"));
    std::fs::write(folder.file("base.blq"), &all[at..]).unwrap();
    let (lines, messages) = run(erp, &base_only);
    assert_eq!(
        messages,
        format!("rover: no ocean loading of the marker \"LONGA\" in {base_only}")
    );
    assert_ne!(lines, complete.0);
    assert_ne!(lines, missing.0);

    let (lines, messages) = run(erp, "");
    assert_eq!(
        messages,
        "rover: no ocean loading: file-blqfile is empty\n\
         base: no ocean loading: file-blqfile is empty"
    );
    assert_eq!(lines, missing.0);
}

/// A BLQ file with the rover only: the base gets no ocean loading, not that of the rover.
/// The run equals the C run with such a file.
#[test]
fn a_base_without_a_record_gets_no_ocean_loading() {
    let folder = TempDir::new("tides-rover-only");
    let all = text(&workspace().join("testdata/tides/loading.blq"));
    let at = all.find("  LONGB").expect("the base of the file");
    std::fs::write(folder.file("rover.blq"), &all[..at]).unwrap();
    let blq = utf8(&folder.file("rover.blq"));
    let conf = with_files("static2", "testdata/tides/eop2026_*.erp", &blq);
    let (_, messages) = run_conf(&folder, &conf, &[]);
    assert_eq!(
        messages,
        format!("base: no ocean loading of the marker \"LONGB\" in {blq}")
    );
    let c = read_reference_text("rtk_tides_rover_only2.pos");
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_lines("rover only", &port, &c, false);
}

/// A name that the path matches and that is not UTF-8 is named, and the run goes on.
#[cfg(target_os = "linux")]
#[test]
fn an_erp_name_that_is_not_utf_8_is_named() {
    use std::os::unix::ffi::OsStrExt;

    let folder = TempDir::new("tides-name");
    let name = std::ffi::OsStr::from_bytes(b"a\xff.erp");
    std::fs::write(folder.0.join(name), "version 2\n").unwrap();
    let path = utf8(&folder.file("*.erp"));
    let (_, messages) = run_conf(&folder, &with_files("static1", &path, ""), &[]);
    let start = format!("{path}: ERP file not readable: ");
    assert!(messages.starts_with(&start), "{messages}");
}

/// An ERP file that opens and cannot be read ends the list and is named.
#[cfg(target_os = "linux")]
#[test]
fn an_erp_file_that_cannot_be_read_is_named() {
    let folder = TempDir::new("tides-unreadable");
    let link = folder.file("a.erp");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/proc/self/mem", &link).unwrap();
    let conf = with_files("static1", &utf8(&link), "");
    let (_, messages) = run_conf(&folder, &conf, &[]);
    let start = format!("{}: ERP file not readable: ", utf8(&link));
    assert!(messages.starts_with(&start), "{messages}");
    let end = "\ntides: no ERP data: UT1-UTC is 0 and there is no pole tide";
    assert!(messages.ends_with(end), "{messages}");
}

/// KD-TD1: the pole tide with no ERP file gives the lines of the C run without tides.
#[test]
fn no_pole_tide_without_erp_records() {
    let folder = TempDir::new("tides-no-pole");
    let conf = with_files("static4", "", "");
    let (_, messages) = run_conf(&folder, &conf, &[]);
    assert_eq!(
        messages,
        "tides: no ERP data: UT1-UTC is 0 and there is no pole tide"
    );
    let c = read_reference_text("rtk_tides_static0.pos");
    let port = as_c_program(&text(&folder.file("out.pos")), &c);
    assert_lines("no records", &port, &c, false);
}

/// The files are read only for a tide that is on, and a single point run has no tides.
#[test]
fn no_file_is_read_without_a_tide() {
    let folder = TempDir::new("tides-unread");
    let bad = with_files("static0", "no-such-file.erp", "no-such-file.blq");
    let (without, messages) = run_conf(&folder, &bad, &[]);
    assert_eq!(messages, "");
    let single = |bits: &str| {
        let conf = bad
            .replace("pos1-posmode       =static", "pos1-posmode       =single")
            .replace(
                "pos1-tidecorr      =0",
                &format!("pos1-tidecorr      ={bits}"),
            );
        run_conf(&folder, &conf, &[])
    };
    assert_eq!(single("7"), single("0"));
    assert_ne!(single("0").0, without);
}

/// An output must not be an ERP file that the path names, with the extension in either
/// case.
#[test]
fn an_output_that_is_an_erp_file_of_the_path_is_refused() {
    let folder = TempDir::new("tides-output");
    let records = text(&workspace().join("testdata/tides/eop2026_1.erp"));
    for (name, pattern) in [("eop.erp", "e*.erp"), ("UPPER.ERP", "U*.ERP")] {
        std::fs::write(folder.file(name), &records).unwrap();
        let pattern = utf8(&folder.file(pattern));
        let conf = with_files("static1", &pattern, "");
        std::fs::write(folder.file("run.conf"), conf).unwrap();
        let conf = utf8(&folder.file("run.conf"));
        let output = utf8(&folder.file(name));
        let mut all = vec!["-k", conf.as_str(), "-o", output.as_str()];
        all.extend_from_slice(&INPUTS);
        let (code, _, stderr) = run_in(&workspace(), &all);
        assert_eq!(code, Some(1), "{name}: {stderr}");
        assert!(stderr.contains("output names an input file"), "{stderr}");
        assert_eq!(text(&folder.file(name)), records, "{name}");
    }
}
