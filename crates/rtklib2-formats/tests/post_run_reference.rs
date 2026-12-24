//! The passes of `rtklib2_core::post::process` against the stored output of the C program:
//! forward and backward runs, with and without time interpolation of the base.
//!
//! Source of every expected value: the C program `rnx2rtkp` built from the reference commit
//! and the runs of `testdata/reference/commands.txt` (sections 42 and 47). The folder
//! `stable` holds the files of the same program with one changed function (section 45);
//! those files count where they exist.
//!
//! In a release build on macOS ARM64 every solution line must equal the C text. In every
//! other build a line must have the time, status and number of satellites of C and lie
//! within the bounds of the other RTK tests. Each test prints the number of equal lines.

mod common;
mod rtk_harness;

use std::ops::ControlFlow;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::post::{Direction, PostInput, PostMethod, PostOptions, PostPass, process};
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, Largest, POSITION_BOUND, PosLine, RTK_RATIO_BOUND,
    assert_pos_values, conf_entries, conf_value, parse_pos_lines, read_stable_or_original_text,
    testdata,
};
use rtk_harness::{
    RtkRun, WHOLE_C_TEXT_RULE, navsys_systems, pair_options, pos_solution_lines,
    pos_solution_text_lines, read_rtk_run, run_engine,
};

const GPS: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920.05o",
    "rinex/07590920.05n",
];
const GPS60: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920_60s.05o",
    "rinex/07590920.05n",
];
const MULTI: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];
const MULTI60: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_60s_gps.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// One run of the C program of `commands.txt`.
struct PostCase {
    name: &'static str,
    inputs: [&'static str; 3],
    /// The end of the span of the option `-te`, as a time of the GPS week.
    end: Option<(i32, f64)>,
    /// The number of solution lines of the C file.
    lines: usize,
}

const fn case(name: &'static str, inputs: [&'static str; 3], lines: usize) -> PostCase {
    PostCase {
        name,
        inputs,
        end: None,
        lines,
    }
}

const BACK_FLOAT: PostCase = case("back_float", GPS, 115);
const BACK_FIX: PostCase = case("back_fix", GPS, 115);
const BACK_INTP: PostCase = case("back_intp", GPS60, 115);
/// `-te 2026/10/27 0:10:00`: GPS week 2442, 173400 s.
const fn tie(name: &'static str) -> PostCase {
    PostCase {
        name,
        inputs: MULTI60,
        end: Some((2442, 173_400.0)),
        lines: 21,
    }
}
const COMB_GAP_FORE: PostCase = case("comb_gap_fore", MULTI, 87);
const COMB_GAP_BACK: PostCase = case("comb_gap_back", MULTI, 92);

/// The data of a run and the direction of its option file.
fn read_post_case(case: &PostCase) -> (RtkRun, Direction) {
    let mut conf = conf_entries(&read_stable_or_original_text(&format!(
        "post_{}.conf",
        case.name
    )));
    let mut direction = Direction::Forward;
    // `pair_options` of the harness takes forward option files only.
    for (key, value) in &mut conf {
        if key == "pos1-soltype" {
            direction = match value.trim() {
                "forward" => Direction::Forward,
                "backward" => Direction::Backward,
                other => panic!("pos1-soltype {other:?}"),
            };
            *value = "forward".to_string();
        }
    }
    let number = |key: &str| -> f64 { conf_value(&conf, key).trim().parse().expect("a number") };
    let base_position = EcefPosition::from_raw([
        number("ant2-pos1"),
        number("ant2-pos2"),
        number("ant2-pos3"),
    ]);
    let mask: u32 = conf_value(&conf, "pos1-navsys")
        .trim()
        .parse()
        .expect("a mask");
    let [rover, base, nav] = case.inputs;
    let mut rover = read_obs_file(testdata(rover)).expect("rover file").epochs;
    let mut base = read_obs_file(testdata(base)).expect("base file").epochs;
    if let Some((week, tow)) = case.end {
        let end = Time::from_gps_week(week, tow).expect("a time");
        for epochs in [&mut rover, &mut base] {
            epochs.retain(|epoch| epoch.time - end < 0.025);
        }
    }
    let run = RtkRun {
        systems: navsys_systems(mask),
        rover,
        base,
        nav: read_nav_file(testdata(nav)).expect("navigation file"),
        base_position,
        pairs: Vec::new(),
        conf,
    };
    (run, direction)
}
