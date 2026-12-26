//! Runs with each form of the solution file, a hand written option file and the
//! option values that are refused. Expected files: those of the C program,
//! commands of `testdata/reference/commands.txt`, sections 39, 42 and 44.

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

/// The count of velocity words at the end of a line: three values and six of their
/// covariance.
const VELOCITY_WORDS: usize = 9;

/// Velocity in the `xyz` form and in degrees, minutes and seconds. A velocity word may
/// differ by one unit of its last digit (known difference K8 of
/// `rtklib2_formats::rinex::obs`: the reader of the Doppler); every other word is
/// held by the rule of a whole file.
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

/// The output of `args` with the program line of `c`.
fn output_of(test: &str, args: &[&str], c: &str) -> String {
    let folder = TempDir::new(test);
    let output = utf8(&folder.file("out.pos"));
    let (code, stdout, stderr) = run_in(&workspace(), &join(&[args, &["-o", &output]]));
    assert_eq!((code, stdout.as_str()), (Some(0), ""), "{test}: {stderr}");
    as_c_program(&text(&folder.file("out.pos")), c)
}

/// An option file as a person writes it by hand.
#[test]
fn a_hand_written_option_file_gives_the_file_of_c() {
    let conf = ["-k", "testdata/options/unusual.conf", "-ti", "1200"];
    check("unusual", &join(&[&conf, &GPS]), "post_opt_unusual.pos");
}

/// Each value that `guide/library.md` names as not supported is refused by the
/// command; the modes and `ant2-postype=rtcm` have their own tests.
#[test]
fn each_value_that_the_guide_lists_is_refused() {
    let folder = TempDir::new("guide-list");
    let conf = utf8(&folder.file("o.conf"));
    for (mode, lines, refused_line) in [
        ("kinematic", "pos1-sateph=precise", "pos1-sateph=precise"),
        ("kinematic", "pos1-tidecorr=1", "pos1-tidecorr=1"),
        ("kinematic", "misc-rnxopt1=-GL1X", "misc-rnxopt1=-GL1X"),
        ("kinematic", "misc-rnxopt2=-GL1X", "misc-rnxopt2=-GL1X"),
        ("kinematic", "file-dcbfile=a.dcb", "file-dcbfile=a.dcb"),
        ("kinematic", "out-height=geodetic", "out-height=geodetic"),
        ("kinematic", "pos2-niter=-1", "pos2-niter=-1"),
        (
            "kinematic",
            "ant2-postype=llh\nant2-pos1=200",
            "ant2-pos1=200",
        ),
        ("single", "pos1-ionoopt=sbas", "pos1-ionoopt=sbas"),
        ("single", "pos1-tropopt=off", "pos1-tropopt=off"),
        ("single", "pos1-tropopt=sbas", "pos1-tropopt=sbas"),
    ] {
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
