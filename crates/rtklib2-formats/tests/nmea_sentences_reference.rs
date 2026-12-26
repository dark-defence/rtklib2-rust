//! Comparison of the RMC, GGA and GST sentences of `rtklib2-formats` with the output of the
//! C program `rnx2rtkp -n` built from the reference commit.
//!
//! The mode letter of RMC is not the one of the C program for a float solution (known
//! difference KD-NM4): the test takes it from the GGA quality of the same epoch.
//!
//! Source of the expected values: the stored files `spp_gps_0759.nmea`, `spp_move.nmea`
//! (single point, GPS; GPS, Galileo and BeiDou on a moving receiver), `rtk_gps_ar_inst.nmea`,
//! `rtk_multi_ar_inst.nmea` (integer ambiguities) and `nmea_hold.nmea` in
//! `testdata/reference`. `nmea_hold_xyz.txt` is the same run of `nmea_hold.nmea` in XYZ
//! form; its solutions are read from the C text, so the check covers the sentences only.
//! The bounds are those of the module `nmea_text`.
//!
//! In a release build on the host of the stored output the test also compares whole text,
//! when it gives the engine the Doppler and the sentence the covariance in single
//! precision, as C holds them: RMC of `spp_gps_0759`, `rtk_gps_ar_inst` and
//! `rtk_multi_ar_inst`, GST of `spp_gps_0759` and `spp_move`. The other lines are compared
//! by the bounds only. The angle of the ellipse of `rtk_multi_ar_inst` is not compared:
//! its axes are nearly equal, so that the low digits of the covariance move the angle.

mod common;

mod convbin;

mod float_doppler;

mod nmea_text;

mod rtk_harness;

use common::{
    STORED_OUTPUT_HOST, spp_gps_0759_epochs, spp_gps_0759_nav, testdata, written_solutions,
};
use float_doppler::cast_dopplers;
use nmea_text::{assert_sentence, c_lines, fields, mode_letter, with_fields};
use rtk_harness::{pair_options, read_rtk_run, run_engine};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::System;
use rtklib2_core::spp::{Solution, SppOptions};
use rtklib2_formats::nmea::{GgaFix, RmcWriter, gga, gst};
use rtklib2_formats::pos::PosReader;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

/// The ids of the sentences of one epoch, in the order of the file.
const IDS: [&str; 3] = ["RMC", "GGA", "GST"];

/// Whether the whole text of the C program is a rule: the host of the stored output and a
/// build without debug assertions.
const WHOLE_TEXT: bool = STORED_OUTPUT_HOST && !cfg!(debug_assertions);

/// The stored runs: name of the file and the solutions of the run. `c_like` gives the engine
/// the Doppler as C holds it.
fn solutions_of(run: &str, c_like: bool) -> Vec<Solution> {
    let cast = |epochs: &mut Vec<ObsEpoch>| {
        if c_like {
            cast_dopplers(epochs);
        }
    };
    match run {
        "spp_gps_0759" => {
            let mut epochs = spp_gps_0759_epochs();
            cast(&mut epochs);
            let nav = spp_gps_0759_nav();
            written_solutions(convbin::run_spp(SppOptions::default(), &epochs, &nav))
        }
        "spp_move" => {
            let obs = testdata("rinex").join("WUT000XXX_R_20253310857_05M_01S_MO.rnx");
            let mut epochs = read_obs_file(obs).expect("observation file").epochs;
            cast(&mut epochs);
            let nav =
                read_nav_file(testdata("rinex").join("JOZE3310_cut.25P")).expect("navigation file");
            let options = convbin::options_of(&[System::Gps, System::Galileo, System::BeiDou]);
            written_solutions(convbin::run_spp(options, &epochs, &nav))
        }
        _ => {
            let mut run = read_rtk_run(run.strip_prefix("rtk_").expect("an RTK run"));
            cast(&mut run.rover);
            let outcome = run_engine(&run, pair_options(&run));
            written_solutions(outcome.results)
        }
    }
}

/// The solution with its covariance in single precision, as C holds it: the six values
/// `xx`, `yy`, `zz`, `xy`, `yz` and `zx`.
fn single_precision(solution: &Solution) -> Solution {
    let value = |row: usize, column: usize| f64::from(solution.covariance[row][column] as f32);
    let (xy, yz, zx) = (value(1, 0), value(2, 1), value(2, 0));
    let mut cast = solution.clone();
    cast.covariance = [
        [value(0, 0), xy, zx],
        [xy, value(1, 1), yz],
        [zx, yz, value(2, 2)],
    ];
    cast
}

/// The sentences RMC, GGA and GST of each solution, in the order of the solutions.
fn sentences(solutions: &[Solution]) -> [Vec<String>; 3] {
    let mut writer = RmcWriter::new();
    let mut texts: [Vec<String>; 3] = Default::default();
    for solution in solutions {
        texts[0].push(writer.sentence(solution));
        texts[1].push(gga(&GgaFix::from_solution(solution)));
        texts[2].push(gst(solution));
    }
    texts
}

/// The lines of the stored file `run.nmea`, by id, `epochs` each.
fn stored(run: &str, epochs: usize) -> [Vec<String>; 3] {
    let lines = IDS.map(|id| c_lines(&format!("{run}.nmea"), id));
    for (id, of_id) in IDS.iter().zip(&lines) {
        assert_eq!(of_id.len(), epochs, "{run}: {id} lines of C");
    }
    lines
}

/// The stored lines of `run` with the fields that differ from the C program by a known
/// difference put in: the mode letter of RMC.
fn expected(run: &str, epochs: usize) -> [Vec<String>; 3] {
    let mut lines = stored(run, epochs);
    for index in 0..epochs {
        let letter = mode_letter(fields(run, &lines[1][index])[6]);
        lines[0][index] = with_fields(&lines[0][index], &[(12, letter.to_string())]);
    }
    lines
}

/// Checks each sentence of `run` against the C line, with the rules of `nmea_text`.
fn check_run(run: &str, epochs: usize) -> ([Vec<String>; 3], [Vec<String>; 3]) {
    let c = expected(run, epochs);
    let ours = sentences(&solutions_of(run, false));
    for ((id, our), c_of_id) in IDS.iter().zip(&ours).zip(&c) {
        assert_eq!(our.len(), epochs, "{run}: {id} lines");
        for (index, (line, c_line)) in our.iter().zip(c_of_id).enumerate() {
            let angle = run != "rtk_multi_ar_inst";
            assert_sentence(&format!("{run}: epoch {index}"), line, c_line, angle);
        }
    }
    (ours, c)
}

/// The stored lines and the lines of the library for `run`, with the values as C holds them.
fn c_like(run: &str, epochs: usize) -> ([Vec<String>; 3], [Vec<String>; 3]) {
    let cast: Vec<Solution> = solutions_of(run, true)
        .iter()
        .map(single_precision)
        .collect();
    (sentences(&cast), expected(run, epochs))
}

/// The single point runs of the stored files.
#[test]
fn single_point_sentences_agree_with_the_c_program() {
    check_run("spp_gps_0759", 115);
    let (_, c) = check_run("spp_move", 300);
    // Every epoch of this run moves faster than 1 m/s: 1.9438 knots.
    let moving = c[0]
        .iter()
        .filter(|line| fields("spp_move", line)[7].parse::<f64>().expect("speed") >= 1.9438)
        .count();
    assert_eq!(moving, 300);
}

/// The runs with integer ambiguities. The C program writes `R` in every line; the float
/// lines differ (known difference KD-NM4). 48 lines of the multi-system run have the angle
/// 0.000 of nearly equal variances.
#[test]
fn integer_run_sentences_agree_with_the_c_program() {
    for (run, epochs, float_lines, equal_variance_lines) in [
        ("rtk_gps_ar_inst", 115, 1, None),
        ("rtk_multi_ar_inst", 120, 34, Some(48)),
    ] {
        let (ours, c) = check_run(run, epochs);
        let c_text = stored(run, epochs);
        let letter_count = |lines: &[String], letter: &str| {
            lines
                .iter()
                .filter(|line| fields(run, line)[12] == letter)
                .count()
        };
        assert_eq!(letter_count(&c_text[0], "R"), epochs, "{run}: mode of C");
        assert_eq!(letter_count(&ours[0], "F"), float_lines, "{run}: mode F");
        assert_eq!(
            letter_count(&ours[0], "R"),
            epochs - float_lines,
            "{run}: mode R"
        );
        if let Some(wanted) = equal_variance_lines {
            for lines in [&ours[2], &c[2]] {
                let zero = lines
                    .iter()
                    .filter(|line| fields(run, line)[5] == "0.000")
                    .count();
                assert_eq!(zero, wanted, "{run}: lines with angle 0.000");
            }
        }
    }
}

#[test]
fn whole_text_equals_the_c_program_in_release() {
    if !WHOLE_TEXT {
        return;
    }
    // The places in `IDS` of the sentences that are compared as text.
    for (run, epochs, sentences_as_text) in [
        ("spp_gps_0759", 115, &[0, 2][..]),
        ("spp_move", 300, &[2][..]),
        ("rtk_gps_ar_inst", 115, &[0][..]),
        ("rtk_multi_ar_inst", 120, &[0][..]),
    ] {
        let (ours, c) = c_like(run, epochs);
        for &id in sentences_as_text {
            assert_eq!(ours[id], c[id], "{run}: {} text", IDS[id]);
        }
    }
}

/// The course is held below 1 m/s: the 20 epochs of the C run, one `RmcWriter`. The
/// receiver seems to move in epochs 7 and 8 and the course of the second is held by the
/// next 12 epochs.
#[test]
fn course_is_held_as_in_the_c_program() {
    let path = testdata("reference").join("nmea_hold_xyz.txt");
    let solutions: Vec<Solution> = PosReader::open(path)
        .expect("stored solution file")
        .map(|record| record.expect("a line").to_solution().expect("a solution"))
        .collect();
    let c = c_lines("nmea_hold.nmea", "RMC");
    let gga_lines = c_lines("nmea_hold.nmea", "GGA");
    assert_eq!((solutions.len(), c.len(), gga_lines.len()), (20, 20, 20));
    let mut writer = RmcWriter::new();
    let (mut courses, mut letters) = (Vec::new(), Vec::new());
    for (index, (solution, c_line)) in solutions.iter().zip(&c).enumerate() {
        let context = format!("nmea_hold: epoch {index}");
        let line = writer.sentence(solution);
        let (ours, c) = (fields(&context, &line), fields(&context, c_line));
        for field in [1, 9] {
            assert_eq!(ours[field], c[field], "{context}: field {field}");
        }
        // The GGA quality of the same epoch gives the letter (known difference KD-NM4).
        let quality = fields(&context, &gga_lines[index])[6];
        assert_eq!(ours[12], mode_letter(quality), "{context}: mode");
        for field in [7, 8] {
            let value = |text: &str| text.parse::<f64>().expect("a number");
            let difference = (value(ours[field]) - value(c[field])).abs();
            assert!(
                difference <= 0.01 + 1e-9,
                "{context}: field {field}: {} against {}",
                ours[field],
                c[field]
            );
        }
        courses.push(c[8].to_string());
        letters.push((ours[12].to_string(), c[12].to_string()));
    }
    assert_eq!(courses[0], "0.00");
    assert_eq!(courses.iter().filter(|c| *c == "137.77").count(), 13);
    let count = |letter: &str| letters.iter().filter(|(ours, _)| ours == letter).count();
    assert_eq!((count("F"), count("D")), (19, 1));
    let c_differs = letters.iter().filter(|(ours, c)| ours != c).count();
    assert_eq!(c_differs, 19);
}
