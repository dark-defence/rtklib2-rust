//! The RTK reference tests: what the engine gets as input and what it gives, against the
//! stored output of the C program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: the stored C output under `testdata/reference/` (`.pos` files,
//! status files and trace extracts), described in `testdata/reference/commands.txt`, sections 13 to
//! 15, and the counts of those files, counted by hand; for the other tests, the C source lines or
//! the property that the doc of the test names. A test here is a rule (an assert) or information
//! (a print); the comment of each test says which. The end-to-end tests of the engine compare the
//! `.pos` files of the runs `rtk_gps_nodyn` and `rtk_gps_static` (all epochs) and `rtk_gps_kin`
//! (epoch 0). The message of the assert in the test of the status views starts with the id `T1`;
//! search the id in this file to find the check.
//!
//! Rule RT: on macOS on ARM64 (`common::STORED_OUTPUT_HOST`, the host of the stored C output) in
//! a build without debug assertions (`cargo test --release`), every solution line that the engine
//! gives for the 18 runs that no known difference reaches must be the whole text of the line of
//! the stored `.pos` file (`check_whole_c_text`, `WHOLE_C_TEXT_RULE`). So there the values of
//! the `.pos` columns that a doc below calls information (for example the six deviations of
//! `gps_baselen`, `multi_kin` and `multi_l3`) are held too, through the text. Two runs are not
//! held to the text (`KNOWN_DIFFERENCE_RUNS`): `multi_dop`, where known difference KD-RK8 of
//! the module documentation of `rtklib2_core::rtk` changes digits of its deviations, and
//! `gps_iflc`, where known differences KD-RK11 and KD-RK16 of the same documentation change
//! the weights of the rows and the bias variances, and so every line. Rule RT does not hold,
//! for example, the event counts, the fields of the status files and of the trace extracts that
//! a doc below calls information, or the number of lines where the `f64` age text differs. In a
//! debug build and on another target the number of lines with the whole C text is only printed.

mod common;

mod rtk_harness;

use rtklib2_core::coord::EcefPosition;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, PointErrorMessage, PosDifference,
    RTK_KINEMATIC_DEVIATION_BOUND, RTK_RUNS, RtkMessage, RtkTraceEpoch, RtkTraceLine, StatEpoch,
    TIME_BOUND, TRACE_STATE_BOUND, assert_rtk_pos_line, compare_pos_line, conf_value,
    parse_pos_lines, parse_rtk_trace_extract, parse_stat, print_largest, read_rtk_run_file,
    satellite_of_c_number,
};
use rtk_harness::{
    FieldLargest, RtkRun, assert_baseline_residuals, assert_double_differences, assert_events,
    assert_status_views, navsys_systems, pair_base_epochs, pos_solution_lines,
    pos_solution_text_lines, read_rtk_run, solution_from_pos_line,
};
use rtklib2_core::Error;
use rtklib2_core::coord::{ecef_to_geodetic, enu_rotation};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::{CodeSelection, ObsEpoch};
use rtklib2_core::rtk::{
    BaselineConstraint, DoubleDifference, DoubleDifferencePass, ResidualKind, Rtk, RtkEvent,
    RtkIonosphere, RtkMode, RtkOptions, RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, SolutionStatus, Spp, SppOptions};
use rtklib2_core::time::Time;

/// A deviation bound that no finite difference is above: the six deviations of a run are
/// information (S-R21), printed by `print_largest`. The doc of each test that uses it names the
/// reason: a change in the last bit of an input moves the deviations by more than the bound, the
/// run is not sound, or a known difference changes them (`KNOWN_DIFFERENCE_RUNS`).
const DEVIATIONS_AS_INFORMATION: f64 = f64::INFINITY;

/// Number of epochs of every run and of every trace extract (`commands.txt`,
/// section 14).
const EPOCHS: usize = 120;

/// The number of records of `epoch` of the systems `systems`.
fn records_in(epoch: &ObsEpoch, systems: &[System]) -> usize {
    epoch
        .satellites
        .iter()
        .filter(|sat| systems.contains(&sat.satellite.system()))
        .count()
}

/// Rule. Source: the line `3 rtkpos  : time=%s n=%d` of each stored trace extract (C
/// `src/rtkpos.c:2355`), written after C dropped the records of other systems
/// (`src/postpos.c:457-460`). The rover epoch count, the time text and the record count of
/// rover and paired base epoch equal the extract, for each of the 20 runs.
#[test]
fn rover_epochs_and_records_equal_the_trace_extract_of_every_run() {
    for run_name in RTK_RUNS {
        let run = read_rtk_run(run_name);
        let trace = parse_rtk_trace_extract(&read_rtk_run_file(run_name, "_trace.txt"));
        assert_eq!(trace.len(), EPOCHS, "{run_name}: epochs of the extract");
        assert_eq!(run.rover.len(), trace.len(), "{run_name}: rover epochs");
        for (index, (epoch, expected)) in run.rover.iter().zip(&trace).enumerate() {
            assert_eq!(
                epoch.time.format(3),
                expected.time,
                "{run_name}: time of epoch {index}"
            );
            let base_records = run
                .base_epoch(index)
                .map_or(0, |base| records_in(base, &run.systems));
            assert_eq!(
                records_in(epoch, &run.systems) + base_records,
                expected.records,
                "{run_name}: records of epoch {index}"
            );
        }
    }
}

/// Rule. Source: a count by hand on the stored files: in `gps_intp` the last rover epoch
/// has no base epoch left (C `src/postpos.c:276-283`, then no base record, 298-299;
/// without dynamics the extract has only the message `point pos error` in that epoch,
/// because `rtkpos` returns at `src/rtkpos.c:2379` before the test of the base records
/// at line 2412); in the other 19 runs every rover epoch has a base epoch.
#[test]
fn only_the_last_epoch_of_gps_intp_has_no_base_epoch() {
    for run_name in RTK_RUNS {
        let run = read_rtk_run(run_name);
        let last = run.rover.len() - 1;
        assert_eq!(run.pairs.len(), run.rover.len(), "{run_name}: pairs");
        for (index, pair) in run.pairs.iter().enumerate() {
            let expected_none = run_name == "gps_intp" && index == last;
            assert_eq!(
                pair.is_none(),
                expected_none,
                "{run_name}: pair of epoch {index}"
            );
        }
    }
}

/// The age text of one epoch, from the difference rover minus base. C stores the `double`
/// difference in a `float` field (`rtk->sol.age=dt;`, `src/rtkpos.c:2030`; `float age`,
/// `src/rtklib.h:934`) and prints it with `%6.2f` (`src/solution.c:1260`, the argument at
/// 1263). The test compares the text without the padding of `%6.2f`. Returns two texts of
/// the same difference: the first is made from the `f32` value (as C), the second from the
/// `f64` value.
fn age_text(run: &RtkRun, index: usize) -> (String, String) {
    let base = run.base_epoch(index).expect("base epoch");
    let dt = run.rover[index].time - base.time;
    (format!("{:.2}", f64::from(dt as f32)), format!("{dt:.2}"))
}

/// Rule: the age column of each of the 120 lines of `rtk_gps_kin.pos` equals the text of
/// the `f32` difference. Information (printed, not asserted): the number of lines where the
/// text of the `f64` difference differs. 7 epochs have a rover minus base time of 0.005 s.
/// With the time difference of the port (`Time - Time`) the `f64` value is above 0.005 on 4
/// of them and below on 3, so the `f64` text differs on 4 lines (measured by this test).
/// The `f32` value gives the text of the C file on all 120 lines.
#[test]
fn age_of_gps_kin_is_the_float_difference() {
    let run = read_rtk_run("gps_kin");
    let lines = parse_pos_lines(&read_rtk_run_file("gps_kin", ".pos"));
    assert_eq!(lines.len(), EPOCHS);
    assert_eq!(run.rover.len(), EPOCHS);
    let mut double_differences = 0;
    for (index, line) in lines.iter().enumerate() {
        let (float_text, double_text) = age_text(&run, index);
        assert_eq!(
            float_text,
            format!("{:.2}", line.age),
            "age of line {index}"
        );
        if double_text != float_text {
            double_differences += 1;
        }
    }
    println!("lines where the f64 age text differs from the f32 text: {double_differences}");
}

/// A time of the unit tests: `seconds` of the week 2000.
fn at(seconds: f64) -> Time {
    Time::from_gps_week(2000, 0.0).expect("time") + seconds
}

fn times(seconds: &[f64]) -> Vec<Time> {
    seconds.iter().map(|&s| at(s)).collect()
}

/// Rule. Source: C `src/postpos.c:284-296`: the base epoch is the closest one, and a tie
/// (`dt_next>dt` is false) moves forward.
#[test]
fn closest_base_epoch_moves_forward_on_a_tie() {
    let base = times(&[9.0, 11.0, 30.0]);
    assert_eq!(
        pair_base_epochs(&times(&[10.0]), &base, false),
        vec![Some(1)]
    );
}

/// Rule. Source: C `src/postpos.c:284-296`: the base index of the last epoch is kept and
/// moves forward only; the closest epoch of the three is found step by step.
#[test]
fn closest_base_epoch_picks_the_nearest_and_never_moves_back() {
    let base = times(&[0.0, 30.0, 60.0]);
    assert_eq!(
        pair_base_epochs(&times(&[1.0, 28.0, 59.0]), &base, false),
        vec![Some(0), Some(1), Some(2)]
    );
    // The list of rover times is not sorted on purpose (the harness asks for sorted lists):
    // "never moves back" can only be seen with it. The second rover time (1 s) is closer to
    // the first base epoch, but the index stays. C 286-295 gives the same: `iobsr` is only
    // set forward.
    assert_eq!(
        pair_base_epochs(&times(&[59.0, 1.0]), &base, false),
        vec![Some(2), Some(2)]
    );
    assert_eq!(
        pair_base_epochs(&times(&[59.0, 1.0]), &base, true),
        vec![Some(2), Some(2)]
    );
}

/// Rule. Source: C `src/postpos.c:275-300`: with no base record the epoch has none.
#[test]
fn empty_base_list_gives_no_pair() {
    let rover = times(&[1.0, 2.0]);
    assert_eq!(pair_base_epochs(&rover, &[], false), vec![None, None]);
    assert_eq!(pair_base_epochs(&rover, &[], true), vec![None, None]);
}

/// Rule. Source: C `src/postpos.c:280`: with time interpolation the first base epoch with
/// `timediff(base,rover)>-DTTOL` is taken, `DTTOL` = 0.025 s. A base epoch 0.02 s before the
/// rover is taken; one 0.03 s before is not (no base epoch is left).
#[test]
fn interpolation_takes_the_first_base_epoch_after_rover_minus_tolerance() {
    let base = times(&[100.0]);
    assert_eq!(
        pair_base_epochs(&times(&[100.02]), &base, true),
        vec![Some(0)]
    );
    assert_eq!(pair_base_epochs(&times(&[100.03]), &base, true), vec![None]);
}

/// Rule. Source: C `src/postpos.c:279-283`: the interpolation index moves forward past
/// earlier base epochs; when none is left the entry is `None`.
#[test]
fn interpolation_gives_no_pair_when_no_base_epoch_is_left() {
    assert_eq!(
        pair_base_epochs(&times(&[10.0, 20.0, 30.0]), &times(&[10.0, 20.0]), true),
        vec![Some(0), Some(1), None]
    );
}

/// Rule. Source: C `src/rtklib.h:130-136`: the bits of `pos1-navsys` in the order of the
/// bits; the stored option files have 1 (GPS) and 61 (GPS, GLONASS, Galileo, QZSS,
/// BeiDou).
#[test]
fn navsys_bits_give_the_systems_in_the_order_of_the_bits() {
    assert_eq!(navsys_systems(1), vec![System::Gps]);
    assert_eq!(
        navsys_systems(61),
        vec![
            System::Gps,
            System::Glonass,
            System::Galileo,
            System::Qzss,
            System::BeiDou
        ]
    );
    assert_eq!(
        navsys_systems(0x7f),
        vec![
            System::Gps,
            System::Sbas,
            System::Glonass,
            System::Galileo,
            System::Qzss,
            System::BeiDou,
            System::Navic
        ]
    );
    assert!(navsys_systems(0).is_empty());
}

/// The options of the engine for a stored run with the C defaults, with a check of each key of the
/// stored option file that a field stands for. The value of each key is the one that the C program
/// ran with; the field is named in the comment. These keys are read and give a field:
/// `pos1-posmode` (`mode`), `pos1-dynamics` (`dynamics`), `pos1-frequency` (`frequencies`),
/// `pos1-elmask` (`elevation_mask`), `pos2-aroutcnt` (`max_outage`), `pos2-maxage` (`max_age`),
/// `pos2-slipthres` (`slip_threshold_gf`), `pos2-rejphase` (`max_innovation_phase`), `pos2-rejcode`
/// (`max_innovation_code`), `pos2-niter` (`iterations`), `pos1-tropopt` (`troposphere`: `saas` is
/// `Model`, `est-ztd` is `Estimate`, `est-ztdgrad` is `EstimateGradient`), `pos1-ionoopt`
/// (`ionosphere`: `brdc` is `Off`, `est-stec` is `Estimate`, `dual-freq` is `IonoFree`) and
/// `out-outsingle` (`output_single`), `misc-timeinterp` (`interpolate_base`: `on` or `off`) and
/// `pos2-baselen` with `pos2-basesig` (`baseline`: a `pos2-baselen` of `0` is `None`, any other
/// text is `Some` of the length and the sigma as numbers; C reads both, `src/options.c:122-123`,
/// and makes a row only for a length above 0, `src/rtkpos.c:1431`). Any other text of the keys with
/// a fixed set of words panics. The keys asserted below have the value that the default of
/// `RtkOptions` stands for, except `pos1-soltype` (forward) and `pos2-armode` (off), which have no
/// field (the engine runs forward and has no ambiguity resolution). `systems` is `RtkRun::systems`
/// (`pos1-navsys`, read by `read_rtk_run`). `pos1-frequency` `l1+l2+l5` is 3 (C
/// `src/options.c:46`), and `pos2-dopthres` is `slip_threshold_doppler`: `None` for a value of 0 or
/// below, because C skips the Doppler test then (`src/rtkpos.c:762`), else `Some` of the value. The
/// other keys of the file are not checked here.
fn pair_options(run: &RtkRun) -> RtkOptions {
    let conf = |key: &str| conf_value(&run.conf, key).trim();
    let number = |key: &str| -> f64 {
        conf(key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} {:?} is not a number", conf(key)))
    };
    let flag = |key: &str| match conf(key) {
        "on" => true,
        "off" => false,
        other => panic!("{key} {other:?}"),
    };
    let mode = match conf("pos1-posmode") {
        "kinematic" => RtkMode::Kinematic,
        "static" => RtkMode::Static,
        other => panic!("pos1-posmode {other:?}"),
    };
    let troposphere = match conf("pos1-tropopt") {
        "saas" => RtkTroposphere::Model,
        "est-ztd" => RtkTroposphere::Estimate,
        "est-ztdgrad" => RtkTroposphere::EstimateGradient,
        other => panic!("pos1-tropopt {other:?}"),
    };
    let ionosphere = match conf("pos1-ionoopt") {
        "brdc" => RtkIonosphere::Off,
        "est-stec" => RtkIonosphere::Estimate,
        "dual-freq" => RtkIonosphere::IonoFree,
        other => panic!("pos1-ionoopt {other:?}"),
    };
    let frequencies = match conf("pos1-frequency") {
        "l1" => 1,
        "l1+l2" => 2,
        "l1+l2+l5" => 3, // C `src/options.c:46`
        other => panic!("pos1-frequency {other:?}"),
    };
    // the same bits as the default of `SppOptions::default` (`spp/options.rs`): degrees to radians
    let elevation_mask = number("pos1-elmask").to_radians();
    let count = |key: &str| -> u32 {
        conf(key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} {:?} is not a count", conf(key)))
    };
    assert_eq!(conf("pos1-soltype"), "forward"); // the engine runs forward
    assert_eq!(conf("pos1-posopt5"), "off"); // raim
    assert_eq!(conf("pos2-armode"), "off"); // no ambiguity resolution
    assert_eq!(conf("pos2-arthres1"), "0.25"); // acceleration_variance_limit
    assert_eq!(conf("pos2-arlockcnt"), "0"); // min_lock
    for key in [
        "stats-eratio1",
        "stats-eratio2",
        "stats-eratio5",
        "stats-eratio6",
    ] {
        assert_eq!(conf(key), "300"); // error_ratio
    }
    assert_eq!(conf("stats-errphase"), "0.003"); // phase_error
    assert_eq!(conf("stats-errphaseel"), "0.003"); // phase_error_elevation
    assert_eq!(conf("stats-errphasebl"), "0"); // phase_error_baseline
    assert_eq!(conf("stats-snrmax"), "52"); // snr_max
    assert_eq!(conf("stats-errsnr"), "0"); // snr_error
    assert_eq!(conf("stats-stdbias"), "30"); // bias_std
    assert_eq!(conf("stats-stdiono"), "0.03"); // ionosphere_std
    assert_eq!(conf("stats-stdtrop"), "0.3"); // troposphere_std
    assert_eq!(conf("stats-prnaccelh"), "0.1"); // acceleration_noise_horizontal
    assert_eq!(conf("stats-prnaccelv"), "0.01"); // acceleration_noise_vertical
    assert_eq!(conf("stats-prnbias"), "0.0001"); // bias_noise
    assert_eq!(conf("stats-prniono"), "0.001"); // ionosphere_noise
    assert_eq!(conf("stats-prntrop"), "0.0001"); // troposphere_noise
    assert_eq!(conf("stats-clkstab"), "5e-12"); // clock_stability
    let mut options = RtkOptions::default();
    options.systems = run.systems.clone();
    options.mode = mode;
    options.dynamics = flag("pos1-dynamics");
    options.frequencies = frequencies;
    options.troposphere = troposphere;
    options.ionosphere = ionosphere;
    options.elevation_mask = elevation_mask;
    options.max_outage = count("pos2-aroutcnt");
    options.max_age = number("pos2-maxage");
    options.slip_threshold_gf = Some(number("pos2-slipthres"));
    // C skips the Doppler test when `thresdop<=0` (`src/rtkpos.c:762`)
    options.slip_threshold_doppler = Some(number("pos2-dopthres")).filter(|v| *v > 0.0);
    options.max_innovation_phase = number("pos2-rejphase");
    options.max_innovation_code = number("pos2-rejcode");
    options.iterations = count("pos2-niter");
    options.output_single = flag("out-outsingle");
    options.interpolate_base = flag("misc-timeinterp");
    options.baseline = (conf("pos2-baselen") != "0")
        .then(|| BaselineConstraint::new(number("pos2-baselen"), number("pos2-basesig")));
    options
}

/// The number of events of the kinds that the stored trace extract counts: point position
/// errors, rejected outliers, large residuals, position resets, outage resets, ages of
/// differential, geometry-free slips, loss-of-lock slips and Doppler slips, in this order of
/// the 9 slots.
fn event_counts(events: &[RtkEvent], counts: &mut [usize; 9]) {
    for event in events {
        let index = match event {
            RtkEvent::PointPositionFailed { .. } => 0,
            RtkEvent::OutlierRejected { .. } => 1,
            RtkEvent::LargeResidual { .. } => 2,
            RtkEvent::PositionReset { .. } => 3,
            RtkEvent::OutageReset { .. } => 4,
            RtkEvent::AgeOfDifferential { .. } => 5,
            RtkEvent::SlipGeometryFree { .. } => 6,
            RtkEvent::SlipLossOfLock { .. } => 7,
            RtkEvent::SlipDoppler { .. } => 8,
            _ => continue,
        };
        counts[index] += 1;
    }
}

/// A column of the comparison: its name and the difference of one line.
type Column = (&'static str, fn(&PosDifference) -> f64);

/// What the engine gave for each epoch of a run.
struct Outcome {
    results: Vec<Result<Solution, Error>>,
    /// The events of each call.
    events: Vec<Vec<RtkEvent>>,
    /// The event counts of the whole run, see [`event_counts`].
    counts: [usize; 9],
}

/// Runs a new engine over the rover epochs of a run, each with its paired base epoch.
fn run_engine(run: &RtkRun, options: RtkOptions) -> Outcome {
    let mut rtk = Rtk::new(options).expect("valid options");
    let mut outcome = Outcome {
        results: Vec::new(),
        events: Vec::new(),
        counts: [0; 9],
    };
    for (index, epoch) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        outcome
            .results
            .push(rtk.solve(epoch, &base, &run.base_position, &run.nav));
        event_counts(rtk.events(), &mut outcome.counts);
        outcome.events.push(rtk.events().to_vec());
    }
    outcome
}

/// The counts of the C trace extract of a run, in the order of [`event_counts`].
fn trace_counts(trace: &[RtkTraceEpoch]) -> [usize; 9] {
    let mut counts = [0; 9];
    for line in trace.iter().flat_map(|epoch| &epoch.lines) {
        let index = match line {
            RtkTraceLine::Message {
                message: RtkMessage::PointPositionError(_),
                ..
            } => 0,
            RtkTraceLine::Message {
                message: RtkMessage::OutlierRejected { .. },
                ..
            } => 1,
            RtkTraceLine::Message {
                message: RtkMessage::LargeResidual { .. },
                ..
            } => 2,
            RtkTraceLine::PositionReset { .. } => 3,
            RtkTraceLine::OutageReset { .. } => 4,
            RtkTraceLine::Message {
                message: RtkMessage::AgeOfDifferentialError { .. },
                ..
            } => 5,
            RtkTraceLine::Message {
                message: RtkMessage::SlipGeometryFree { .. },
                ..
            } => 6,
            RtkTraceLine::Message {
                message: RtkMessage::SlipForward { .. },
                ..
            } => 7,
            RtkTraceLine::Message {
                message: RtkMessage::SlipDoppler { .. },
                ..
            } => 8,
            _ => continue,
        };
        counts[index] += 1;
    }
    counts
}

/// The message `point pos error` of each epoch of the C trace extract, `None` for an epoch
/// without it.
fn point_errors(trace: &[RtkTraceEpoch]) -> Vec<Option<PointErrorMessage>> {
    trace
        .iter()
        .map(|epoch| {
            epoch.lines.iter().find_map(|line| match line {
                RtkTraceLine::Message {
                    message: RtkMessage::PointPositionError(message),
                    ..
                } => Some(message.clone()),
                _ => None,
            })
        })
        .collect()
}

/// The columns of the comparison.
const COLUMNS: [Column; 10] = [
    ("time", |d| d.time),
    ("north", |d| d.position[0]),
    ("east", |d| d.position[1]),
    ("up", |d| d.position[2]),
    ("sdn", |d| d.deviations[0]),
    ("sde", |d| d.deviations[1]),
    ("sdu", |d| d.deviations[2]),
    ("sdne", |d| d.deviations[3]),
    ("sdeu", |d| d.deviations[4]),
    ("sdun", |d| d.deviations[5]),
];

/// Prints the information of a run: the largest difference of each column and its epoch (over
/// the epochs in `differences`, given with their epoch index), and the event counts of the
/// engine and of C.
fn print_information(
    name: &str,
    differences: &[(usize, PosDifference)],
    counts: [usize; 9],
    c_counts: [usize; 9],
) {
    for (column, get) in COLUMNS {
        let (at, value) =
            differences
                .iter()
                .map(|(epoch, d)| (*epoch, get(d)))
                .fold(
                    (0, 0.0),
                    |best, item| if item.1 > best.1 { item } else { best },
                );
        println!("{name}: largest difference of {column}: {value:.3e} at epoch {at}");
    }
    println!(
        "{name}: events (point position error, outlier rejected, large residual, position \
         reset, outage reset, age of differential, geometry-free slip, loss-of-lock slip, \
         Doppler slip): port {counts:?}, C {c_counts:?}"
    );
}

/// Rule RT: whether `check_whole_c_text` asserts the whole C text. True only on the host of the
/// stored C output (`common::STORED_OUTPUT_HOST`, macOS on ARM64) in a build without debug
/// assertions. The equal text comes from the optimization: from opt-level 1 LLVM joins `sin` and
/// `cos` of one angle into one call of `__sincos_stret`, as the `-O2` build of the C program does.
/// A test cannot read the opt-level, so it reads `debug_assertions`: Cargo turns them off with
/// `--release` and on without it, and no `Cargo.toml` of this workspace changes a profile. Measured
/// with macOS 27.0.1, stable 1.100.1, release build: every solution line of the 18 runs that no
/// known difference reaches, 2072 lines. K10 of `rtklib2_formats::pos` (the port keeps the
/// covariance as `f64`, C as `float`) could change a last digit of a deviation; on these runs it
/// changes none.
const WHOLE_C_TEXT_RULE: bool = common::STORED_OUTPUT_HOST && !cfg!(debug_assertions);

/// A stored run that a known difference reaches: rule RT is not applied to it (the number of
/// lines with the whole C text is only printed), and the position and the six deviations are
/// held as the entry says. The C files of the run stay the base line.
struct KnownDifferenceRun {
    /// The name of the run.
    run: &'static str,
    /// The label of the known difference, defined in the module documentation of
    /// `rtklib2_core::rtk`.
    label: &'static str,
    /// The bound of each position axis (m).
    position_bound: f64,
    /// Whether the six deviations are a rule (within the bound of the test) or information.
    deviations_are_a_rule: bool,
}

/// The bound of each position axis of `gps_iflc` (m): 0.15 m, 1.6 times the largest axis
/// difference from C, 0.0934 m (north, first epoch; measured, debug and release build on macOS
/// ARM64, C as the base line). The bound leaves room for a small change of the filter. The
/// other differences of this run: 0.0320 m east and 0.0364 m up at most, 0.00037 m at the last
/// epoch, and at most 0.74 m in the deviations.
const IONOSPHERE_FREE_POSITION_BOUND: f64 = 0.15;

/// The runs that a known difference reaches. `multi_dop`: known difference KD-RK8 of the module
/// documentation of `rtklib2_core::rtk` (the reference satellite) changes digits of the
/// deviations, not the position. `gps_iflc`: known differences KD-RK11 (the variance factor of
/// the ionosphere-free combination) and KD-RK16 (the unit of the bias options with it) of the
/// same documentation change the weights and the bias variances, so the position moves from C
/// by up to `IONOSPHERE_FREE_POSITION_BOUND` and the deviations are information.
const KNOWN_DIFFERENCE_RUNS: [KnownDifferenceRun; 2] = [
    KnownDifferenceRun {
        run: "multi_dop",
        label: "KD-RK8",
        position_bound: POSITION_BOUND,
        deviations_are_a_rule: true,
    },
    KnownDifferenceRun {
        run: "gps_iflc",
        label: "KD-RK11 and KD-RK16",
        position_bound: IONOSPHERE_FREE_POSITION_BOUND,
        deviations_are_a_rule: false,
    },
];

/// The entry of [`KNOWN_DIFFERENCE_RUNS`] for the run `name`.
fn known_difference(name: &str) -> Option<&'static KnownDifferenceRun> {
    KNOWN_DIFFERENCE_RUNS.iter().find(|entry| entry.run == name)
}

/// Information (S-R21) on every build and target: prints the number of stored solution lines
/// of the `.pos` file of `name` whose whole text equals the `PosWriter` text of the `Ok`
/// solutions, in order (helper `pos_solution_lines`); the header lines (`%`) are not compared.
/// Rule RT when `WHOLE_C_TEXT_RULE` is true: the number of lines is equal (the panic names the run
/// and both numbers) and every line is equal (the panic names the run, the first line that
/// differs, both texts and the printed number). A run of `KNOWN_DIFFERENCE_RUNS` gets a line
/// with the label of its known difference instead, and nothing is asserted. A debug build does
/// not give the C text (every line in only 3 of the 20 runs, macOS ARM64), so there the number
/// is not a rule.
fn check_whole_c_text(name: &str, solutions: &[&Solution]) {
    let text = read_rtk_run_file(name, ".pos");
    let stored = pos_solution_text_lines(&text);
    let written = pos_solution_lines(solutions);
    let equal = written
        .iter()
        .zip(&stored)
        .filter(|(a, b)| a.as_str() == **b)
        .count();
    println!(
        "{name}: .pos lines with the whole C text (information, S-R21): {equal} of {}",
        stored.len()
    );
    if let Some(KnownDifferenceRun { label, .. }) = known_difference(name) {
        println!(
            "{name}: rule RT not applied (known difference {label} of the module documentation \
             of `rtklib2_core::rtk`)"
        );
        return;
    }
    if !WHOLE_C_TEXT_RULE {
        return;
    }
    if written.len() != stored.len() {
        panic!(
            "{name}: rule RT: number of solution lines: port {}, C {}",
            written.len(),
            stored.len()
        );
    }
    let first = written
        .iter()
        .zip(&stored)
        .position(|(a, b)| a.as_str() != *b);
    if let Some(index) = first {
        panic!(
            "{name}: rule RT: line {index} (from 0) differs: port {:?}, C {:?}; {equal} of {}",
            written[index],
            stored[index],
            stored.len()
        );
    }
}

/// The rules of a pair of rover and base epochs of a stored run. Source: the stored
/// `.pos` file, its trace extract and its option file of the run.
///
/// 1. Without dynamics (C `src/rtkpos.c:2377`) an epoch with a `point pos error` message of
///    the trace gives `Err(BadGeometry)` with the GDOP of the message at one decimal, and
///    the events have `PointPositionFailed`; every other epoch gives `Ok`. With dynamics every
///    epoch gives `Ok`, and an epoch with the message has the event. The number of `Ok`
///    epochs equals the number of lines of the `.pos` file.
/// 2. Each `Ok` epoch is compared with the next line: week, Q, ns, age text and ratio.
/// 3. Time, position and the six deviations are within `TIME_BOUND`, `POSITION_BOUND` and
///    `deviation_bound`. A run of `KNOWN_DIFFERENCE_RUNS` has the position bound of its entry,
///    and its deviations are information when its entry says so.
/// 4. Rule RT (module doc): on macOS on ARM64 in a release build every line is the whole C text
///    (`check_whole_c_text`), not for a run of `KNOWN_DIFFERENCE_RUNS`.
///
/// Information (printed): the largest difference of each column with its epoch and the event
/// counts of the port and of C; for a run of `KNOWN_DIFFERENCE_RUNS` also the position
/// difference at the last epoch.
fn check_pair_run(name: &str, deviation_bound: f64) {
    let known = known_difference(name);
    let position_bound = known.map_or(POSITION_BOUND, |entry| entry.position_bound);
    let deviation_bound = match known {
        Some(entry) if !entry.deviations_are_a_rule => DEVIATIONS_AS_INFORMATION,
        _ => deviation_bound,
    };
    let run = read_rtk_run(name);
    let lines = parse_pos_lines(&read_rtk_run_file(name, ".pos"));
    let trace = parse_rtk_trace_extract(&read_rtk_run_file(name, "_trace.txt"));
    assert_eq!(trace.len(), EPOCHS);
    assert_eq!(run.rover.len(), EPOCHS);
    let options = pair_options(&run);
    let dynamics = options.dynamics;
    let outcome = run_engine(&run, options);
    let errors = point_errors(&trace);
    let mut next_line = 0;
    let mut differences = Vec::new();
    let mut largest = Largest::default();
    for (index, (result, expected)) in outcome.results.iter().zip(&errors).enumerate() {
        let failed = outcome.events[index]
            .iter()
            .any(|event| matches!(event, RtkEvent::PointPositionFailed { .. }));
        assert_eq!(failed, expected.is_some(), "{name}: epoch {index}: event");
        match (result, expected) {
            (
                Err(Error::BadGeometry { gdop: Some(got) }),
                Some(PointErrorMessage::GdopError { gdop, .. }),
            ) if !dynamics => {
                assert_eq!(
                    format!("{got:.1}"),
                    format!("{gdop:.1}"),
                    "{name}: epoch {index}: gdop"
                );
            }
            (Ok(solution), _) if dynamics || expected.is_none() => {
                let line = lines
                    .get(next_line)
                    .unwrap_or_else(|| panic!("{name}: epoch {index}: no line is left"));
                next_line += 1;
                let d = assert_rtk_pos_line(
                    &format!("{name}: "),
                    index,
                    solution,
                    line,
                    &mut largest,
                    position_bound,
                    deviation_bound,
                );
                differences.push((index, d));
            }
            _ => panic!("{name}: epoch {index}: {result:?} where C has {expected:?}"),
        }
    }
    assert_eq!(next_line, lines.len(), "{name}: lines of the .pos file");
    print_information(name, &differences, outcome.counts, trace_counts(&trace));
    print_largest(&largest);
    if let (Some(_), Some((index, last))) = (known, differences.last()) {
        println!(
            "{name}: position difference north, east, up at the last epoch (information), epoch \
             {index}: {:.3e} {:.3e} {:.3e} m",
            last.position[0], last.position[1], last.position[2]
        );
    }
    let oks: Vec<&Solution> = outcome.results.iter().flatten().collect();
    check_whole_c_text(name, &oks);
}

/// Rule (see [`check_pair_run`]) and information: the run `gps_nodyn` (kinematic, no
/// dynamics): 115 `Ok` epochs and 5 `Err` epochs of C. The bound of the deviations is
/// `RTK_KINEMATIC_DEVIATION_BOUND`.
#[test]
fn rtk_gps_nodyn_agrees_with_the_c_program() {
    check_pair_run("gps_nodyn", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// Rule (see [`check_pair_run`]) and information: the run `gps_static` (static, with dynamics
/// on): 120 `Ok` epochs, the 5 epochs of the message have the event. The bound of the
/// deviations is `DEVIATION_BOUND`.
#[test]
fn rtk_gps_static_agrees_with_the_c_program() {
    check_pair_run("gps_static", DEVIATION_BOUND);
}

/// The run `gps_l1` (kinematic, no dynamics, frequency `l1` (one frequency)): 115 `Ok` epochs (all
/// Q2) and 5 `Err` epochs of C; 1 outage reset. The rules and the information are those of
/// [`check_pair_run`]; the bound of the deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source: the
/// stored `rtk_gps_l1.pos` (115 lines, all Q2), its trace extract (5 "point pos error", 1 outage
/// line) and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_l1_agrees_with_the_c_program() {
    check_pair_run("gps_l1", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_age` (kinematic, no dynamics, `pos2-maxage` 0.005, `out-outsingle` on): 115 `Ok`
/// epochs (73 Q2 and 42 Q5, the single point solution of C 2402-2404 after the age error of C
/// 2030-2034) and 5 `Err` epochs of C. The rules and the information are those of
/// [`check_pair_run`]; the bound of the deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source: the
/// stored `rtk_gps_age.pos` (115 lines), its trace extract (42 messages "age of differential
/// error", 5 "point pos error") and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_age_agrees_with_the_c_program() {
    check_pair_run("gps_age", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_outage` (kinematic, no dynamics, `pos2-aroutcnt` 2): 115 `Ok` epochs (Q2) and 5
/// `Err` epochs of C; 2 outage resets. The rules and the information are those of
/// [`check_pair_run`]; the bound of the deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source:
/// the stored `rtk_gps_outage.pos` (115 lines), its trace extract (5 "point pos error", 2 outage
/// lines) and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_outage_agrees_with_the_c_program() {
    check_pair_run("gps_outage", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_reject` (kinematic, no dynamics, `pos2-rejphase` 0.02, `pos2-rejcode` 2): 115
/// `Ok` epochs (37 Q2 and 78 Q4, C 2128-2135) and 5 `Err` epochs of C. The rules and the
/// information are those of [`check_pair_run`]; the bound of the deviations is `DEVIATION_BOUND`.
/// Source: the stored `rtk_gps_reject.pos` (115 lines), its trace extract (1751 "outlier
/// rejected" and 160 "large residual" messages) and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_reject_agrees_with_the_c_program() {
    check_pair_run("gps_reject", DEVIATION_BOUND);
}

/// The run `gps_gf` (kinematic, no dynamics, `pos2-slipthres` 0.01): 115 `Ok` epochs (Q2) and 5
/// `Err` epochs of C; 28 geometry-free slips. The rules and the information are those of
/// [`check_pair_run`]; the bound of the deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source:
/// the stored `rtk_gps_gf.pos` (115 lines), its trace extract (28 "GF jump" messages, 5 "point
/// pos error") and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_gf_agrees_with_the_c_program() {
    check_pair_run("gps_gf", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_mask` (kinematic, no dynamics, `pos1-elmask` 30): 92 `Ok` epochs (Q2) and 28
/// `Err` epochs of C (all "gdop error"). The rules and the information are those of
/// [`check_pair_run`]; the bound of the deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source:
/// the stored `rtk_gps_mask.pos` (92 lines), its trace extract (28 "point pos error", all "gdop
/// error") and its option file (`commands.txt`, section 14).
#[test]
fn rtk_gps_mask_agrees_with_the_c_program() {
    check_pair_run("gps_mask", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_niter` (kinematic, no dynamics, `pos2-niter` 3): 115 `Ok` epochs (Q2) and 5 `Err`
/// epochs of C. The rules and the information are those of [`check_pair_run`]; the bound of the
/// deviations is `RTK_KINEMATIC_DEVIATION_BOUND`. Source: the stored `rtk_gps_niter.pos` (115
/// lines), its trace extract (5 "point pos error") and its option file (`commands.txt`, section
/// 14).
#[test]
fn rtk_gps_niter_agrees_with_the_c_program() {
    check_pair_run("gps_niter", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_iono` (kinematic, no dynamics, `pos1-ionoopt` `est-stec`:
/// `RtkIonosphere::Estimate`): 115 `Ok` epochs (Q2) and 5 `Err` epochs of C; 2 outage resets; its
/// trace extract has the `3 sat=` lines (filter B). The rules and the information are those of
/// [`check_pair_run`]. Source: the stored `rtk_gps_iono.pos` (115 lines), its trace extract (5
/// "point pos error", 2 "3 udbias" lines) and its option file (`commands.txt`, section 14, run
/// `rtk_gps_iono`). The six deviations are a rule, within `RTK_KINEMATIC_DEVIATION_BOUND`. D, the
/// largest of the six deviation differences, is 8.460e-5 in the debug build, 4.999e-5 in the
/// release build, 8.859e-5 in the debug build with the probe (each diagonal value of `R` times
/// `1 + 2^-52`) and 8.791e-5 in the release build with the probe (macOS ARM64); D is not above half
/// the bound (5.0e-4) in any of the four builds.
#[test]
fn rtk_gps_iono_agrees_with_the_c_program() {
    check_pair_run("gps_iono", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_ztd` (kinematic, no dynamics, `pos1-tropopt` `est-ztd`:
/// `RtkTroposphere::Estimate`): 115 `Ok` epochs (Q2) and 5 `Err` epochs of C; 2 outage resets, no
/// `3 sat=` line (filter A). The rules and the information are those of [`check_pair_run`].
/// Source: the stored `rtk_gps_ztd.pos` (115 lines), its trace extract (5 "point pos error") and
/// its option file (`commands.txt`, section 14, run `rtk_gps_ztd`). The six deviations are a
/// rule, within `RTK_KINEMATIC_DEVIATION_BOUND`. D, the largest of the six deviation differences,
/// is 1.346e-4 in the debug build, 4.997e-5 in the release build, 8.762e-5 in the debug build
/// with the probe (each diagonal value of `R` times `1 + 2^-52`) and 1.079e-4 in the release
/// build with the probe (macOS ARM64); D is not above half the bound (5.0e-4) in any of the four
/// builds.
#[test]
fn rtk_gps_ztd_agrees_with_the_c_program() {
    check_pair_run("gps_ztd", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_ztdgrad` (kinematic, no dynamics, `pos1-tropopt` `est-ztdgrad`:
/// `RtkTroposphere::EstimateGradient`): 115 `Ok` epochs (Q2) and 5 `Err` epochs of C; 2 outage
/// resets, no `3 sat=` line (filter A). The rules and the information are those of
/// [`check_pair_run`]. Source: the stored `rtk_gps_ztdgrad.pos` (115 lines), its trace extract (5
/// "point pos error") and its option file (`commands.txt`, section 14, run `rtk_gps_ztdgrad`).
/// The six deviations are a rule, within `RTK_KINEMATIC_DEVIATION_BOUND`. D, the largest of the
/// six deviation differences, is 1.682e-4 in the debug build, 5.000e-5 in the release build,
/// 1.838e-4 in the debug build with the probe (each diagonal value of `R` times `1 + 2^-52`) and
/// 1.430e-4 in the release build with the probe (macOS ARM64); D is not above half the bound
/// (5.0e-4) in any of the four builds.
#[test]
fn rtk_gps_ztdgrad_agrees_with_the_c_program() {
    check_pair_run("gps_ztdgrad", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_iflc` (kinematic, no dynamics, `pos1-ionoopt` `dual-freq`:
/// `RtkIonosphere::IonoFree`): 115 `Ok` epochs (Q2) and 5 `Err` epochs of C; 1 outage reset; its
/// trace extract has the `3 sat=` lines (filter B, the `Filter:` line of `rtk_gps_iflc` in
/// `commands.txt`). Source: the stored `rtk_gps_iflc.pos` (115 lines), its trace extract (5
/// "point pos error", 1 "3 udbias" line) and its option file (`commands.txt`, section 14, run
/// `rtk_gps_iflc`). Known differences KD-RK11 and KD-RK16 of the module documentation of
/// `rtklib2_core::rtk` (the variance factor of the ionosphere-free combination and the unit of
/// the bias options with it) reach this run, and the stored C files stay its base line. Rules:
/// the epochs (`Ok` and `Err` as C), week, time, Q, ns, age text and ratio of C, and each
/// position axis within `IONOSPHERE_FREE_POSITION_BOUND` of the C line (`KNOWN_DIFFERENCE_RUNS`;
/// measured, the largest axis difference is 0.0934 m). The six deviations are information, and
/// so is every number of the status and trace checks that depends on the weights or the bias
/// variances (see `STATUS_INFORMATION` and `TRACE_INFORMATION`), except the start variance of a
/// bias, which `rtk_double_differences_agree_with_the_c_trace` holds in cycles
/// (`START_VARIANCE_RUN`). Rule RT is not applied. The test proves the C epochs, Q, ns, age and
/// ratio and a position within 0.15 m of C; it proves no accuracy.
#[test]
fn rtk_gps_iflc_has_the_c_epochs_and_a_bounded_difference() {
    check_pair_run("gps_iflc", DEVIATIONS_AS_INFORMATION);
}

/// The run `gps_intp` (kinematic, no dynamics, `misc-timeinterp` on, `pos2-maxage` 60, base file
/// of 60 s): the base residuals are interpolated to the rover time (C `intpres`,
/// `src/rtkpos.c:1450-1503`). 115 `Ok` epochs (Q2) and 5 `Err` epochs of C, and the last epoch
/// has no base epoch (it ends at the message "point pos error"); 2 outage resets; its trace
/// extract has no `3 sat=` lines (filter A, the `Filter:` line of `rtk_gps_intp` in
/// `commands.txt`). The rules and the information are those of [`check_pair_run`], with the age
/// text (C 2030, 1502). The six deviations are a rule, within `RTK_KINEMATIC_DEVIATION_BOUND`. D,
/// the largest of the six deviation differences, is 1.201e-4 in the debug build, 4.985e-5 in the
/// release build, 1.293e-4 in the debug build with the probe (each diagonal value of `R` times
/// `1 + 2^-52`) and 1.051e-4 in the release build with the probe (macOS ARM64); D is not above
/// half the bound (5.0e-4) in any of the four builds. Source: the stored `rtk_gps_intp.pos` (115
/// lines), its trace extract (5 "point pos error", 2 "3 udbias" lines) and its option file
/// (`commands.txt`, section 14).
#[test]
fn rtk_gps_intp_agrees_with_the_c_program() {
    check_pair_run("gps_intp", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `gps_baselen` (kinematic, no dynamics, `pos2-baselen` 3335.4252 m, `pos2-basesig`
/// 0.01 m): the baseline length constraint (C `constbl`, `src/rtkpos.c:1118-1156`) is a row of
/// each pass. 115 `Ok` epochs (Q2) and 5 `Err` epochs of C; 2 outage resets; its trace extract
/// has the `3 sat=` and `3 constbl` lines (filter C, the `Filter:` line of `rtk_gps_baselen` in
/// `commands.txt`). The rules and the information are those of [`check_pair_run`], but the six
/// deviations are information (`DEVIATIONS_AS_INFORMATION`). D, the largest of the six deviation
/// differences, is 1.617e-3 in the debug build (sdne, epoch 114), 4.994e-5 in the release build,
/// 9.824e-4 in the debug build with the probe (each diagonal value of `R` times `1 + 2^-52`) and
/// 1.069e-3 in the release build with the probe (macOS ARM64); D is above the bound (1.0e-3) in
/// two of the four builds. The release build, whose sine and cosine have the bits of the C
/// program, gives the whole C text in 115 of 115 lines. A reading of the size (not measured):
/// every epoch starts the position with the variance 900 m2 (C `VAR_POS`, lines 66 and 509), and
/// one update with the row (variance 1e-4 m2) brings the horizontal variances to about 5e-5 m2,
/// about two orders below `gps_nodyn`; the update subtracts numbers that agree in about seven
/// digits, so a change in the last bit of an input moves the deviations by up to about 1.6e-3 m.
/// Source: the stored `rtk_gps_baselen.pos` (115 lines), its trace extract and its option file
/// (`commands.txt`, section 14).
#[test]
fn rtk_gps_baselen_agrees_with_the_c_program() {
    check_pair_run("gps_baselen", DEVIATIONS_AS_INFORMATION);
}

/// The run `multi_kin` (kinematic, no dynamics, the five systems GPS, GLONASS, Galileo, QZSS and
/// BeiDou with `pos1-navsys` 61, station STR1 as rover and STR2 as base, frequency `l1+l2`): 120
/// `Ok` epochs (Q2), no `Err` epoch; its trace extract has the `3 sat=` lines (filter B, the
/// `Filter:` line of `rtk_multi_kin` in `commands.txt`): 3 large residuals, 21 outage resets, 4
/// geometry-free slips and 9 loss-of-lock slips. The rules and the information are those of
/// [`check_pair_run`], but the six deviations are information (`DEVIATIONS_AS_INFORMATION`): the
/// run is not sound (the counts (a) and (b) of `commands.txt`, paragraph "Soundness", are 1 and
/// 5), so the covariance that C prints is not a covariance. Source: the stored
/// `rtk_multi_kin.pos` (120 lines, all Q2), its trace extract and its option file
/// (`commands.txt`, section 14).
#[test]
fn rtk_multi_kin_agrees_with_the_c_program() {
    check_pair_run("multi_kin", DEVIATIONS_AS_INFORMATION);
}

/// The run `multi_static` (static mode with dynamics on, the five systems, STR1 as rover and STR2
/// as base): 120 `Ok` epochs (Q2); its trace extract has no `3 sat=` line (filter A, the
/// `Filter:` line of `rtk_multi_static` in `commands.txt`): 3 large residuals, 21 outage resets,
/// 4 geometry-free slips and 9 loss-of-lock slips. The rules and the information are those of
/// [`check_pair_run`]. The six deviations are a rule, within `DEVIATION_BOUND`, as for
/// `gps_static`: the run is sound (the counts (a) and (b) are 0 and 0) and static; a change of
/// one unit in the last place of an input moved the deviations by at most 5.0e-5 (information).
/// Source: the stored `rtk_multi_static.pos` (120 lines, all Q2), its trace extract and its
/// option file (`commands.txt`, section 14).
#[test]
fn rtk_multi_static_agrees_with_the_c_program() {
    check_pair_run("multi_static", DEVIATION_BOUND);
}

/// The run `multi_dop` (kinematic, no dynamics, the five systems, `pos2-dopthres` 1.0:
/// `slip_threshold_doppler` is `Some(1.0)`): 120 `Ok` epochs (Q2) and no "point pos error" line;
/// its trace extract has no `3 sat=` line (filter A, the `Filter:` line of `rtk_multi_dop` in
/// `commands.txt`): 21 outage resets, 9 loss-of-lock slips and 5142 Doppler slips (all rcv=1).
/// The rules and the information are those of [`check_pair_run`]. The six deviations are a rule,
/// within `RTK_KINEMATIC_DEVIATION_BOUND`: the run is sound (the counts (a) and (b) of
/// `commands.txt`, paragraph "Soundness", are 0 and 0), and a change of each diagonal value of
/// `R` by one unit in the last place moved the deviations by at most 7.1e-4 (sdne), less than the
/// bound. With the reference rule of KD-RK8 the largest deviation difference from C is 4.4e-4
/// (sdne, epoch 67; macOS ARM64, release build). Rule RT is not applied to this run: known
/// difference KD-RK8 of the module documentation of `rtklib2_core::rtk` (the reference satellite)
/// changes some deviation digits. The week, Q, ns, age text and ratio stay rules, as does the
/// position within its bound: while the outlier test keeps the same rows (this run has no outlier
/// and no large residual, as C), the float position does not depend on the choice of the
/// reference satellite (a change of it is a linear map of the same single differences with their
/// covariance); the residuals, the outlier and post-fit tests of single rows and the last bits
/// can change. The deviations stay within the bound. Source: the stored `rtk_multi_dop.pos` (120
/// lines, all Q2), its trace extract and its option file (`commands.txt`, section 14).
#[test]
fn rtk_multi_dop_agrees_with_the_c_program() {
    check_pair_run("multi_dop", RTK_KINEMATIC_DEVIATION_BOUND);
}

/// The run `multi_l3` (kinematic, no dynamics, the five systems, `pos1-frequency` `l1+l2+l5`:
/// `frequencies` 3): 120 `Ok` epochs (Q2); its trace extract has no `3 sat=` line (filter A,
/// the `Filter:` line of `rtk_multi_l3` in `commands.txt`): 3 large residuals, 27 outage
/// resets, 8 geometry-free slips and 11 loss-of-lock slips. The rules and the information are
/// those of [`check_pair_run`], but the six deviations are information
/// (`DEVIATIONS_AS_INFORMATION`): the run is not sound (the counts (a) and (b) are 9 and 16).
/// Source: the stored `rtk_multi_l3.pos` (120 lines, all Q2), its trace extract and its option
/// file (`commands.txt`, section 14).
#[test]
fn rtk_multi_l3_agrees_with_the_c_program() {
    check_pair_run("multi_l3", DEVIATIONS_AS_INFORMATION);
}

/// Source: the 120 lines of the stored `rtk_gps_kin.pos` (kinematic, dynamics on), and the first
/// epoch of `rtk_gps_kin.pos.stat` and of `rtk_gps_kin_trace.txt`. Rules: epoch 0 is `Ok` and its
/// line passes the checks of `check_pair_run` with `DEVIATION_BOUND`; at epoch 0 the solution pairs
/// with the first status epoch (`assert_status_pairing`: week, time of week within `TIME_BOUND`,
/// status) and the views agree with it (`assert_status_views`), the 48 double differences (24 of
/// `Iteration(0)`, 24 of `PostFit`) agree with the `3 sat=` lines of epoch 0
/// (`assert_double_differences`), and the engine has no event, as the trace has no message line
/// (`assert_events`). Why only epoch 0: with dynamics on and 30 s between the epochs the C filter
/// of this run is ill-conditioned (condition number 2e13 at epoch 2), 69 of its 120 lines print a
/// deviation 0.0000 (a negative variance), and a last bit of the input changes the later epochs.
/// Information (printed, not asserted): the number of `Ok` and `Err` epochs with the kinds of
/// error, the first epoch with a value outside the bounds, the largest difference of each column
/// over the `Ok` epochs 1 to 119 with its epoch, and the event counts. Rule RT (module doc) holds
/// the whole text of all 120 lines in a release build on macOS on ARM64.
#[test]
fn rtk_gps_kin_agrees_at_the_first_epoch() {
    let run = read_rtk_run("gps_kin");
    let lines = parse_pos_lines(&read_rtk_run_file("gps_kin", ".pos"));
    let trace = parse_rtk_trace_extract(&read_rtk_run_file("gps_kin", "_trace.txt"));
    assert_eq!(lines.len(), EPOCHS);
    assert_eq!(run.rover.len(), EPOCHS);
    let options = pair_options(&run);
    assert_eq!(options.mode, RtkMode::Kinematic);
    assert!(options.dynamics);
    let outcome = run_engine(&run, options);
    // information
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut differences = Vec::new();
    let mut first_outside = None;
    for (index, (result, line)) in outcome.results.iter().zip(&lines).enumerate() {
        match result {
            Ok(solution) => {
                let d = compare_pos_line(solution, line);
                let outside = d.time > TIME_BOUND
                    || d.position.iter().any(|v| *v > POSITION_BOUND)
                    || d.deviations.iter().any(|v| *v > DEVIATION_BOUND)
                    || !d.same_week
                    || !d.same_q
                    || !d.same_satellites;
                if outside && first_outside.is_none() {
                    first_outside = Some(index);
                }
                if index >= 1 {
                    differences.push((index, d));
                }
            }
            Err(error) => *kinds.entry(format!("{error:?}")).or_default() += 1,
        }
    }
    println!(
        "gps_kin: Ok epochs {}, Err epochs {}: {kinds:?}",
        outcome.results.iter().filter(|r| r.is_ok()).count(),
        outcome.results.iter().filter(|r| r.is_err()).count(),
    );
    println!("gps_kin: first epoch with a value outside the bounds: {first_outside:?}");
    print_information(
        "gps_kin",
        &differences,
        outcome.counts,
        trace_counts(&trace),
    );
    // rule
    let solution = outcome.results[0]
        .as_ref()
        .unwrap_or_else(|error| panic!("epoch 0: {error}"));
    let mut largest = Largest::default();
    assert_rtk_pos_line(
        "gps_kin: ",
        0,
        solution,
        &lines[0],
        &mut largest,
        POSITION_BOUND,
        DEVIATION_BOUND,
    );
    print_largest(&largest);
    let oks: Vec<&Solution> = outcome.results.iter().flatten().collect();
    check_whole_c_text("gps_kin", &oks);
    // the views, the double differences and the events of epoch 0
    let stat = parse_stat(&read_rtk_run_file("gps_kin", ".pos.stat"));
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let base = run.base_epoch(0).expect("a base epoch");
    let solution = rtk
        .solve(&run.rover[0], base, &run.base_position, &run.nav)
        .expect("epoch 0");
    let mut largest = FieldLargest::default();
    assert_status_pairing("gps_kin", 0, &solution, &stat[0], &mut largest);
    assert_status_views(
        "gps_kin: ",
        0,
        &rtk,
        &solution,
        &stat[0],
        &mut largest,
        true,
    );
    let iterations = rtk.options().iterations;
    assert_eq!(iterations, 1);
    let rows = rtk.double_differences();
    assert_eq!(rows.len(), FIRST_EPOCH_TRACE_LINES);
    let in_pass = |pass| rows.iter().filter(|row| row.pass == pass).count();
    assert_eq!(in_pass(DoubleDifferencePass::Iteration(0)), 24);
    assert_eq!(in_pass(DoubleDifferencePass::PostFit), 24);
    assert_double_differences(
        "gps_kin: ",
        0,
        rows,
        iterations,
        &trace[0],
        &mut largest,
        true,
    );
    assert!(rtk.events().is_empty(), "gps_kin: epoch 0 has no event");
    assert_events("gps_kin: ", 0, rtk.events(), &trace[0], &mut largest);
    largest.print("gps_kin epoch 0");
}

/// The options of the run `gps_kin` (kinematic, dynamics on), for the tests below.
fn kinematic_options() -> (RtkRun, RtkOptions) {
    let run = read_rtk_run("gps_kin");
    let options = pair_options(&run);
    (run, options)
}

/// The single point position of the engine: `Spp::new` with the three fields that `Rtk::new`
/// takes from the options (`rtk.rs:198-202`) and the default of the rest.
fn engine_spp(options: &RtkOptions, rover: &ObsEpoch, run: &RtkRun) -> Result<Solution, Error> {
    let mut spp = SppOptions::default();
    spp.elevation_mask = options.elevation_mask;
    spp.systems = options.systems.clone();
    spp.raim = options.raim;
    Spp::new(spp).solve(rover, &run.nav)
}

/// The pairing of a solution with a status epoch: C prints `time2gpst(rtk->sol.time)` with `%.3f`
/// (C 230, 239) and the status of the solution (C 240), and writes no status epoch for the status
/// `SOLQ_NONE` (C 219). The week and the status are equal, and the time of week is within
/// `TIME_BOUND` (information: `largest` gets it as `$POS time`). Panics on a difference.
fn assert_status_pairing(
    name: &str,
    index: usize,
    solution: &Solution,
    c: &StatEpoch,
    largest: &mut FieldLargest,
) {
    let (week, tow) = solution.time.to_gps_week();
    assert_eq!(week, c.week, "{name}: epoch {index}: week");
    let difference = (tow - c.tow).abs();
    largest.add("$POS time", index, difference);
    assert!(
        difference <= TIME_BOUND,
        "{name}: epoch {index}: time {difference}"
    );
    assert_eq!(c.stat, solution.status.q(), "{name}: epoch {index}: stat"); // C 240
}

/// The runs of test T1 and of `rtk_double_differences_agree_with_the_c_trace` whose covariance is
/// not sound by the counts (a) and (b) of `commands.txt`, paragraph "Soundness": `multi_kin` (1
/// and 5) and `multi_l3` (9 and 16). The covariance that C prints for them is not a covariance,
/// so the covariance fields of `assert_status_views` and `assert_double_differences` (the field
/// "$SAT variance" and the field "P") are information for them; test T1 and
/// `rtk_double_differences_agree_with_the_c_trace` pass `covariance_rule` as
/// `!UNSOUND_RUNS.contains(&name)`.
const UNSOUND_RUNS: [&str; 2] = ["multi_kin", "multi_l3"];

/// The fields of test T1 that are information for a run, not a rule: the residuals of
/// `multi_dop`, which are against the reference satellite (known difference KD-RK8 of the module
/// documentation of `rtklib2_core::rtk`), and the position, the residuals, the bias and its
/// variance of `gps_iflc`, which depend on the weights and the bias variances (known
/// differences KD-RK11 and KD-RK16 of the same documentation).
const STATUS_INFORMATION: [(&str, &[&str]); 2] = [
    ("multi_dop", &["$SAT resp", "$SAT resc"]),
    (
        "gps_iflc",
        &[
            "$POS",
            "$SAT resp",
            "$SAT resc",
            "$SAT bias",
            "$SAT variance",
        ],
    ),
];

/// The fields of `rtk_double_differences_agree_with_the_c_trace` that are information for a run:
/// the numbers of `gps_iflc` that depend on the weights and the bias variances (known
/// differences KD-RK11 and KD-RK16 of the module documentation of `rtklib2_core::rtk`). The
/// counts, the keys, the lock, the pass split and the start variance of a bias in cycles
/// (`START_VARIANCE_RUN`) stay rules.
const TRACE_INFORMATION: [(&str, &[&str]); 1] =
    [("gps_iflc", &["v", "R reference", "R satellite", "x", "P"])];

/// The runs of test T1 with their count of status epochs (`$POS` lines of `rtk_<run>.pos.stat`,
/// counted in the stored files, `commands.txt`, section 14), then the counts of the target
/// cases of section 14: the solutions with the status `Single` (Q5), the solutions with the
/// status `Dgps` (Q4) and the `$SAT` entries with a reject count of 2 or more (`rejc`, C 864-873).
const STATUS_RUNS: [(&str, usize, usize, usize, usize); 19] = [
    ("gps_static", 120, 0, 0, 0),
    ("gps_nodyn", 115, 0, 0, 0),
    ("gps_l1", 115, 0, 0, 0),
    ("gps_age", 115, 42, 0, 0),
    ("gps_outage", 115, 0, 0, 0),
    ("gps_reject", 115, 0, 78, 764),
    ("gps_gf", 115, 0, 0, 0),
    ("gps_mask", 92, 0, 0, 0),
    ("gps_niter", 115, 0, 0, 0),
    ("gps_iono", 115, 0, 0, 0),
    ("gps_ztd", 115, 0, 0, 0),
    ("gps_ztdgrad", 115, 0, 0, 0),
    ("gps_iflc", 115, 0, 0, 0),
    ("gps_intp", 115, 0, 0, 0),
    ("gps_baselen", 115, 0, 0, 0),
    ("multi_kin", 120, 0, 0, 0),
    ("multi_static", 120, 0, 0, 0),
    ("multi_dop", 120, 0, 0, 0),
    ("multi_l3", 120, 0, 0, 0),
];

/// Test T1 (`gps_intp` and `gps_baselen`: 115 status epochs each; `multi_kin`, `multi_static`,
/// `multi_dop` and `multi_l3`: 120 status epochs each, no `Single` or `Dgps` solution and no reject
/// count of 2 or more; the three runs without dynamics, `multi_kin`, `multi_dop` and `multi_l3`,
/// have the velocity of the single point position in `$VELACC`, so the branch `Some(velocity)` of
/// `assert_status_views` without dynamics is checked): the views of the engine against the status
/// file of the nineteen runs of [`STATUS_RUNS`] (for every run the status epochs are the `Ok`
/// epochs, in order). Source of the expected values: the stored `rtk_<run>.pos.stat` (C
/// `rtkoutstat`, `src/rtkpos.c:217-323`), the identities of C 501, 2194 and 2203, and the bounds of
/// `tests/common/mod.rs` (one print step of each C format). The fields are those of
/// `assert_status_pairing` and `assert_status_views`. The test also asserts the counts of
/// [`STATUS_RUNS`], so that the comparison is not empty for the target cases: `gps_age` has 42
/// `Single` solutions and `gps_reject` has 78 `Dgps` solutions and 764 `$SAT` entries with a reject
/// count of 2 or more. The field "$SAT variance" is a rule for the sixteen sound runs other than
/// `gps_iflc`, within `STAT_BIAS_VARIANCE_BOUND` (one print step of `%.6f` on macOS ARM64, the
/// host of the stored C output, and of `%.3f` on another target), and information for
/// `multi_kin` and `multi_l3` (`UNSOUND_RUNS`: their C covariance is not a covariance); every
/// other field is a rule for all nineteen runs, except the fields of `STATUS_INFORMATION`. The
/// test checks every run (helper `check_status_run`), prints the largest difference of each
/// field with its epoch (information; for a run that fails, only up to its first
/// failure), and then fails once with the list of the runs that failed; the message of each failure
/// is printed before that list. For `multi_dop` the fields "$SAT resp" and "$SAT resc" are
/// information (`STATUS_INFORMATION`): they are residuals against the reference satellite, and
/// known difference KD-RK8 of the module documentation of `rtklib2_core::rtk` changes that
/// satellite; the other fields stay rules. For `gps_iflc` the fields "$POS", "$SAT resp",
/// "$SAT resc", "$SAT bias" and "$SAT variance" are information (`STATUS_INFORMATION`): they
/// depend on the weights and the bias variances, which known differences KD-RK11 and KD-RK16 of
/// the module documentation of `rtklib2_core::rtk` change; the other fields stay rules.
#[test]
fn rtk_views_agree_with_the_c_status_file() {
    let mut failed = Vec::new();
    for (name, epochs, singles, dgps, rejects) in STATUS_RUNS {
        let information = STATUS_INFORMATION
            .iter()
            .find(|(run, _)| *run == name)
            .map_or(&[][..], |(_, fields)| *fields);
        let mut largest = FieldLargest::with_information(information);
        let checked = catch_unwind(AssertUnwindSafe(|| {
            check_status_run(name, epochs, singles, dgps, rejects, &mut largest);
        }));
        largest.print(name);
        if checked.is_err() {
            failed.push(name);
        }
    }
    assert!(
        failed.is_empty(),
        "T1 fails for the runs {failed:?}; the message of each failure is printed above"
    );
}

/// The checks of test T1 for the run `name` of [`STATUS_RUNS`], with its counts. `largest`
/// gets every difference. Panics at the first difference above its bound.
fn check_status_run(
    name: &str,
    epochs: usize,
    singles: usize,
    dgps: usize,
    rejects: usize,
    largest: &mut FieldLargest,
) {
    let run = read_rtk_run(name);
    let stat = parse_stat(&read_rtk_run_file(name, ".pos.stat"));
    assert_eq!(stat.len(), epochs, "{name}: status epochs");
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let covariance_rule = !UNSOUND_RUNS.contains(&name);
    let mut next = 0;
    let (mut single_count, mut dgps_count, mut reject_count) = (0, 0, 0);
    for (index, rover) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let Ok(solution) = rtk.solve(rover, &base, &run.base_position, &run.nav) else {
            continue;
        };
        let c = stat
            .get(next)
            .unwrap_or_else(|| panic!("{name}: no status epoch is left"));
        next += 1;
        assert_status_pairing(name, index, &solution, c, largest);
        assert_status_views(
            &format!("{name}: "),
            index,
            &rtk,
            &solution,
            c,
            largest,
            covariance_rule,
        );
        single_count += usize::from(solution.status == SolutionStatus::Single);
        dgps_count += usize::from(solution.status == SolutionStatus::Dgps);
        reject_count += rtk
            .satellites()
            .iter()
            .filter(|view| view.spp_valid)
            .flat_map(|view| &view.frequencies)
            .filter(|status| status.reject_count >= 2)
            .count();
    }
    assert_eq!(next, epochs, "{name}: Ok epochs");
    assert_eq!(single_count, singles, "{name}: Single solutions");
    assert_eq!(dgps_count, dgps, "{name}: Dgps solutions");
    assert_eq!(
        reject_count, rejects,
        "{name}: entries with 2 or more rejects"
    );
}

/// The run of the stored check of known difference KD-RK16 of the module documentation of
/// `rtklib2_core::rtk` in `rtk_double_differences_agree_with_the_c_trace`, and its number of
/// `3 sat=` lines whose `P` is the C start variance of a bias: 12, the 6 phase and the 6 code
/// rows of the first pass of epoch 0 (`grep -c 'P=900.000'` on `rtk_gps_iflc_trace.txt`).
const START_VARIANCE_RUN: (&str, usize) = ("gps_iflc", 12);

/// The C start variance of a bias of `gps_iflc`: `SQR(std[0])` with `stats-stdbias` 30 of its
/// option file (C `src/rtkpos.c:920`), printed `P=900.000` (1416-1420); in cycles squared by
/// the unit of the option.
const C_START_VARIANCE: f64 = 900.0;

/// The speed of light (m/s) and the carrier frequencies of GPS L1 and L2 (Hz) of IS-GPS-200.
const SPEED_OF_LIGHT: f64 = 299_792_458.0;
const GPS_L1: f64 = 1.57542e9;
const GPS_L2: f64 = 1.2276e9;

/// The length of one cycle of the ionosphere-free combination of GPS L1 and L2 (m), in the
/// closed form `c * sqrt(f1^2 + f2^2) / (f1^2 - f2^2)`: 0.614143 m.
fn gps_cycle_length() -> f64 {
    let (a, b) = (GPS_L1 * GPS_L1, GPS_L2 * GPS_L2);
    SPEED_OF_LIGHT * (a + b).sqrt() / (a - b)
}

/// Rule for the run of `START_VARIANCE_RUN`: on each `3 sat=` line of the epoch `c` whose `P`
/// is `C_START_VARIANCE`, the variance of the bias of the row (m^2), divided by the square of
/// `gps_cycle_length`, is within `TRACE_STATE_BOUND` (one print step of `%.3f`) of the C value:
/// the engine starts the bias with the C number in cycles. The rows pair with the lines in
/// order, as in `assert_double_differences`. Returns the number of such lines.
fn assert_start_variances(index: usize, rows: &[DoubleDifference], c: &RtkTraceEpoch) -> usize {
    let length = gps_cycle_length();
    let lines = c.lines.iter().filter_map(|line| match line {
        RtkTraceLine::DoubleDifference(line) => Some(line),
        _ => None,
    });
    let mut count = 0;
    for (row, line) in rows.iter().zip(lines) {
        if line.bias_variance != C_START_VARIANCE {
            continue;
        }
        let cycles = row.bias_variance.unwrap_or(0.0) / (length * length);
        assert!(
            (cycles - line.bias_variance).abs() <= TRACE_STATE_BOUND,
            "gps_iflc: epoch {index}: {}-{} P in cycles: port {cycles}, C {}",
            line.reference,
            line.satellite,
            line.bias_variance
        );
        count += 1;
    }
    count
}

/// The double differences of `gps_nodyn`, of `gps_niter` (`pos2-niter` 3), of `gps_iono`, of
/// `gps_iflc` (one frequency, `NF`), of `gps_baselen` and of `multi_kin` (five systems) against the
/// `3 sat=` lines of `rtk_<run>_trace.txt` (C `src/rtkpos.c:1418-1420`): the count, the keys, the
/// lock, the pass split (`n` rows of each `Iteration(k)`, then `n` of `PostFit`: the C order,
/// `commands.txt` (t); helper `assert_double_differences`), and the numbers within the `TRACE_*`
/// bounds. The sums of the rows per pass label are the counts of the stored files: `gps_nodyn` 2440
/// and 2440, `gps_niter` 2440 for each of `Iteration(0)`, `Iteration(1)`, `Iteration(2)` and
/// `PostFit` (9760 lines), `gps_iono` 2440 and 2440 (`commands.txt`, section 14, run
/// `rtk_gps_iono`, line `extract:`), `gps_iflc` 1220 and 1220, `gps_baselen` 2440 and 2440 (4880
/// `3 sat=` lines), `multi_kin` 11530 and 11530 (`commands.txt`, section 14, block
/// `Run rtk_multi_kin`: 23060 `3 sat=` lines; the other multi runs have none, filter A).
/// `multi_kin` has no `3 constbl` line (`pos2-baselen` 0), so `assert_baseline_residuals` compares
/// 0 rows with 0 lines in each epoch. The baseline rows (`assert_baseline_residuals`) equal the
/// `3 constbl` lines of each epoch of every run (the other runs have none), and `gps_baselen` has
/// 230 of them, 2 for each of its 115 epochs (the 230 `3 constbl` lines of the stored extract). The
/// field "P" is information for `multi_kin` (`UNSOUND_RUNS`); "v", "R reference", "R satellite" and
/// "x" are rules for every run, except `gps_iflc`, where those four and "P" are information
/// (`TRACE_INFORMATION`: known differences KD-RK11 and KD-RK16 of the module documentation of
/// `rtklib2_core::rtk` change the weights and the bias variances); for `gps_iflc` the start
/// variance of a bias is a rule (`assert_start_variances`, `START_VARIANCE_RUN`): on the 12
/// lines with `P=900.000` the variance of the row, divided by the square of the length of one
/// cycle of the combination, is the C value within `TRACE_STATE_BOUND`. Information: the
/// largest difference of each field.
#[test]
fn rtk_double_differences_agree_with_the_c_trace() {
    let runs: [(&str, &[usize], usize); 6] = [
        ("gps_nodyn", &[2440, 2440], 0),
        ("gps_niter", &[2440; 4], 0),
        ("gps_iono", &[2440, 2440], 0),
        ("gps_iflc", &[1220, 1220], 0),
        ("gps_baselen", &[2440, 2440], 230),
        ("multi_kin", &[11530, 11530], 0),
    ];
    for (name, sums, baseline_total) in runs {
        let run = read_rtk_run(name);
        let trace = parse_rtk_trace_extract(&read_rtk_run_file(name, "_trace.txt"));
        assert_eq!(trace.len(), EPOCHS);
        assert_eq!(run.rover.len(), EPOCHS, "{name}: rover epochs");
        let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
        let iterations = rtk.options().iterations;
        assert_eq!(iterations as usize + 1, sums.len(), "{name}: iterations");
        let covariance_rule = !UNSOUND_RUNS.contains(&name);
        let information = TRACE_INFORMATION
            .iter()
            .find(|(run, _)| *run == name)
            .map_or(&[][..], |(_, fields)| *fields);
        let mut largest = FieldLargest::with_information(information);
        let mut counts = vec![0; sums.len()];
        let mut baseline_rows = 0;
        let mut start_lines = 0;
        for (index, (rover, c)) in run.rover.iter().zip(&trace).enumerate() {
            let base = run.engine_base(index);
            let _ = rtk.solve(rover, &base, &run.base_position, &run.nav);
            let rows = rtk.double_differences();
            assert_double_differences(
                &format!("{name}: "),
                index,
                rows,
                iterations,
                c,
                &mut largest,
                covariance_rule,
            );
            if name == START_VARIANCE_RUN.0 {
                start_lines += assert_start_variances(index, rows, c);
            }
            let baseline = rtk.baseline_residuals();
            assert_baseline_residuals(
                &format!("{name}: "),
                index,
                baseline,
                iterations,
                c,
                &mut largest,
            );
            baseline_rows += baseline.len();
            let passes = (0..iterations)
                .map(DoubleDifferencePass::Iteration)
                .chain([DoubleDifferencePass::PostFit]);
            for (count, pass) in counts.iter_mut().zip(passes) {
                *count += rows.iter().filter(|row| row.pass == pass).count();
            }
        }
        assert_eq!(counts, sums, "{name}: rows per pass");
        assert_eq!(baseline_rows, baseline_total, "{name}: baseline rows");
        if name == START_VARIANCE_RUN.0 {
            assert_eq!(
                start_lines, START_VARIANCE_RUN.1,
                "{name}: lines of the start variance"
            );
        }
        largest.print(name);
    }
}

/// The event totals of the nineteen runs of `rtk_events_agree_with_the_c_trace_messages` in the
/// order of the 9 slots of [`event_counts`]: point position error, outlier rejected, large
/// residual, position reset, outage reset, age of differential, geometry-free slip, loss-of-lock
/// slip, Doppler slip. Source: the counts of the stored trace extracts in `commands.txt`, section
/// 14 (point pos error, outlier rejected, large residual, "2 reset" (0 in all nineteen runs),
/// udbias, age of differential error and GF jump lines of each run), counted again on the stored
/// files with `grep -c '<message text>' testdata/reference/rtk_<run>_trace.txt` (the text of each
/// kind, for example `outlier rejected`; for the position reset `reset rtk position`; for the last
/// two slots `slip detected forward` and `slip detected doppler`, 0 in the fifteen GPS runs; for
/// the four multi runs, which have the 9 and 0 of `multi_kin` and `multi_static`, the 9 and 5142 of
/// `multi_dop` and the 11 and 0 of `multi_l3`).
const EVENT_TOTALS: [(&str, [usize; 9]); 19] = [
    ("gps_static", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_nodyn", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_l1", [5, 0, 0, 0, 1, 0, 0, 0, 0]),
    ("gps_age", [5, 0, 0, 0, 2, 42, 0, 0, 0]),
    ("gps_outage", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_reject", [5, 1751, 160, 0, 2, 0, 0, 0, 0]),
    ("gps_gf", [5, 0, 0, 0, 2, 0, 28, 0, 0]),
    ("gps_mask", [28, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_niter", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_iono", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_ztd", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_ztdgrad", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_iflc", [5, 0, 0, 0, 1, 0, 0, 0, 0]),
    ("gps_intp", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("gps_baselen", [5, 0, 0, 0, 2, 0, 0, 0, 0]),
    ("multi_kin", [0, 0, 3, 0, 21, 0, 4, 9, 0]),
    ("multi_static", [0, 0, 3, 0, 21, 0, 4, 9, 0]),
    ("multi_dop", [0, 0, 0, 0, 21, 0, 0, 9, 5142]),
    ("multi_l3", [0, 0, 3, 0, 27, 0, 8, 11, 0]),
];

/// The events of every call (`Ok` or `Err`) of the nineteen runs (helper `run_engine`; `multi_kin`
/// and `multi_l3` are not sound, but the events are a rule for all nineteen runs) against the
/// message, reset and udbias lines of the same epoch of the stored trace extract (helper
/// `assert_events`: kind, order, satellites, receiver, frequency, `lli`, numbers), and the totals
/// of each run equal [`EVENT_TOTALS`]. The totals follow from the per-epoch pairs; they show that
/// each kind except the position reset (0 in the nineteen runs) is in the compared data. Source:
/// the stored `rtk_<run>_trace.txt` and `commands.txt`, section 14. Information: the largest
/// difference of each field. The runs include `gps_intp` and `gps_baselen`, each with 5 point
/// position errors and 2 outage resets, and the four multi runs with the loss-of-lock and Doppler
/// slips.
#[test]
fn rtk_events_agree_with_the_c_trace_messages() {
    for (name, expected) in EVENT_TOTALS {
        let run = read_rtk_run(name);
        let trace = parse_rtk_trace_extract(&read_rtk_run_file(name, "_trace.txt"));
        assert_eq!(trace.len(), EPOCHS);
        assert_eq!(run.rover.len(), EPOCHS);
        let outcome = run_engine(&run, pair_options(&run));
        let mut largest = FieldLargest::default();
        for (index, (events, c)) in outcome.events.iter().zip(&trace).enumerate() {
            assert_events(&format!("{name}: "), index, events, c, &mut largest);
        }
        assert_eq!(outcome.counts, expected, "{name}: event totals");
        largest.print(name);
    }
}

/// Case (C 2374-2382, 2402-2404, 2412-2416): `output_single` on, a base epoch without
/// records: the solution is the single point solution of the engine's `Spp` (`==`), with the
/// age 0 (C `src/pntpos.c:456`), the event `NoBaseObservations`, no double difference, and no
/// state. The tracks are the 8 GPS satellites of the rover epoch (7 used).
#[test]
fn rtk_without_base_records_gives_the_single_point_position() {
    let (run, mut options) = kinematic_options();
    options.output_single = true;
    let mut rtk = Rtk::new(options.clone()).expect("valid options");
    let rover = &run.rover[0];
    let mut base = run.base_epoch(0).expect("a base epoch").clone();
    base.satellites.clear();
    let solution = rtk
        .solve(rover, &base, &run.base_position, &run.nav)
        .expect("a single point solution");
    let single = engine_spp(&options, rover, &run).expect("a single point position");
    assert_eq!(solution.status, SolutionStatus::Single);
    assert_eq!(rtk.events(), [RtkEvent::NoBaseObservations]);
    assert_eq!(solution.time, single.time);
    assert_eq!(solution.position, single.position);
    assert_eq!(solution.covariance, single.covariance);
    assert_eq!(solution.clock_bias, single.clock_bias);
    assert_eq!(solution.time_offsets, single.time_offsets);
    assert_eq!(solution.satellites, single.satellites);
    assert_eq!(solution.velocity, single.velocity);
    assert_eq!(solution.raim_excluded, single.raim_excluded);
    assert_eq!((solution.age, solution.ratio), (Some(0.0), None));
    assert!(rtk.double_differences().is_empty());
    let states = rtk.states();
    assert_eq!(
        (states.position, states.velocity, states.acceleration),
        (None, None, None)
    );
    assert_eq!(states.troposphere, [None, None]);
    let mut expected: Vec<Satellite> = rover.satellites.iter().map(|sat| sat.satellite).collect();
    expected.sort();
    expected.dedup();
    let views = rtk.satellites();
    let listed: Vec<Satellite> = views.iter().map(|view| view.satellite).collect();
    assert_eq!(listed, expected);
    assert_eq!(
        views.iter().filter(|view| view.spp_valid).count(),
        solution.satellites
    );
}

/// Case (C 1036, 2014-2019): the base position `[0, 0, 0]` gives `BasePositionUnknown`
/// and the event `BasePositionError`; no double difference; the time update did not run,
/// so no state.
#[test]
fn rtk_with_a_zero_base_position_gives_base_position_unknown() {
    let (run, options) = kinematic_options();
    let mut rtk = Rtk::new(options).expect("valid options");
    let base = run.base_epoch(0).expect("a base epoch");
    let result = rtk.solve(
        &run.rover[0],
        base,
        &EcefPosition::from_raw([0.0; 3]),
        &run.nav,
    );
    assert_eq!(result, Err(Error::BasePositionUnknown));
    assert_eq!(rtk.events(), [RtkEvent::BasePositionError]);
    assert!(rtk.double_differences().is_empty());
    let states = rtk.states();
    assert_eq!(
        (states.position, states.velocity, states.acceleration),
        (None, None, None)
    );
}

/// Case (C 2374-2381, 496-503, 1036, 2079-2082): a rover epoch without pseudoranges. The
/// single point position fails (the error of the engine's `Spp` on the same epoch), the
/// dynamics let the call go on, the states come from the zero solution of `rtkinit` (C
/// `initx` from `sol.rr`), and `RoverPositionUnknown` comes before the first `ddres`.
#[test]
fn rtk_without_rover_pseudoranges_gives_rover_position_unknown() {
    let (run, options) = kinematic_options();
    let mut rover = run.rover[0].clone();
    for signal in rover.satellites.iter_mut().flat_map(|sat| &mut sat.signals) {
        signal.pseudorange = None;
    }
    let error = engine_spp(&options, &rover, &run).expect_err("no pseudorange");
    let mut rtk = Rtk::new(options).expect("valid options");
    let base = run.base_epoch(0).expect("a base epoch");
    let result = rtk.solve(&rover, base, &run.base_position, &run.nav);
    assert_eq!(result, Err(Error::RoverPositionUnknown));
    let failed = RtkEvent::PointPositionFailed { error };
    assert_eq!(rtk.events(), [failed, RtkEvent::RoverPositionError]);
    let states = rtk.states();
    assert_eq!(
        states.position.map(EcefPosition::into_array),
        Some([0.0; 3])
    );
    assert_eq!(states.velocity, Some([0.0; 3]));
    assert_eq!(states.acceleration, Some([1e-6; 3])); // C 501
    assert!(rtk.double_differences().is_empty());
}

/// Case (C 2096-2099): a base epoch with only the record of G11 leaves no common double
/// difference: `TooFewDoubleDifferences` with count 0 and its event. The pass `Iteration(0)`
/// made no row.
#[test]
fn rtk_with_one_common_satellite_gives_too_few_double_differences() {
    let (run, options) = kinematic_options();
    let mut rtk = Rtk::new(options).expect("valid options");
    let g11 = satellite_of_c_number(11).expect("G11");
    let mut base = run.base_epoch(0).expect("a base epoch").clone();
    base.satellites.retain(|sat| sat.satellite == g11);
    assert_eq!(base.satellites.len(), 1);
    let result = rtk.solve(&run.rover[0], &base, &run.base_position, &run.nav);
    assert_eq!(result, Err(Error::TooFewDoubleDifferences { count: 0 }));
    assert_eq!(
        rtk.events(),
        [RtkEvent::TooFewDoubleDifferences { count: 0 }]
    );
    assert!(rtk.double_differences().is_empty());
}

/// The `3 sat=` lines of the epoch 0 of `rtk_gps_kin_trace.txt` as (reference, satellite, code,
/// frequency from 1), in the file order.
fn first_pass_keys() -> Vec<(u8, u8, bool, u8)> {
    let trace = parse_rtk_trace_extract(&read_rtk_run_file("gps_kin", "_trace.txt"));
    trace[0]
        .lines
        .iter()
        .filter_map(|line| match line {
            RtkTraceLine::DoubleDifference(line) => {
                Some((line.reference, line.satellite, line.code, line.frequency))
            }
            _ => None,
        })
        .collect()
}

/// The number of `3 sat=` lines of epoch 0 of `rtk_gps_kin_trace.txt`: 24 double differences
/// in each of the two passes of `ddres` (C 2096 and 2118), counted in the stored file.
const FIRST_EPOCH_TRACE_LINES: usize = 48;

/// Case (C 1985, 496-511, 1036, 2065-2113, 2115, 2121, 2124-2125, 2192-2199, 2231), for the
/// options of `gps_kin` with huge innovation limits (A) and the same without dynamics (B). The
/// pseudoranges of the base epoch are moved by `-(u . p)`: `p` is the float position of a
/// helper engine on the same epochs, `u` the unit vector to the satellite from the angles of
/// its `satellites()`. The double differences then move the updated position close to the
/// center of the earth (probe: its norm is about 97 km, not above `RE_WGS84/2`), so the zero
/// differences of the rover after the update fail (C 2115 with the test of 1036,
/// `norm(rr) <= RE_WGS84/2`): `valpos` (2121) and the copy (2124-2125) are not reached, and the
/// states stay as the time update left them. Expected: `Float` (C 1985, written at 2231) and no
/// event (with these limits the outlier test of 1375 rejects nothing, and the path of 2115
/// writes no message: `valpos` with its message of 1965 is not reached); the rows of the first
/// C pass of epoch 0 (keys from the stored trace of `gps_kin`: half of its 48 lines) and no
/// `PostFit` row (2118 not reached); the position of the engine's `Spp` (C 498 and 509 set it
/// from `sol.rr`, which `pntpos` wrote); the covariance `VAR_POS` (C 66, 498) on the diagonal
/// and 0 elsewhere (`initx` clears the row and the column, 459-462; with dynamics `tt` is 0 at
/// the first epoch, so `F` is I, 533-535; without dynamics 509 sets the position again); the
/// satellite count of that `Spp` (2128-2133 not reached); and the position state equal to the
/// solution position (C 2194; with the position of the `Spp` above, this shows that 2124-2125
/// did not copy `xp`).
#[test]
fn rtk_with_failed_post_fit_residuals_keeps_the_predicted_states() {
    let (run, mut options) = kinematic_options();
    options.max_innovation_code = 1e9;
    options.max_innovation_phase = 1e9;
    let mut without_dynamics = options.clone();
    without_dynamics.dynamics = false;
    for options in [options, without_dynamics] {
        let rover = &run.rover[0];
        let base = run.base_epoch(0).expect("a base epoch");
        let mut helper = Rtk::new(options.clone()).expect("valid options");
        let first = helper
            .solve(rover, base, &run.base_position, &run.nav)
            .expect("first");
        let views = helper.satellites();
        let p = first.position;
        let east_north_up = enu_rotation(&ecef_to_geodetic(&p));
        let mut moved = base.clone();
        for record in &mut moved.satellites {
            let Some(view) = views.iter().find(|view| view.satellite == record.satellite) else {
                continue;
            };
            let (Some(az), Some(el)) = (view.azimuth, view.elevation) else {
                continue;
            };
            let local = [az.sin() * el.cos(), az.cos() * el.cos(), el.sin()];
            // the unit vector to the satellite: E' * local
            let unit: Vec<f64> = (0..3)
                .map(|k| {
                    east_north_up
                        .iter()
                        .zip(&local)
                        .map(|(row, l)| row[k] * l)
                        .sum()
                })
                .collect();
            let delta = -unit
                .iter()
                .zip(p.as_array())
                .map(|(u, p)| u * p)
                .sum::<f64>();
            for range in record
                .signals
                .iter_mut()
                .filter_map(|s| s.pseudorange.as_mut())
            {
                *range += delta;
            }
        }
        let mut rtk = Rtk::new(options.clone()).expect("valid options");
        let solution = rtk
            .solve(rover, &moved, &run.base_position, &run.nav)
            .expect("a float solution");
        let single = engine_spp(&options, rover, &run).expect("a single point position");
        let context = format!("dynamics {}", options.dynamics);
        assert_eq!(solution.status, SolutionStatus::Float, "{context}");
        assert_eq!(rtk.events(), [], "{context}");
        let rows = rtk.double_differences();
        let keys = first_pass_keys();
        assert_eq!(keys.len(), FIRST_EPOCH_TRACE_LINES, "{context}");
        assert_eq!(rows.len(), keys.len() / 2, "{context}");
        for (row, key) in rows.iter().zip(&keys[..rows.len()]) {
            assert_eq!(row.pass, DoubleDifferencePass::Iteration(0), "{context}");
            let kind = if key.2 {
                ResidualKind::Code
            } else {
                ResidualKind::Phase
            };
            assert_eq!(
                Some(row.reference),
                satellite_of_c_number(key.0),
                "{context}"
            );
            assert_eq!(
                Some(row.satellite),
                satellite_of_c_number(key.1),
                "{context}"
            );
            assert_eq!(
                (row.kind, row.frequency + 1),
                (kind, usize::from(key.3)),
                "{context}"
            );
        }
        assert_eq!(solution.position, single.position, "{context}");
        let var_pos = 900.0; // C `VAR_POS` (66): 30 m squared
        let diagonal = [
            [var_pos, 0.0, 0.0],
            [0.0, var_pos, 0.0],
            [0.0, 0.0, var_pos],
        ];
        assert_eq!(solution.covariance, diagonal, "{context}");
        assert_eq!(solution.satellites, single.satellites, "{context}");
        assert_eq!(rtk.states().position, Some(solution.position), "{context}");
    }
}

/// Case (`src/postpos.c:461`, known difference D15 of `rtklib2_core::rtk`): a rover epoch
/// without records after a good epoch gives `NoObservations`, clears the double differences
/// and keeps the satellites and the states.
#[test]
fn rtk_without_rover_records_keeps_the_views() {
    let (run, options) = kinematic_options();
    let mut rtk = Rtk::new(options).expect("valid options");
    let base = run.base_epoch(0).expect("a base epoch");
    rtk.solve(&run.rover[0], base, &run.base_position, &run.nav)
        .expect("epoch 0");
    assert!(!rtk.double_differences().is_empty());
    let (satellites, states) = (rtk.satellites(), rtk.states());
    let mut rover = run.rover[1].clone();
    rover.satellites.clear();
    let base = run.base_epoch(1).expect("a base epoch");
    let result = rtk.solve(&rover, base, &run.base_position, &run.nav);
    assert_eq!(result, Err(Error::NoObservations));
    assert!(rtk.double_differences().is_empty());
    assert_eq!(rtk.satellites(), satellites);
    assert_eq!(rtk.states(), states);
}

/// Case (`src/solution.c:132-134`, `outpos` 1259-1263): for each of the 20 runs, `PosWriter`
/// writes the solution lines of the stored `.pos` file byte for byte when its input is built
/// from the line itself (helpers `solution_from_pos_line` and `pos_solution_lines`). The
/// header is not compared: the RTK header has the line `% ref pos` that `PosWriter` does not
/// write. The round trip changes each value by about 1e-15 of its size, far below half a
/// print step, so the text does not depend on the last bits of the math library; this is not
/// a byte rule on the output of the engine. 2307 lines.
#[test]
fn pos_writer_writes_every_c_line_of_the_rtk_runs() {
    let mut total = 0;
    for name in RTK_RUNS {
        let text = read_rtk_run_file(name, ".pos");
        let solutions: Vec<Solution> = parse_pos_lines(&text)
            .iter()
            .map(solution_from_pos_line)
            .collect();
        let references: Vec<&Solution> = solutions.iter().collect();
        let written = pos_solution_lines(&references);
        let stored = pos_solution_text_lines(&text);
        assert_eq!(written.len(), stored.len(), "{name}: lines");
        for (number, (mine, c)) in written.iter().zip(&stored).enumerate() {
            assert_eq!(mine, c, "{name}: line {number}");
        }
        total += stored.len();
    }
    assert_eq!(total, 2307);
}

/// The G07 L1 phase of the rover epoch 1 of `gps_nodyn`, as the RINEX file
/// `testdata/rinex/07590920.05o` has it (cycles).
const G07_L1_ROVER_PHASE: f64 = -701_908.445;

/// The G07 L1 phase of the base epoch of the rover epoch 1 of `gps_nodyn`, as the RINEX file
/// `testdata/rinex/30400920.05o` has it (cycles).
const G07_L1_BASE_PHASE: f64 = -9_696_843.016;

/// The epoch with the phase of the L1 signal of G07 replaced by `phase`. It asserts that
/// the old phase is `expected`, so a change of the input file is seen.
fn with_g07_l1(mut epoch: ObsEpoch, expected: f64, phase: Option<f64>) -> ObsEpoch {
    let g07 = Satellite::new(System::Gps, 7).unwrap();
    let signal = epoch
        .satellites
        .iter_mut()
        .find(|sat| sat.satellite == g07)
        .and_then(|sat| sat.signals.iter_mut().find(|s| s.code == Code::L1C))
        .expect("G07 L1C in the epoch");
    assert_eq!(signal.phase, Some(expected));
    signal.phase = phase;
    epoch
}

/// False when the text holds the word `NaN` or `inf`, which is how `Debug` prints a value that
/// is not finite.
fn no_value_that_is_not_finite(text: &str) -> bool {
    !text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == "NaN" || word == "inf")
}

/// An engine that solved epoch 0 of `gps_nodyn`.
fn nodyn_after_epoch_0(run: &RtkRun) -> Rtk {
    let mut rtk = Rtk::new(pair_options(run)).expect("valid options");
    rtk.solve(
        &run.rover[0],
        &run.engine_base(0),
        &run.base_position,
        &run.nav,
    )
    .expect("epoch 0");
    rtk
}

/// Property, with no C result (C goes on with the value): a call that the engine refuses
/// leaves it as a run without that call. `first` has solved epoch 0; `refused` gets the
/// epochs `rover` and `base` in place of epoch 1, `skipped` does not get epoch 1. Both then
/// solve an epoch without records (which changes no state but clears the lists and events)
/// and epoch 2: results, events and the `Debug` text of the engines are equal.
fn assert_refused_call_changes_nothing(
    run: &RtkRun,
    first: &Rtk,
    rover: &ObsEpoch,
    base: &ObsEpoch,
    label: &str,
) {
    let mut refused = first.clone();
    let mut skipped = first.clone();
    let result = refused.solve(rover, base, &run.base_position, &run.nav);
    assert_eq!(result, Err(Error::NotFinite), "{label}");
    assert_eq!(refused.events(), [RtkEvent::NotFinite], "{label}");
    assert!(refused.double_differences().is_empty(), "{label}");
    assert!(refused.baseline_residuals().is_empty(), "{label}");
    let empty = ObsEpoch {
        time: run.rover[2].time,
        satellites: Vec::new(),
        code_selection: None,
    };
    for rtk in [&mut refused, &mut skipped] {
        let result = rtk.solve(&empty, &empty, &run.base_position, &run.nav);
        assert_eq!(result, Err(Error::NoObservations), "{label}");
    }
    assert_eq!(format!("{refused:?}"), format!("{skipped:?}"), "{label}");
    let base_2 = run.engine_base(2);
    let after_refused = refused.solve(&run.rover[2], &base_2, &run.base_position, &run.nav);
    let after_skipped = skipped.solve(&run.rover[2], &base_2, &run.base_position, &run.nav);
    assert!(after_skipped.is_ok(), "{label}");
    assert_eq!(after_refused, after_skipped, "{label}");
    assert_eq!(refused.events(), skipped.events(), "{label}");
    assert_eq!(format!("{refused:?}"), format!("{skipped:?}"), "{label}");
}

/// Property. Input path: a phase of NaN or infinity in the rover epoch 1 is refused, and
/// epoch 2 gives what it gives in a run that never saw epoch 1.
#[test]
fn rtk_an_input_that_is_not_finite_leaves_the_engine_as_before() {
    let run = read_rtk_run("gps_nodyn");
    let first = nodyn_after_epoch_0(&run);
    let base = run.engine_base(1);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let rover = with_g07_l1(run.rover[1].clone(), G07_L1_ROVER_PHASE, Some(bad));
        assert_refused_call_changes_nothing(&run, &first, &rover, &base, &format!("{bad}"));
    }
}

/// Property. End check: the phases of the rover and the base are finite, and their single
/// difference (`MAX - (-MAX)`) is infinity, so a bias state would not be finite. The call
/// is refused after its steps, and the engine is as before the call.
#[test]
fn rtk_a_result_that_is_not_finite_leaves_the_engine_as_before() {
    let run = read_rtk_run("gps_nodyn");
    let first = nodyn_after_epoch_0(&run);
    let rover = with_g07_l1(run.rover[1].clone(), G07_L1_ROVER_PHASE, Some(f64::MAX));
    let base = with_g07_l1(run.engine_base(1), G07_L1_BASE_PHASE, Some(-f64::MAX));
    assert_refused_call_changes_nothing(&run, &first, &rover, &base, "MAX");
}

/// Property. Decoder path: the decoders give `None` for a phase that is not finite, so the
/// engine solves epoch 1 from the other signals (a Float solution), and epoch 2 follows.
#[test]
fn rtk_a_missing_phase_is_solved_from_the_rest() {
    let run = read_rtk_run("gps_nodyn");
    let mut rtk = nodyn_after_epoch_0(&run);
    let rover = with_g07_l1(run.rover[1].clone(), G07_L1_ROVER_PHASE, None);
    let solution = rtk
        .solve(&rover, &run.engine_base(1), &run.base_position, &run.nav)
        .expect("epoch 1");
    assert_eq!(solution.status, SolutionStatus::Float);
    assert!(solution.position.as_array().iter().all(|v| v.is_finite()));
    rtk.solve(
        &run.rover[2],
        &run.engine_base(2),
        &run.base_position,
        &run.nav,
    )
    .expect("epoch 2");
}

/// Whether every float of the solution is finite.
fn solution_is_finite(s: &Solution) -> bool {
    let velocity = s.velocity.is_none_or(|v| {
        v.ecef
            .iter()
            .chain(v.covariance.iter().flatten())
            .all(|x| x.is_finite())
            && v.clock_drift.is_none_or(f64::is_finite)
    });
    s.time.frac().is_finite()
        && s.position
            .as_array()
            .iter()
            .chain(s.covariance.iter().flatten())
            .all(|x| x.is_finite())
        && s.clock_bias.is_finite()
        && s.time_offsets.iter().all(|o| o.offset.is_finite())
        && s.age.is_none_or(f64::is_finite)
        && velocity
}

/// Property. A clock bias of NaN in the G07 ephemeris gives an error or a finite solution
/// for every epoch, and the engine holds no value that is not finite after any call.
#[test]
fn rtk_an_ephemeris_value_that_is_not_finite_gives_no_value_that_is_not_finite() {
    let run = read_rtk_run("gps_nodyn");
    let g07 = Satellite::new(System::Gps, 7).unwrap();
    let mut ephemerides = run.nav.ephemerides().to_vec();
    for record in ephemerides.iter_mut().filter(|e| e.satellite == g07) {
        record.f0 = f64::NAN;
    }
    let nav = Navigation::new(ephemerides, run.nav.klobuchar().copied());
    let mut options = pair_options(&run);
    options.raim = true;
    let mut rtk = Rtk::new(options).expect("valid options");
    for (index, rover) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        if let Ok(solution) = rtk.solve(rover, &base, &run.base_position, &nav) {
            assert!(solution_is_finite(&solution), "epoch {index}");
        }
        assert!(
            no_value_that_is_not_finite(&format!("{rtk:?}")),
            "epoch {index}"
        );
    }
}

/// Galileo E23, in both files of the run `multi_kin`: the rover file has the signals 1C, 6X,
/// 5Q, 7Q and 8Q, the base file 1X, 5X, 7X, 8X and 6B.
const E23: u8 = 23;

/// The epochs of `multi_kin` that the test of frequency index 4 solves.
const INDEX_4_EPOCHS: usize = 20;

/// The epoch with explicit best-code selection, as in a RINEX 2.11 file.
fn without_selection(mut epoch: ObsEpoch) -> ObsEpoch {
    epoch.code_selection = None;
    epoch
}

/// The epoch with no E23 pseudorange of a frequency index below 4, and with none of index 4
/// or more too when `keep_index_4` is false. It asserts that E23 had a pseudorange of each
/// kind, so a change of the input file is seen.
fn e23_without_pseudoranges(mut epoch: ObsEpoch, keep_index_4: bool) -> ObsEpoch {
    let e23 = Satellite::new(System::Galileo, E23).unwrap();
    let sat = epoch
        .satellites
        .iter_mut()
        .find(|sat| sat.satellite == e23)
        .expect("E23 in the epoch");
    let (mut low, mut high) = (0, 0);
    for signal in sat.signals.iter_mut().filter(|s| s.pseudorange.is_some()) {
        let index = signal
            .code
            .frequency_index(System::Galileo)
            .expect("Galileo code");
        let below = index < CodeSelection::FREQUENCY_INDEXES;
        if below {
            low += 1;
        } else {
            high += 1;
        }
        if below || !keep_index_4 {
            signal.pseudorange = None;
        }
    }
    assert!(
        low > 0 && high > 0,
        "E23 pseudoranges: {low} below index 4, {high} above"
    );
    epoch
}

/// Property from the C rule: C `satposs` searches only the slots below `NFREQ`
/// (`src/ephemeris.c:797-802`), and C keeps a pseudorange of frequency index 4 or more above them
/// (slot 4 of a RINEX 2.11 file, `src/rinex.c:850`; an extra slot of RTCM 3,
/// `src/rtcm3.c:2135-2136` and `:2153`; dropped when the extra slots are full, `:2154-2157`). So
/// C gives the same output with and without such a pseudorange. Two engines solve the first
/// epochs of `multi_kin` with no code selection; E23 of the rover (then of the base) has no
/// pseudorange of an index below 4, and only the first engine gets its 8Q (8X) pseudorange. Each
/// epoch gives equal results, events, double differences, baseline rows and satellite views.
#[test]
fn rtk_a_pseudorange_of_frequency_index_4_is_never_read() {
    let run = read_rtk_run("multi_kin");
    for change_rover in [true, false] {
        let mut with = Rtk::new(pair_options(&run)).expect("valid options");
        let mut without = with.clone();
        for index in 0..INDEX_4_EPOCHS {
            let label = format!("rover {change_rover}, epoch {index}");
            let rover = without_selection(run.rover[index].clone());
            let base = without_selection(run.engine_base(index));
            let (rover_with, base_with, rover_without, base_without) = if change_rover {
                let with = e23_without_pseudoranges(rover.clone(), true);
                (
                    with,
                    base.clone(),
                    e23_without_pseudoranges(rover, false),
                    base,
                )
            } else {
                let with = e23_without_pseudoranges(base.clone(), true);
                (
                    rover.clone(),
                    with,
                    rover,
                    e23_without_pseudoranges(base, false),
                )
            };
            let result_with = with.solve(&rover_with, &base_with, &run.base_position, &run.nav);
            let result_without =
                without.solve(&rover_without, &base_without, &run.base_position, &run.nav);
            assert_eq!(result_with, result_without, "{label}");
            assert_eq!(with.events(), without.events(), "{label}");
            assert_eq!(
                with.double_differences(),
                without.double_differences(),
                "{label}"
            );
            assert_eq!(
                with.baseline_residuals(),
                without.baseline_residuals(),
                "{label}"
            );
            assert_eq!(with.satellites(), without.satellites(), "{label}");
        }
    }
}

/// The base records reach the half-cycle variance: one engine call on epoch 0 of the run
/// `gps_nodyn`, as stored, and one with the half-cycle bit (0x02) on the phase of one base record
/// of a satellite that is the reference in no row. In the double differences of the first
/// iteration pass every phase row of that satellite has its variance 0.01 higher than in the
/// first call (C `src/rtkpos.c:1393-1394` adds 0.01 for a flag; the base record is known
/// difference KD-RK10 of the module documentation of `rtklib2_core::rtk`); the variance of
/// every other row, the references and the number of rows are equal. Source of the expected
/// values: the constant 0.01 of C and the first call. The stored base epoch has no half-cycle
/// bit, so no other test of this file reaches the base flag.
#[test]
fn a_half_cycle_bit_of_a_base_record_adds_its_variance_to_the_rows_of_its_satellite() {
    let run = read_rtk_run("gps_nodyn");
    let rover = &run.rover[0];
    let base = run.engine_base(0);
    let first_pass = |base: &ObsEpoch| {
        let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
        let _ = rtk.solve(rover, base, &run.base_position, &run.nav);
        let rows: Vec<_> = rtk
            .double_differences()
            .iter()
            .filter(|row| row.pass == DoubleDifferencePass::Iteration(0))
            .cloned()
            .collect();
        assert!(!rows.is_empty(), "the call gives no rows");
        rows
    };
    let plain = first_pass(&base);
    let reference = plain[0].reference;
    let flagged_satellite = plain
        .iter()
        .map(|row| row.satellite)
        .find(|satellite| *satellite != reference)
        .expect("a satellite besides the reference");
    let mut flagged = base.clone();
    for observation in &mut flagged.satellites {
        if observation.satellite == flagged_satellite {
            for signal in observation.signals.iter_mut().filter(|s| s.phase.is_some()) {
                signal.lli |= 0x02;
            }
        }
    }
    assert_ne!(flagged, base);
    let changed = first_pass(&flagged);
    assert_eq!(plain.len(), changed.len());
    let mut phase_rows_of_satellite = 0;
    for (a, b) in plain.iter().zip(&changed) {
        assert_eq!(
            (a.reference, a.satellite, a.kind),
            (b.reference, b.satellite, b.kind)
        );
        assert_ne!(
            a.reference, flagged_satellite,
            "the satellite is a reference"
        );
        assert_eq!(a.reference_variance, b.reference_variance);
        if a.satellite == flagged_satellite && a.kind == ResidualKind::Phase {
            phase_rows_of_satellite += 1;
            assert_eq!(b.satellite_variance, a.satellite_variance + 0.01);
        } else {
            assert_eq!(a.satellite_variance, b.satellite_variance);
        }
    }
    assert!(phase_rows_of_satellite > 0);
}

/// The row of the baseline length constraint is not a double difference (KD-RK12 of the
/// module documentation of `rtklib2_core::rtk`; C counts it, `src/rtkpos.c:1431-1432` and
/// 2096). The options and the inputs are those of the run `gps_baselen` (L1 and L2, the
/// constraint 3335.4252 m with 0.01 m), epoch 0, with the base epoch cut to the satellites G07
/// and G08 and the phase of their second signal removed. One pair then makes 3 double
/// differences (phase L1, code L1, code L2). Without the constraint the call gives
/// `TooFewDoubleDifferences` with count 3 (C 2096); with the constraint the call gives the same
/// error and event, where C counts a 4th row and goes on.
#[test]
fn rtk_a_constraint_row_does_not_count_as_a_double_difference() {
    let run = read_rtk_run("gps_baselen");
    let with_constraint = pair_options(&run);
    assert!(with_constraint.baseline.is_some());
    let mut without_constraint = with_constraint.clone();
    without_constraint.baseline = None;
    let rover = &run.rover[0];
    let pair = [7, 8].map(|number| satellite_of_c_number(number).expect("a GPS satellite"));
    let mut base = run.base_epoch(0).expect("a base epoch").clone();
    base.satellites.retain(|sat| pair.contains(&sat.satellite));
    assert_eq!(base.satellites.len(), 2);
    for sat in &mut base.satellites {
        sat.signals[1].phase = None; // no phase on slot 1: no phase row for L2
    }
    for (options, rows) in [(without_constraint, 0), (with_constraint, 1)] {
        let mut rtk = Rtk::new(options).expect("valid options");
        let result = rtk.solve(rover, &base, &run.base_position, &run.nav);
        assert_eq!(result, Err(Error::TooFewDoubleDifferences { count: 3 }));
        assert_eq!(
            rtk.events().last(),
            Some(&RtkEvent::TooFewDoubleDifferences { count: 3 })
        );
        assert_eq!(rtk.double_differences().len(), 3);
        // 1 row with the constraint (C counts it, the port does not), 0 without
        assert_eq!(rtk.baseline_residuals().len(), rows);
    }
}

// Source-derived STR epochs, no claim of RAWX receiver measurements. Keep one selected
// primary record per band; public RAWX decoder supplies one controlled extra record.
// C slot writes: ublox.c:284-300,534-541. Existing RINEX sourceNone stays unchanged.
fn decoder_slot_epoch(
    mut epoch: ObsEpoch,
    satellite: Satellite,
    band: usize,
    code: Code,
    slot: usize,
) -> ObsEpoch {
    let selection = epoch.code_selection;
    for sat in &mut epoch.satellites {
        let system = sat.satellite.system();
        for signal in &mut sat.signals {
            signal.source_slot = signal.code.frequency_index(system).filter(|index| {
                *index < CodeSelection::FREQUENCY_INDEXES
                    && selection.as_ref().and_then(|s| s.code(system, *index)) == Some(signal.code)
            });
        }
        if sat.satellite == satellite {
            let mut selected = sat
                .signals
                .iter()
                .find(|signal| {
                    signal.code.frequency_index(system) == Some(band)
                        && signal.pseudorange.is_some()
                })
                .unwrap()
                .clone();
            sat.signals
                .retain(|signal| signal.code.frequency_index(system) != Some(band));
            use rtklib2_formats::ubx::rawx::{Rawx, RawxDecoder, RawxMeasurement};
            let (gnss_id, sig_id) = match (system, code) {
                (System::Gps, Code::L2S) => (0, 4),
                (System::Galileo, Code::L1B) => (2, 1),
                (System::Galileo, Code::L7I) => (2, 5),
                (System::Qzss, Code::L2S) => (5, 4),
                (System::Qzss, Code::L1Z) => (5, 1),
                _ => unreachable!(),
            };
            let (week, tow) = epoch.time.to_gps_week();
            // UBX QZSS svId offset (src/rcv/ublox.c:464).
            const QZSS_PRN_OFFSET: u8 = 192;
            let sv_id = if system == System::Qzss {
                satellite.prn() - QZSS_PRN_OFFSET
            } else {
                satellite.prn()
            };
            let rawx = Rawx {
                rcv_tow_s: tow,
                week: u16::try_from(week).unwrap(),
                leap_s: 18,
                leap_sec_known: true,
                clock_reset: false,
                version: 1,
                measurements: vec![RawxMeasurement {
                    pr_m: selected.pseudorange.unwrap_or(0.0),
                    cp_cycles: selected.phase.unwrap_or(0.0),
                    do_hz: f64::from(selected.doppler.unwrap_or(0.0) as f32),
                    gnss_id,
                    sv_id,
                    sig_id,
                    freq_id: 7,
                    locktime_ms: 1000,
                    cno_dbhz: selected.snr.unwrap_or(0.0).round() as u8,
                    pr_std_index: 0,
                    cp_std_index: 1,
                    do_std_index: 0,
                    pr_valid: selected.pseudorange.is_some(),
                    cp_valid: selected.phase.is_some(),
                    half_cycle_valid: selected.lli & 2 == 0,
                    half_cycle_subtracted: selected.lli & 0x40 != 0,
                }],
            };
            let decoded = RawxDecoder::new().decode(&rawx).unwrap();
            selected = decoded.satellites[0].signals[0].clone();
            assert_eq!(selected.code, code);
            assert_eq!(selected.source_slot, Some(slot));
            sat.signals.push(selected);
        }
    }
    epoch.code_selection = Some(CodeSelection::decoder_slots());
    epoch
}

fn primary_source_epoch(mut epoch: ObsEpoch) -> ObsEpoch {
    for satellite in &mut epoch.satellites {
        satellite.signals.retain(|signal| {
            signal
                .source_slot
                .is_some_and(|slot| slot < CodeSelection::FREQUENCY_INDEXES)
        });
    }
    epoch
}

#[test]
fn decoder_extra_slots_leave_rover_base_results_and_views_equal() {
    let run = read_rtk_run("multi_kin");
    for (system, band, code, slot) in [
        (System::Galileo, 0, Code::L1B, 4),
        (System::Galileo, 1, Code::L7I, 5),
        (System::Gps, 1, Code::L2S, 4),
        (System::Qzss, 0, Code::L1Z, 5),
        (System::Qzss, 1, Code::L2S, 4),
    ] {
        let satellite = if system == System::Galileo {
            Satellite::new(system, E23).unwrap()
        } else {
            run.rover[0]
                .satellites
                .iter()
                .find(|s| s.satellite.system() == system && s.pseudorange(band, None).is_some())
                .unwrap()
                .satellite
        };
        for change_rover in [true, false] {
            let mut full = Rtk::new(pair_options(&run)).unwrap();
            let mut primary = full.clone();
            let mut best = full.clone();
            let mut best_primary = full.clone();
            let mut changed = 0;
            for index in 0..INDEX_4_EPOCHS {
                let mut rover = run.rover[index].clone();
                let mut base = run.engine_base(index);
                if change_rover {
                    rover = decoder_slot_epoch(rover, satellite, band, code, slot);
                } else {
                    base = decoder_slot_epoch(base, satellite, band, code, slot);
                }
                let projected_rover = if change_rover {
                    primary_source_epoch(rover.clone())
                } else {
                    rover.clone()
                };
                let projected_base = if change_rover {
                    base.clone()
                } else {
                    primary_source_epoch(base.clone())
                };
                let result = full.solve(&rover, &base, &run.base_position, &run.nav);
                let projected = primary.solve(
                    &projected_rover,
                    &projected_base,
                    &run.base_position,
                    &run.nav,
                );
                assert!(result.is_ok());
                assert_eq!(result, projected);
                assert_eq!(full.events(), primary.events());
                assert_eq!(full.double_differences(), primary.double_differences());
                assert_eq!(full.baseline_residuals(), primary.baseline_residuals());
                assert_eq!(full.states(), primary.states());
                assert_eq!(full.satellites(), primary.satellites());
                assert_eq!(
                    pos_solution_lines(&[result.as_ref().unwrap()]),
                    pos_solution_lines(&[projected.as_ref().unwrap()])
                );
                let mut projected_rover = projected_rover;
                let mut projected_base = projected_base;
                rover.code_selection = None;
                base.code_selection = None;
                projected_rover.code_selection = None;
                projected_base.code_selection = None;
                let a = best.solve(&rover, &base, &run.base_position, &run.nav);
                let b = best_primary.solve(
                    &projected_rover,
                    &projected_base,
                    &run.base_position,
                    &run.nav,
                );
                changed +=
                    usize::from(a.as_ref().map(|s| s.position) != b.as_ref().map(|s| s.position));
            }
            assert_eq!(
                changed, INDEX_4_EPOCHS,
                "explicit best mode retains measured reach"
            );
        }
    }
}
