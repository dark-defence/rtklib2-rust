//! Runs with each form of the solution file, a hand written option file and the
//! option values that are refused. Expected files: those of the C program,
//! commands of `testdata/reference/commands.txt`, sections 39, 42 and 44.

use std::collections::BTreeSet;

use super::*;

/// A run of the single point solution with velocity over the first minutes of the
/// multi-system set.
const SPP_VELOCITY: [&str; 9] = [
    "-k",
    "testdata/reference/spp_vel.conf",
    "-p",
    "0",
    "-sys",
    "G,R,E,J,C",
    "-te",
    "2026/10/27",
    "00:04:30",
];

/// A relative run of the GPS pair with a given base position, before the options
/// of one form.
const RELATIVE: [&str; 10] = [
    "-p",
    "2",
    "-sys",
    "G",
    "-f",
    "2",
    "-r",
    "-3978242.4348",
    "3382841.1715",
    "3649902.7667",
];

/// The count of velocity words at the end of a line: three values and six of their
/// covariance.
const VELOCITY_WORDS: usize = 9;

/// The first of these words that belongs to the covariance.
const FIRST_COVARIANCE_WORD: usize = 3;

/// Velocity in the `xyz` form and in degrees, minutes and seconds. A velocity value
/// may differ by one unit of its last digit (known difference K8 of
/// `rtklib2_formats::rinex::obs`: the reader of the Doppler). The six words of its
/// covariance may do so only outside a release build on macOS ARM64. Every other word
/// is held by the rule of a whole file.
#[test]
fn velocity_forms_give_the_files_of_c() {
    for (form, name) in [("-e", "xyz"), ("-g", "dms")] {
        let c = read_stable_or_original_text(&format!("pos_form_vel_{name}.pos"));
        let args = join(&[&SPP_VELOCITY, &[form, MULTI[0], MULTI[2]]]);
        let port = output_of(name, &args, &c);
        assert_eq!(lines_of(&port, true), lines_of(&c, true), "{name}: header");
        let (start, rest): (Vec<String>, Vec<Vec<i64>>) = split_velocity(&port).into_iter().unzip();
        let (c_start, c_rest): (Vec<String>, Vec<Vec<i64>>) =
            split_velocity(&c).into_iter().unzip();
        assert_c_lines(name, &start.concat(), &c_start.concat());
        if STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
            assert_eq!(start, c_start, "{name}");
        }
        for (line, (port, c)) in rest.iter().zip(&c_rest).enumerate() {
            let near = port.iter().zip(c).all(|(a, b)| (a - b).abs() <= 1);
            assert!(near, "{name}: velocity of line {line}: {port:?} {c:?}");
            // The Doppler reaches the three velocity values only.
            if STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
                let [port, c] = [port, c].map(|words| &words[FIRST_COVARIANCE_WORD..]);
                assert_eq!(port, c, "{name}: velocity covariance of line {line}");
            }
        }
    }
}

/// Each solution line in two parts: the text before the velocity and the velocity
/// words, each as a whole number of its last printed digit.
fn split_velocity(text: &str) -> Vec<(String, Vec<i64>)> {
    let lines = lines_of(text, false);
    lines
        .iter()
        .map(|line| {
            let words = words(line);
            assert!(words.len() > VELOCITY_WORDS, "{line:?}");
            let (start, velocity) = words.split_at(words.len() - VELOCITY_WORDS);
            let digits = velocity.iter().map(|word| {
                let text = word.replace('.', "");
                text.parse().unwrap_or_else(|_| panic!("number: {word}"))
            });
            (format!("{}\n", start.join(" ")), digits.collect())
        })
        .collect()
}

/// `out-maxsolstd` leaves out the lines with a large deviation.
#[test]
fn a_limit_of_the_deviation_gives_the_file_of_c() {
    let conf = ["-k", "testdata/reference/post_form_maxstd.conf"];
    let args = join(&[&conf, &["-ti", "300"], &GPS]);
    let last = check("max-deviation", &args, "post_form_maxstd.pos");
    assert!(last.starts_with("solutions: "), "{last}");
}

/// The second solution line of four runs of section 44, as the program of section 45
/// writes it (`commands.txt`, section 64). These runs have receiver dynamics and
/// 1800 s between epochs, where the covariance update of the unchanged program loses
/// its digits (known difference KD-RK18 of `rtklib2_core::rtk`). The stored file of
/// the unchanged program stays as the base line; the second solution line comes from
/// the program with that one function changed. The program of section 45 has one more
/// changed line, for the GLONASS mode auto calibration; these runs have GPS only and do
/// not reach it. Every other line is that of the stored file. In a release build on macOS
/// ARM64 the whole text must be equal.
const XYZ_UTC_LINE: &str = "2005/04/02 00:29:47.00, -3976219.6677,  3382372.5405,  3652513.0578,  1,  6,  0.0090,  0.0086,  0.0105, -0.0078,  0.0070, -0.0079,  0.00,  55.3";
const ENU_JST_LINE: &str = "1316\t552587\t     -953.3329\t     3196.2379\t       -6.3967\t  1\t  6\t  0.0042\t  0.0067\t  0.0143\t  0.0024\t  0.0037\t -0.0018\t  0.00\t  55.3";
const DEC20_LINE: &str = "1316 520199.99974519427632912993   35.160875035  139.613838609    70.2807   1   6   0.0067   0.0042   0.0143   0.0024  -0.0018   0.0037   0.00   55.3";
const LONG_SEP_LINE: &str = "1316ABCDEFGHIJKLMNOP520200.000ABCDEFGHIJKLMNOPQRST  35.160875035ABCDEFGHIJKLMNOPQRST 139.613838609ABCDEFGHIJKLMNOPQRST   70.2807ABCDEFGHIJKLMNOPQRST  1ABCDEFGHIJKLMNOPQRST  6ABCDEFGHIJKLMNOPQRST  0.0067ABCDEFGHIJKLMNOPQRST  0.0042ABCDEFGHIJKLMNOPQRST  0.0143ABCDEFGHIJKLMNOPQRST  0.0024ABCDEFGHIJKLMNOPQRST -0.0018ABCDEFGHIJKLMNOPQRST  0.0037ABCDEFGHIJKLMNOPQRST  0.00ABCDEFGHIJKLMNOPQRST  55.3";

/// The separator of the run `long_sep`, and the part of it that the program of C
/// writes after the week (known difference KD-PS14 of `rtklib2_formats::pos`).
const LONG_SEPARATOR: &str = "ABCDEFGHIJKLMNOPQRST";
const CUT_PART: &str = "ABCDEFGHIJKLMNOP";

/// The stored file `pos_write_<name>.pos` with `second` as its second solution line.
fn changed_file(name: &str, second: &str) -> String {
    let c = read_reference_text(&format!("pos_write_{name}.pos"));
    let lines = lines_of(&c, false);
    let [_, old] = lines[..] else {
        panic!("{name}: two solution lines")
    };
    let old = old.trim_end_matches(['\r', '\n']);
    assert_ne!(old, second, "{name}");
    c.replacen(old, second, 1)
}

/// The output of `args` with the program line of `c`.
fn output_of(test: &str, args: &[&str], c: &str) -> String {
    let folder = TempDir::new(test);
    let output = utf8(&folder.file("out.pos"));
    let (code, stdout, stderr) = run_in(&workspace(), &join(&[args, &["-o", &output]]));
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{test}: {stderr}");
    as_c_program(&text(&folder.file("out.pos")), c)
}

/// The time, decimal and separator options together.
#[test]
fn time_and_separator_options_give_the_files_of_c() {
    let jst = ["-k", "testdata/reference/pos_form_jst.conf"];
    let runs: [(&str, &str, &[&str], &[&str]); 3] = [
        (
            "xyz_utc",
            XYZ_UTC_LINE,
            &[],
            &["-e", "-u", "-t", "-d", "2", "-s", ",", "-ti", "1800"],
        ),
        (
            "enu_jst",
            ENU_JST_LINE,
            &jst,
            &["-a", "-d", "0", "-s", "\\t", "-ti", "1800"],
        ),
        ("dec20", DEC20_LINE, &[], &["-d", "20", "-ti", "1800"]),
    ];
    for (name, second, conf, options) in runs {
        let c = changed_file(name, second);
        let port = output_of(name, &join(&[conf, &RELATIVE, options, &GPS]), &c);
        assert_c_file(name, &port, &c, true);
    }
}

/// The separator of `-s` is written whole; RTKLIB-EX cuts it after the week.
#[test]
fn a_long_separator_is_written_whole_by_the_command() {
    let c = changed_file("long_sep", LONG_SEP_LINE);
    let options = ["-s", LONG_SEPARATOR, "-ti", "1800"];
    let port = output_of("long-separator", &join(&[&RELATIVE, &options, &GPS]), &c);
    let whole: String = c
        .split_inclusive('\n')
        .map(|line| match line.starts_with('%') {
            true => line.to_owned(),
            false => {
                assert!(line.contains(CUT_PART), "{line:?}");
                line.replacen(CUT_PART, LONG_SEPARATOR, 1)
            }
        })
        .collect();
    if STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
        assert_eq!(port, whole);
    }
    // The bounds read words, so the separator becomes a blank.
    let [port, whole] = [port, whole].map(|text| text.replace(LONG_SEPARATOR, " "));
    assert_c_file("long-separator", &port, &whole, false);
}

/// An option file as a person writes it by hand.
#[test]
fn a_hand_written_option_file_gives_the_file_of_c() {
    let conf = ["-k", "testdata/options/unusual.conf", "-ti", "1200"];
    check("unusual", &join(&[&conf, &GPS]), "post_opt_unusual.pos");
}

/// The heading of the list of refused option values in `guide/library.md`.
const GUIDE_HEADING: &str = "### Option values that are not supported";

/// The count of entries of that list.
const GUIDE_ENTRIES: usize = 8;

/// The names in the list that no case below holds: values that other tests refuse, and
/// the keys, values and methods that the list names to say what is taken.
const GUIDE_OTHERS: &[&str] = &[
    // The modes, the solution types and antenna types, `rtcm`, `nmea` and the built-in
    // geoid model, `internal`.
    "pos1-posmode",
    "movingbase",
    "fixed",
    "single",
    "pos1-soltype",
    "backward",
    "combined",
    "combined-nophasereset",
    "ant1-anttype",
    "ant2-anttype",
    "ant1-postype",
    "rtcm",
    "out-solformat",
    "nmea",
    "internal",
    // What is taken.
    "pos1-posopt2",
    "llh",
    "xyz",
    "brdc",
    "qzs-brdc",
    // Methods of the library.
    "rtk_options",
    "post_options",
    "rtk_options_with_antennas",
    "pos_options",
    "unsupported",
];

/// The entries of the list of the guide, each as one text.
fn guide_entries() -> Vec<String> {
    let guide = std::fs::read_to_string(workspace().join("guide/library.md")).expect("guide");
    let mut lines = guide.lines().skip_while(|line| *line != GUIDE_HEADING);
    assert!(lines.next().is_some(), "no heading {GUIDE_HEADING}");
    let mut entries: Vec<String> = Vec::new();
    for line in lines.skip_while(|line| !line.starts_with("- ")) {
        if let Some(entry) = line.strip_prefix("- ") {
            entries.push(entry.to_owned());
        } else if let (Some(more), Some(entry)) = (line.strip_prefix("  "), entries.last_mut()) {
            *entry = format!("{entry} {more}");
        } else {
            break;
        }
    }
    entries
}

/// One value of each entry of the list in `guide/library.md` is refused by the command;
/// the modes, `out-geoid` and `ant2-postype=rtcm` are in other tests. All values of the
/// list are held by the unit tests of `rtklib2_formats::options`. The names that the
/// list has are those of the cases and of [`GUIDE_OTHERS`], so a new one in the guide
/// is seen.
#[test]
fn a_value_of_each_entry_of_the_guide_list_is_refused() {
    let cases: &[(&str, &str, &str, &[&str])] = &[
        (
            "kinematic",
            "pos1-sateph=precise",
            "pos1-sateph=precise",
            &["pos1-sateph", "precise"],
        ),
        (
            "kinematic",
            "pos1-tidecorr=1",
            "pos1-tidecorr=1",
            &["pos1-tidecorr"],
        ),
        (
            "kinematic",
            "misc-rnxopt1=-GL1X",
            "misc-rnxopt1=-GL1X",
            &["misc-rnxopt1"],
        ),
        (
            "kinematic",
            "misc-rnxopt2=-GL1X",
            "misc-rnxopt2=-GL1X",
            &["misc-rnxopt2"],
        ),
        (
            "kinematic",
            "file-dcbfile=a.dcb",
            "file-dcbfile=a.dcb",
            &["file-dcbfile"],
        ),
        (
            "kinematic",
            "out-height=geodetic\nout-geoid=egm96",
            "out-geoid=egm96",
            &["out-height", "geodetic", "out-geoid"],
        ),
        ("kinematic", "pos2-niter=-1", "pos2-niter=-1", &[]),
        (
            "kinematic",
            "ant2-postype=llh\nant2-pos1=200",
            "ant2-pos1=200",
            &["ant2-postype"],
        ),
        (
            "single",
            "pos1-ionoopt=sbas",
            "pos1-ionoopt=sbas",
            &["sbas"],
        ),
        ("single", "pos1-tropopt=off", "pos1-tropopt=off", &["off"]),
        (
            "single",
            "pos1-tropopt=sbas",
            "pos1-tropopt=sbas",
            &["sbas"],
        ),
    ];

    let entries = guide_entries();
    assert_eq!(entries.len(), GUIDE_ENTRIES, "{entries:?}");
    let named: BTreeSet<&str> = entries
        .iter()
        .flat_map(|entry| entry.split('`').skip(1).step_by(2))
        .collect();
    let held: BTreeSet<&str> = cases
        .iter()
        .flat_map(|case| case.3)
        .chain(GUIDE_OTHERS)
        .copied()
        .collect();
    assert_eq!(named, held);

    let folder = TempDir::new("guide-list");
    let conf = utf8(&folder.file("o.conf"));
    for &(mode, lines, refused_line, _) in cases {
        std::fs::write(&conf, format!("pos1-posmode={mode}\n{lines}\n")).unwrap();
        let args = join(&[&["-k", &conf], &GPS]);
        let stderr = refused("guide-value", &args);
        assert_eq!(
            stderr,
            format!("option not supported: {refused_line}\n"),
            "{lines}"
        );
    }
}
