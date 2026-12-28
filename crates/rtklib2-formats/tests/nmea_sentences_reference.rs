//! Comparison of the RMC, GGA and GST sentences of `rtklib2-formats` with the output of the
//! C program `rnx2rtkp -n` built from the reference commit.
//!
//! Two fields of RMC are not the ones of the C program. The mode letter of a float
//! solution (known difference KD-NM4) comes from the GGA quality of the same epoch. The
//! speed is the horizontal part of the velocity (KD-NM5); it comes from the velocity that
//! the C program prints in `spp_move_vel.txt` (the run of `spp_move.nmea`) and in
//! `spp_vel_str1.pos` (equal to the velocity of the run of `rtk_multi_ar_inst`). The test
//! first proves that the C speed is the length of that velocity in every line.
//!
//! The ellipse of GST differs where the variances north and east are nearly equal (known
//! difference KD-NM6). These lines take the range that the closed form of the deviations
//! gives that the C program prints in the `.pos` file of the run.
//!
//! Source of the expected values: the stored files `spp_gps_0759.nmea`, `spp_move.nmea`
//! (single point, GPS; GPS, Galileo and BeiDou on a moving receiver),
//! `rtk_gps_ar_inst.nmea`, `rtk_multi_ar_inst.nmea` (integer ambiguities),
//! `rtk_gps_dgps.nmea` and `rtk_multi_fixed_ar.nmea` (a run of the mode `dgps` and one of
//! the mode `fixed`) and `nmea_hold.nmea` in `testdata/reference`. The angle of GST in
//! the run of the mode `fixed` has no check. `nmea_hold_xyz.txt` is the same run of
//! `nmea_hold.nmea` in XYZ form; its solutions are read from the C text, so the check
//! covers the sentences only.
//! The bounds are those of the module `nmea_text`.
//!
//! The library has the filter of the C program with one changed function (known difference
//! KD-RK18 of `rtklib2_core::rtk`), so the files of the two RTK runs are those of the folder
//! `stable`. The files of the unchanged program stay as the base line: a test counts the
//! lines in which the two differ.
//!
//! In a release build on the host of the stored output the test also compares the whole text
//! of RMC, GGA and GST of all six runs, when it gives the engine the Doppler and the
//! sentence the covariance in single precision, as C holds them.

mod common;

mod convbin;

mod float_doppler;

mod nmea_text;

mod rtk_harness;

use common::{
    DEVIATION_BOUND, STORED_OUTPUT_HOST, spp_gps_0759_epochs, spp_gps_0759_nav, testdata,
    written_solutions,
};
use float_doppler::cast_dopplers;
use nmea_text::{
    HALF_DEVIATION_STEP, KNOT, SDE, SDN, SDNE, VELOCITY, assert_sentence, c_lines,
    closed_form_ellipse, ellipse_of, fields, horizontal_knots, in_ellipse_range, is_short_way,
    mode_letter, original_c_lines, original_pos_columns, pos_columns, with_fields,
};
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

/// The stored `.pos` file of the deviations of `run`.
fn pos_file(run: &str) -> String {
    match run {
        "spp_move" => "spp_move_vel.txt".to_string(),
        _ => format!("{run}.pos"),
    }
}

/// Half width of the range of the deviations of a `.pos` file: half a print step where the
/// whole text rule holds, else the bound of a deviation.
fn half_width() -> f64 {
    if WHOLE_TEXT {
        HALF_DEVIATION_STEP
    } else {
        DEVIATION_BOUND
    }
}

/// The deviations north and east and their root of the covariance of each line of `run`.
fn deviations(run: &str) -> Vec<[f64; 3]> {
    pos_columns(&pos_file(run))
        .iter()
        .map(|values| [values[SDN], values[SDE], values[SDNE]])
        .collect()
}

/// Checks the ellipse of a line that C computed by the short way, and gives the C line with
/// the ellipse of ours.
fn with_checked_ellipse(context: &str, ours: &str, c_line: &str, pos: [f64; 3]) -> String {
    let values = ellipse_of(context, ours);
    assert_eq!(
        in_ellipse_range(values, pos, half_width()),
        [true; 3],
        "{context}: ellipse {values:?} of {pos:?}"
    );
    let ours = fields(context, ours);
    let changes = [3, 4, 5].map(|field| (field, ours[field].to_string()));
    with_fields(c_line, &changes)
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

/// The horizontal speed (knots) of each epoch of `run`, or `None` for a run in which
/// every speed of the C program is 0.00. Proves that the C speed text is the length of the
/// velocity of the same line of the other stored file.
fn horizontal_speeds(run: &str, c_rmc: &[String]) -> Option<Vec<f64>> {
    let file = match run {
        "spp_move" => "spp_move_vel.txt",
        "rtk_multi_ar_inst" => "spp_vel_str1.pos",
        _ => {
            for line in c_rmc {
                assert_eq!(fields(run, line)[7], "0.00", "{run}: speed of C");
            }
            return None;
        }
    };
    let lines = pos_columns(file);
    assert_eq!(lines.len(), c_rmc.len(), "{run}: velocity lines");
    let speeds = lines.iter().zip(c_rmc).map(|(values, line)| {
        let [north, east, up] = [0, 1, 2].map(|axis| values[VELOCITY + axis]);
        let length = (north * north + east * east + up * up).sqrt() / KNOT;
        assert_eq!(format!("{length:.2}"), fields(run, line)[7], "{run}");
        horizontal_knots(north, east)
    });
    Some(speeds.collect())
}

/// The stored lines of `run` with the fields that differ from the C program by a known
/// difference put in: mode letter and speed of RMC, the speed with `decimals` decimals.
fn expected(run: &str, epochs: usize, decimals: usize) -> [Vec<String>; 3] {
    let mut lines = stored(run, epochs);
    let speeds = horizontal_speeds(run, &lines[0]);
    for index in 0..epochs {
        let letter = mode_letter(fields(run, &lines[1][index])[6]);
        let mut changes = vec![(12, letter.to_string())];
        if let Some(speeds) = &speeds {
            changes.push((7, format!("{:.decimals$}", speeds[index])));
        }
        lines[0][index] = with_fields(&lines[0][index], &changes);
    }
    lines
}

/// Puts the ellipse of ours into each C line of the short way, after a check of it.
fn replace_short_way(run: &str, ours: &[String], c_lines: &mut [String]) {
    let pos = deviations(run);
    assert_eq!(pos.len(), c_lines.len(), "{run}: .pos lines");
    for (index, c_line) in c_lines.iter_mut().enumerate() {
        if is_short_way(run, c_line) {
            *c_line = with_checked_ellipse(run, &ours[index], c_line, pos[index]);
        }
    }
}

/// Checks each sentence of `run` against the C line, with the rules of `nmea_text`.
fn check_run(run: &str, epochs: usize) -> ([Vec<String>; 3], [Vec<String>; 3]) {
    let mut c = expected(run, epochs, 6);
    let ours = sentences(&solutions_of(run, false));
    replace_short_way(run, &ours[2], &mut c[2]);
    for ((id, our), c_of_id) in IDS.iter().zip(&ours).zip(&c) {
        assert_eq!(our.len(), epochs, "{run}: {id} lines");
        for (index, (line, c_line)) in our.iter().zip(c_of_id).enumerate() {
            assert_sentence(&format!("{run}: epoch {index}"), line, c_line);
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
    (sentences(&cast), expected(run, epochs, 2))
}

/// The speed of the C program, the length of the whole velocity, does not pass the rule of
/// the horizontal speed: the lines that differ as text and by more than one print step.
#[test]
fn the_speed_of_the_c_program_is_not_the_horizontal_speed() {
    for (run, epochs, by_text, by_bound) in [
        ("spp_move", 300, 72, 44),
        ("rtk_multi_ar_inst", 120, 76, 59),
    ] {
        let c = stored(run, epochs);
        let speeds = horizontal_speeds(run, &c[0]).expect("a velocity file");
        let c_speed = |line: &String| fields(run, line)[7].to_string();
        let texts = c[0]
            .iter()
            .zip(&speeds)
            .filter(|(line, speed)| c_speed(line) != format!("{speed:.2}"))
            .count();
        let bounds = c[0]
            .iter()
            .zip(&speeds)
            .filter(|(line, speed)| {
                let value: f64 = c_speed(line).parse().expect("speed");
                (value - **speed).abs() > 0.01
            })
            .count();
        assert_eq!((texts, bounds), (by_text, by_bound), "{run}");
    }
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
/// lines differ (known difference KD-NM4).
#[test]
fn integer_run_sentences_agree_with_the_c_program() {
    for (run, epochs, float_lines) in [
        ("rtk_gps_ar_inst", 115, 1),
        ("rtk_multi_ar_inst", 120, 34),
        ("rtk_multi_fixed_ar", 12, 7),
    ] {
        let (ours, _) = check_run(run, epochs);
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
    }
}

/// The run of the mode `dgps`: mode letter `D` and quality 2 in every line.
#[test]
fn dgps_sentences_agree_with_the_c_program() {
    let run = "rtk_gps_dgps";
    let (ours, c) = check_run(run, 115);
    let c_text = stored(run, 115);
    for [rmc, gga_lines] in [[&c_text[0], &c_text[1]], [&ours[0], &ours[1]]] {
        assert_eq!((rmc.len(), gga_lines.len()), (115, 115));
        for (rmc, gga_line) in rmc.iter().zip(gga_lines) {
            assert_eq!(fields(run, rmc)[12], "D", "{run}: mode");
            assert_eq!(fields(run, gga_line)[6], "2", "{run}: quality");
        }
    }
    assert_eq!(c[0].len(), 115);
}

#[test]
fn whole_text_equals_the_c_program_in_release() {
    if !WHOLE_TEXT {
        return;
    }
    for (run, epochs) in [
        ("spp_gps_0759", 115),
        ("spp_move", 300),
        ("rtk_gps_ar_inst", 115),
        ("rtk_multi_ar_inst", 120),
        ("rtk_gps_dgps", 115),
        ("rtk_multi_fixed_ar", 12),
    ] {
        let (ours, mut c) = c_like(run, epochs);
        replace_short_way(run, &ours[2], &mut c[2]);
        for ((id, ours), c) in IDS.iter().zip(&ours).zip(&c) {
            assert_eq!((ours.len(), c.len()), (epochs, epochs), "{run}: {id}");
            let differing: Vec<(usize, &String, &String)> = ours
                .iter()
                .zip(c)
                .enumerate()
                .filter(|(_, (ours, c))| ours != c)
                .map(|(index, (ours, c))| (index + 1, ours, c))
                .collect();
            assert!(differing.is_empty(), "{run}: {id}: {differing:?}");
        }
    }
}

/// The GST lines of the unchanged C program against those of the changed filter: the number
/// of differing lines, of lines that differ in the angle and in the deviation up, and of
/// lines whose angle differs by more than one print step. RMC and GGA are equal. So the
/// whole text rule and the bound of the angle refuse the files of the unchanged filter.
#[test]
fn the_unchanged_filter_gives_other_gst_lines() {
    for (run, lines, angles, ups, far) in [
        ("rtk_gps_ar_inst", 10, 10, 0, 0),
        ("rtk_multi_ar_inst", 25, 24, 1, 10),
    ] {
        let name = format!("{run}.nmea");
        for id in ["RMC", "GGA"] {
            assert_eq!(
                original_c_lines(&name, id),
                c_lines(&name, id),
                "{run}: {id}"
            );
        }
        let (original, stable) = (original_c_lines(&name, "GST"), c_lines(&name, "GST"));
        assert_eq!(original.len(), stable.len(), "{run}");
        let mut counts = (0, 0, 0, 0);
        for (original, stable) in original.iter().zip(&stable) {
            if original == stable {
                continue;
            }
            let (a, b) = (fields(run, original), fields(run, stable));
            let others = (0..a.len()).filter(|field| ![5, 8].contains(field));
            for field in others {
                assert_eq!(a[field], b[field], "{run}: field {field}");
            }
            let angle = ellipse_of(run, original)[2] - ellipse_of(run, stable)[2];
            counts.0 += 1;
            counts.1 += usize::from(a[5] != b[5]);
            counts.2 += usize::from(a[8] != b[8]);
            counts.3 += usize::from(angle.abs() > 0.001 + 1e-9);
        }
        assert_eq!(counts, (lines, angles, ups, far), "{run}");
    }
}

/// The C program takes the short way in 48 lines of `rtk_multi_ar_inst` and in no line of
/// the other runs. Its angle there does not lie in the range of the closed form, with both
/// half widths; its text of every other line lies in the range. This holds for the files of
/// the changed filter and of the unchanged one. The run `rtk_multi_fixed_ar` is not in the
/// list: C takes the short way in all its lines, and the range of deviations of 0.0001 m
/// holds every angle.
#[test]
fn closed_form_holds_for_the_c_program_except_the_short_way() {
    for (run, epochs, short_way) in [
        ("spp_gps_0759", 115, 0),
        ("spp_move", 300, 0),
        ("rtk_gps_ar_inst", 115, 0),
        ("rtk_multi_ar_inst", 120, 48),
        ("rtk_gps_dgps", 115, 0),
    ] {
        let name = format!("{run}.nmea");
        let unchanged: Vec<[f64; 3]> = original_pos_columns(&pos_file(run))
            .iter()
            .map(|values| [values[SDN], values[SDE], values[SDNE]])
            .collect();
        for (c, pos) in [
            (c_lines(&name, "GST"), deviations(run)),
            (original_c_lines(&name, "GST"), unchanged),
        ] {
            assert_eq!((c.len(), pos.len()), (epochs, epochs), "{run}");
            let mut count = 0;
            for (index, (line, pos)) in c.iter().zip(pos).enumerate() {
                let context = format!("{run}: epoch {index}");
                let values = ellipse_of(&context, line);
                for width in [HALF_DEVIATION_STEP, DEVIATION_BOUND] {
                    let inside = in_ellipse_range(values, pos, width);
                    if is_short_way(&context, line) {
                        assert!(!inside[2], "{context}: the C angle lies in the range");
                    } else {
                        assert_eq!(inside, [true; 3], "{context}: {values:?} of {pos:?}");
                    }
                }
                count += usize::from(is_short_way(&context, line));
            }
            assert_eq!(count, short_way, "{run}: lines of the short way");
        }
    }
}

/// The solutions that the reader takes from the C `.pos` file give the ellipse of the closed
/// form of the same text, within one unit of the last digit, on every host.
#[test]
fn ellipse_of_read_solutions_equals_the_closed_form() {
    let path = testdata("reference").join("stable/rtk_multi_ar_inst.pos");
    let pos = deviations("rtk_multi_ar_inst");
    let solutions = PosReader::open(path)
        .expect("stored solution file")
        .map(|record| record.expect("a line").to_solution().expect("a solution"));
    let mut lines = 0;
    for (index, (solution, pos)) in solutions.zip(pos).enumerate() {
        let context = format!("rtk_multi_ar_inst.pos: line {index}");
        let [major, minor, angle] = ellipse_of(&context, &gst(&solution));
        let [c_major, c_minor, mut c_angle] = closed_form_ellipse(pos[0], pos[1], pos[2]);
        c_angle += ((angle - c_angle) / 180.0).round() * 180.0;
        assert!(
            (major - c_major).abs() <= 0.0001,
            "{context}: {major} {c_major}"
        );
        assert!(
            (minor - c_minor).abs() <= 0.0001,
            "{context}: {minor} {c_minor}"
        );
        assert!(
            (angle - c_angle).abs() <= 0.001,
            "{context}: {angle} {c_angle}"
        );
        lines += 1;
    }
    assert_eq!(lines, 120);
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
    let (mut speeds, mut c_speed_fails) = (Vec::new(), Vec::new());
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
        let value = |text: &str| text.parse::<f64>().expect("a number");
        let difference = (value(ours[8]) - value(c[8])).abs();
        assert!(
            difference <= 0.01 + 1e-9,
            "{context}: course {} against {}",
            ours[8],
            c[8]
        );
        // The horizontal part of the XYZ velocity: the length without the part along the
        // up direction at the latitude and longitude of the C sentence.
        let angle = |field: &str, digits: usize| {
            let degrees = value(&field[..digits]) + value(&field[digits..]) / 60.0;
            degrees.to_radians()
        };
        let (latitude, longitude) = (angle(c[3], 2), angle(c[5], 3));
        let up = [
            latitude.cos() * longitude.cos(),
            latitude.cos() * longitude.sin(),
            latitude.sin(),
        ];
        let velocity = solution.velocity.expect("a velocity").ecef;
        let along: f64 = velocity.iter().zip(up).map(|(v, u)| v * u).sum();
        let square: f64 = velocity.iter().map(|v| v * v).sum();
        let horizontal = (square - along * along).max(0.0).sqrt() / KNOT;
        assert!(
            (value(ours[7]) - horizontal).abs() <= 0.01,
            "{context}: speed {} against {horizontal}",
            ours[7]
        );
        if (value(c[7]) - horizontal).abs() > 0.01 {
            c_speed_fails.push(index + 1);
        }
        speeds.push(ours[7].to_string());
        courses.push(c[8].to_string());
        letters.push((ours[12].to_string(), c[12].to_string()));
    }
    assert_eq!(c_speed_fails, [7, 8]);
    assert_eq!(speeds[6..8], ["9.02", "10.46"]);
    assert_eq!(courses[6], "100.11");
    assert_eq!(courses[0], "0.00");
    assert_eq!(courses.iter().filter(|c| *c == "137.77").count(), 13);
    let count = |letter: &str| letters.iter().filter(|(ours, _)| ours == letter).count();
    assert_eq!((count("F"), count("D")), (19, 1));
    let c_differs = letters.iter().filter(|(ours, c)| ours != c).count();
    assert_eq!(c_differs, 19);
}
