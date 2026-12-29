//! The one reader of a stored RTK run.
//!
//! A run is one of the 20 names of `RTK_RUNS` (`testdata/reference/commands.txt`, section
//! 14), of `RTK_OPTION_RUNS` (section 37) or of `RTK_FIX_RUNS` (section 38), or one of
//! [`RTK_MODE_RUNS`]. [`read_rtk_run`] reads its option file, its three input files, the base
//! position and the base epoch that C gives to its RTK step with each rover epoch
//! ([`base_pairs`]). The tests that compare the RTK engine with the stored C output use this
//! module. It also has `engine_base` and the helper `assert_baseline_residuals`, and the
//! rules of the loss-of-lock and Doppler slips of the four multi-system runs in
//! `assert_events`. A test file uses it as `mod common; mod rtk_harness;` and reaches the
//! shared helpers as `crate::common`.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use rtklib2_core::coord::{EcefPosition, EcefVector, EnuVector, Geodetic};
use std::collections::BTreeMap;

use crate::common::{
    DEVIATION_BOUND, Largest, NANO, POSITION_BOUND, PointErrorMessage, PosLine, RTK_DEFAULT_RUN,
    RTK_DYNAMICS_RUN, RTK_FIX_RUNS, RTK_MOVE_RUN, RTK_OPTION_RUNS, RTK_RATIO_BOUND, RTK_RUNS,
    RtkMessage, RtkTraceEpoch, RtkTraceLine, SNR_MASK_KEYS, STAT_ACCELERATION_BOUND,
    STAT_ANGLE_BOUND, STAT_ATMOSPHERE_BOUND, STAT_BIAS_BOUND, STAT_CHANNEL_BIAS_BOUND,
    STAT_CLOCK_BOUND, STAT_HARDWARE_BIAS_BOUND, STAT_POSITION_BOUND, STAT_RESIDUAL_BOUND,
    STAT_VELOCITY_BOUND, STORED_OUTPUT_HOST, StatEpoch, TRACE_DOPPLER_BOUND, TRACE_INTERVAL_BOUND,
    TRACE_RESIDUAL_BOUND, TRACE_STATE_BOUND, TRACE_VARIANCE_BOUND, assert_pos_values, conf_entries,
    conf_value, parse_pos_lines, read_rtk_run_file, read_stable_or_original_text, satellite_lists,
    satellite_of_c_number, snr_mask_row, testdata,
};
use rtklib2_core::Error;
use rtklib2_core::coord::{covariance_to_ecef, ecef_to_enu, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::post::{Direction, PostInput, PostOptions, process};
use rtklib2_core::rtk::{
    AmbiguityMode, AmbiguityOptions, AmbiguityUse, BaselineConstraint, BaselineResidual,
    DoubleDifference, DoubleDifferencePass, GlonassAmbiguity, Receiver, ResidualKind, Rtk,
    RtkEvent, RtkIonosphere, RtkMode, RtkOptions, RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, Solution, SolutionStatus};
use rtklib2_core::time::Time;
use rtklib2_formats::antex::{AntennaFile, AntennaSetup, read_antenna_file, set_up_antenna};
use rtklib2_formats::pos::{PosHeader, PosWriter};
use rtklib2_formats::rinex::{ObsReadOptions, ObsStation, RinexObs, read_nav_file, read_obs_with};
use std::ops::ControlFlow;

/// The system bits of `pos1-navsys`, in the order of the bits of the system mask of C. C also
/// has a bit 0x80 for LEO: no stored run uses it and `System` has no such system, so the bit
/// is ignored.
const NAVSYS_BITS: [(u32, System); 7] = [
    (0x01, System::Gps),
    (0x02, System::Sbas),
    (0x04, System::Glonass),
    (0x08, System::Galileo),
    (0x10, System::Qzss),
    (0x20, System::BeiDou),
    (0x40, System::Navic),
];

/// The runs of the modes `dgps` and `fixed` with their time step (s), the option `-ti` of
/// their commands. Their files are `rtk_<name>.conf`, `.pos` and `.pos.stat`, the output of
/// the C program built from the reference commit for the option file and the input files
/// that [`rtk_run_inputs`] gives.
pub const RTK_MODE_RUNS: [(&str, Option<f64>); 8] = [
    ("gps_dgps", None),
    ("gps_dgps_reject", None),
    ("multi_dgps_iono", Some(300.0)),
    ("gps_fixed_iono", None),
    ("gps_fixed_dyn", None),
    ("multi_fixed_ar", Some(300.0)),
    ("gps_dgps_dyn", None),
    ("multi_dgps_auto", None),
];

/// Whether `run` is a name of [`RTK_MODE_RUNS`].
fn is_mode_run(run: &str) -> bool {
    RTK_MODE_RUNS.iter().any(|(name, _)| *name == run)
}

/// The three input files of a run, as paths below `testdata/` (the argument of
/// `common::testdata`), in the order rover, base, navigation. Source: `commands.txt`,
/// section 14.
///
/// Panics when `run` is not a name of `RTK_RUNS`, `RTK_OPTION_RUNS`, `RTK_FIX_RUNS` or
/// `RTK_MODE_RUNS`, and is not `RTK_DYNAMICS_RUN`, `RTK_DEFAULT_RUN` or `RTK_MOVE_RUN`.
pub fn rtk_run_inputs(run: &str) -> [&'static str; 3] {
    assert!(
        RTK_RUNS.contains(&run)
            || RTK_OPTION_RUNS.contains(&run)
            || RTK_FIX_RUNS.contains(&run)
            || run == RTK_DYNAMICS_RUN
            || run == RTK_DEFAULT_RUN
            || run == RTK_MOVE_RUN
            || is_mode_run(run),
        "not a stored RTK run: {run:?}"
    );
    if run == RTK_MOVE_RUN {
        [
            "rinex/WUT000XXX_R_20253310857_05M_01S_MO.rnx",
            "rinex/JOZE00XXX_R_20253310857_05M_01S_MO.rnx",
            "rinex/JOZE3310_cut.25P",
        ]
    } else if run == "gps_intp" {
        [
            "rinex/07590920.05o",
            "rinex/30400920_60s.05o",
            "rinex/07590920.05n",
        ]
    } else if run.starts_with("gps_") {
        [
            "rinex/07590920.05o",
            "rinex/30400920.05o",
            "rinex/07590920.05n",
        ]
    } else {
        [
            "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
            "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
            "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
        ]
    }
}

/// The time step of the run `run` (s), the option `-ti` of its command: that of
/// [`RTK_MODE_RUNS`] (`commands.txt`, section 67), or 330 s for `gps_ar_gap` (section 38
/// (b)).
pub fn run_time_step(run: &str) -> Option<f64> {
    let mode_step = RTK_MODE_RUNS.iter().find(|(name, _)| *name == run);
    mode_step
        .and_then(|(_, step)| *step)
        .or_else(|| (run == "gps_ar_gap").then_some(330.0))
}

/// The observation file `path` below `testdata/`, with the epochs of the step `step` (s) of
/// the option `-ti`, if one. The reader takes the step, so that a kept epoch gets the slip
/// flags of the epochs that are left out, as in the C program.
pub fn read_obs_step(path: &str, step: Option<f64>) -> RinexObs {
    let mut options = ObsReadOptions::default();
    options.interval = step;
    let file =
        std::fs::File::open(testdata(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    read_obs_with(std::io::BufReader::new(file), &options)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The systems of the bit mask `pos1-navsys`, in the order of the bits (see `NAVSYS_BITS`).
pub fn navsys_systems(mask: u32) -> Vec<System> {
    NAVSYS_BITS
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .map(|&(_, system)| system)
        .collect()
}

/// The base epoch of each rover epoch, as [`process`] pairs them: an index into `base`, `None`
/// where the engine gets an epoch without records. The tests that call the engine themselves
/// take their base epochs from it. The rover epochs go in without records, so that no
/// filter runs.
pub fn base_pairs(rover: &[ObsEpoch], base: &[ObsEpoch], interpolate: bool) -> Vec<Option<usize>> {
    let times: Vec<ObsEpoch> = rover
        .iter()
        .map(|epoch| ObsEpoch {
            time: epoch.time,
            satellites: Vec::new(),
            code_selection: None,
        })
        .collect();
    let mut options = RtkOptions::default();
    options.interpolate_base = interpolate;
    let navigation = Navigation::new(Vec::new(), None);
    let nowhere = EcefPosition::from_raw([0.0; 3]);
    let input = PostInput::relative(&times, base, nowhere, &navigation);
    let mut pairs = Vec::new();
    process(&input, &PostOptions::relative(options), &mut |step| {
        let paired = step
            .base
            .and_then(|paired| base.iter().position(|epoch| std::ptr::eq(epoch, paired)));
        pairs.push(paired);
        ControlFlow::Continue(())
    })
    .expect("options");
    pairs
}

/// A stored RTK run, read from its option file and its input files.
pub struct RtkRun {
    /// The option file as `(key, value)` pairs, in the order of the file.
    pub conf: Vec<(String, String)>,
    /// The systems of `pos1-navsys`.
    pub systems: Vec<System>,
    /// The rover epochs.
    pub rover: Vec<ObsEpoch>,
    /// The base epochs.
    pub base: Vec<ObsEpoch>,
    /// The navigation data.
    pub nav: Navigation,
    /// The base position (ECEF, m): `ant2-pos1` to `ant2-pos3`.
    pub base_position: EcefPosition,
    /// The index in `base` of the base epoch of each rover epoch (see [`base_pairs`]).
    pub pairs: Vec<Option<usize>>,
    /// The station values of the headers of the rover file and the base file.
    pub stations: [ObsStation; 2],
}

impl RtkRun {
    /// The base epoch of the rover epoch `index`, `None` when C has no base record for it.
    pub fn base_epoch(&self, index: usize) -> Option<&ObsEpoch> {
        self.pairs[index].map(|base| &self.base[base])
    }

    /// The base epoch that the engine gets with the rover epoch `index`: the paired epoch (a
    /// clone), or an epoch without records at the rover time when C has none. C then gets a
    /// base record count of 0. In `gps_intp` that epoch (the last one) ends at the single
    /// point position (without dynamics), before the test of the base records.
    pub fn engine_base(&self, index: usize) -> ObsEpoch {
        self.base_epoch(index).cloned().unwrap_or_else(|| ObsEpoch {
            time: self.rover[index].time,
            satellites: Vec::new(),
            code_selection: None,
        })
    }
}

/// Reads a run of `RTK_RUNS`, `RTK_OPTION_RUNS`, `RTK_FIX_RUNS`, `RTK_MODE_RUNS`,
/// `RTK_DYNAMICS_RUN`, `RTK_DEFAULT_RUN` or `RTK_MOVE_RUN`: the option file, the files of
/// [`rtk_run_inputs`], the base position, the systems and the pairs. It asserts
/// `ant2-postype=xyz`. The pairs use the time interpolation rule when `misc-timeinterp` is
/// `on`. A run with a time step ([`run_time_step`]) keeps only the epochs of that step, of
/// both receivers.
pub fn read_rtk_run(run: &str) -> RtkRun {
    let conf = conf_entries(&read_rtk_run_file(run, ".conf"));
    assert_eq!(
        conf_value(&conf, "ant2-postype"),
        "xyz",
        "base position of {run}"
    );
    let coordinate = |key: &str| -> f64 {
        conf_value(&conf, key)
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("{key} of {run} is not a number"))
    };
    let base_position = EcefPosition::from_raw([
        coordinate("ant2-pos1"),
        coordinate("ant2-pos2"),
        coordinate("ant2-pos3"),
    ]);
    let mask: u32 = conf_value(&conf, "pos1-navsys")
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("pos1-navsys of {run} is not a number"));
    let [rover_path, base_path, nav_path] = rtk_run_inputs(run);
    let step = run_time_step(run);
    let (rover, base) = (
        read_obs_step(rover_path, step),
        read_obs_step(base_path, step),
    );
    let stations = [rover.station, base.station];
    let (rover, base) = (rover.epochs, base.epochs);
    let nav = read_nav_file(testdata(nav_path))
        .unwrap_or_else(|error| panic!("navigation file of {run}: {error}"));
    let interpolate = conf_value(&conf, "misc-timeinterp").trim() == "on";
    let pairs = base_pairs(&rover, &base, interpolate);
    RtkRun {
        conf,
        systems: navsys_systems(mask),
        rover,
        base,
        nav,
        base_position,
        pairs,
        stations,
    }
}

/// The largest absolute difference of each named field with its epoch, for the print of the
/// information of a comparison. A field named in `information` is recorded and printed like
/// the others, but a comparison asserts nothing for it (`assert_within` and `assert_optional`
/// skip the bound and the `None` check).
#[derive(Default)]
pub struct FieldLargest {
    fields: BTreeMap<&'static str, (f64, usize)>,
    information: &'static [&'static str],
}

impl FieldLargest {
    /// A record whose fields in `information` are information only.
    pub fn with_information(information: &'static [&'static str]) -> Self {
        FieldLargest {
            fields: BTreeMap::new(),
            information,
        }
    }

    fn is_information(&self, field: &str) -> bool {
        self.information.contains(&field)
    }

    /// Adds one difference of `field` at the epoch `index`.
    pub fn add(&mut self, field: &'static str, index: usize, difference: f64) {
        let entry = self.fields.entry(field).or_insert((0.0, index));
        if difference > entry.0 {
            *entry = (difference, index);
        }
    }

    /// Prints the largest difference of every field, with its epoch, after the run name.
    pub fn print(&self, run: &str) {
        for (field, (value, index)) in &self.fields {
            println!("{run}: largest difference of {field}: {value:.3e} at epoch {index}");
        }
    }
}

/// Adds `difference` of `field` to `largest` and asserts that it is within `bound`.
fn assert_within(
    (context, index): (&str, usize),
    field: &'static str,
    difference: f64,
    bound: f64,
    largest: &mut FieldLargest,
) {
    largest.add(field, index, difference);
    if largest.is_information(field) {
        return;
    }
    assert!(
        difference <= bound,
        "{context}epoch {index}: {field} differs by {difference} (bound {bound})"
    );
}

/// The absolute difference of a view value and a C value, `None` read as 0.0.
fn optional_difference(port: Option<f64>, c: f64) -> f64 {
    (port.unwrap_or(0.0) - c).abs()
}

/// Compares a view value with a C value, `None` read as 0.0. A `None` pairs with the C value
/// 0.0 exactly.
fn assert_optional(
    place: (&str, usize),
    field: &'static str,
    port: Option<f64>,
    c: f64,
    bound: f64,
    largest: &mut FieldLargest,
) {
    if port.is_none() && !largest.is_information(field) {
        assert_eq!(
            c, 0.0,
            "{}epoch {}: {field} is None, C has {c}",
            place.0, place.1
        );
    }
    assert_within(place, field, optional_difference(port, c), bound, largest);
}

/// The systems of the clock values 1 to 5 that `$CLK` prints, in this order: the time offsets
/// GLONASS, Galileo, BeiDou, NavIC and QZSS from GPS (the QZSS value exists only with the QZSS
/// time option of RTKLIB-EX, which its source turns on).
const CLOCK_OFFSET_SYSTEMS: [System; 5] = [
    System::Glonass,
    System::Galileo,
    System::BeiDou,
    System::Navic,
    System::Qzss,
];

/// The status views of `rtk` after a call that gave `solution`, against the status epoch `c`.
/// The asserts are exact (`==`) for the identities of the float solution and for the values
/// that C prints as the constant 0.0 (bullets c, g and h), and within the `STAT_*` bounds for
/// the other printed numbers. Panics on a difference; `largest` gets every difference.
///
/// `variance_bound`: the bound of the field "$SAT variance" (m^2).
///
/// Limit: with dynamics on, the velocity identity (`states.velocity` is the velocity of the
/// solution) holds only for a solution that passed the state update of C; the `Single`
/// solution after the age error returns before it, so the identity would not hold for it. No
/// run that this helper checks has dynamics on with a `Single` solution: `rtk_gps_static.pos`
/// and `rtk_multi_static.pos` have only Q2 lines, and `gps_kin` is checked only at epoch 0
/// (Q2).
///
/// * a. Every view has `options.frequencies` entries, or 1 entry with the ionosphere-free
///   combination.
/// * b. `states.position` equals `solution.position` for a `Float` or `Dgps` solution: a
///   `Fix` solution has the position of the fixed states, and after the age error C returns
///   before the state update, and with no base record C keeps the single point solution.
///   `$POS` is compared with `states.position` in every case (C prints the state), and its
///   three last columns with the position of `fixed_states()`, 0 before the first fix.
/// * c. `$VELACC` without dynamics: the velocity of the solution in east, north and up, at
///   the position of the solution, against the C velocity (`None` pairs with 0.0 exactly);
///   the three C accelerations are 0.0 exactly.
/// * d. `$CLK`: the clock bias of the solution in ns against the first clock value, and the
///   offsets of the systems of [`CLOCK_OFFSET_SYSTEMS`] in ns against clock values 1 to 5
///   (0.0 for a system that the solution does not list).
/// * g. `$TROP` (printed only when the troposphere is estimated). With
///   `options.troposphere == Model` the status epoch has no `$TROP` line and
///   `states.troposphere` is `[None, None]`. Otherwise the receivers of the `$TROP` lines are
///   1 and 2 in this order, the zenith delay of each is compared with
///   `states.troposphere[r][0]` within `STAT_ATMOSPHERE_BOUND` (`%.4f`), and the fixed column
///   is exactly 0.0 (no run that estimates the troposphere has a search).
/// * h. `$ION` (printed only when the ionosphere is estimated, before `$TROP`). Without
///   `options.ionosphere == Estimate` the status epoch has no `$ION` line and every view has
///   `ionosphere` `None`. Otherwise the satellites of the `$ION` lines are those of the views
///   with `spp_valid`, in order; the azimuth and the elevation (deg) are compared within
///   `STAT_ANGLE_BOUND` as for `$SAT`, the delay with `view.ionosphere` within
///   `STAT_ATMOSPHERE_BOUND` (`%.4f`), and the fixed column is exactly 0.0 (as for bullet g).
pub fn assert_status_views(
    context: &str,
    index: usize,
    rtk: &Rtk,
    solution: &Solution,
    c: &StatEpoch,
    largest: &mut FieldLargest,
    variance_bound: f64,
) {
    let place = (context, index);
    let options = rtk.options();
    let states = rtk.states();
    // a: the identities of the float solution
    if matches!(
        solution.status,
        SolutionStatus::Float | SolutionStatus::Dgps
    ) {
        assert_eq!(
            states.position,
            Some(solution.position),
            "{context}epoch {index}"
        );
    }
    if options.dynamics {
        let velocity = solution.velocity.map(|v| v.ecef);
        assert_eq!(
            states.velocity, velocity,
            "{context}epoch {index}: velocity"
        );
        if options.mode == RtkMode::Static {
            let acceleration = Some([1e-6; 3]); // start variance of the acceleration state
            assert_eq!(states.acceleration, acceleration, "{context}epoch {index}");
        }
    } else {
        assert_eq!(states.velocity, None, "{context}epoch {index}: velocity");
        assert_eq!(
            states.acceleration, None,
            "{context}epoch {index}: acceleration"
        );
    }
    // b: `$POS`
    let position = states.position.expect("a position");
    for (value, wanted) in position.as_array().iter().zip(&c.position) {
        let difference = (value - wanted).abs();
        assert_within(place, "$POS", difference, STAT_POSITION_BOUND, largest);
    }
    let fixed = rtk
        .fixed_states()
        .and_then(|states| states.position)
        .map_or([0.0; 3], |position| position.into_array());
    for (value, wanted) in fixed.iter().zip(&c.fixed_position) {
        let difference = (value - wanted).abs();
        assert_within(
            place,
            "$POS fixed",
            difference,
            STAT_POSITION_BOUND,
            largest,
        );
    }
    // c: `$VELACC`
    if options.dynamics {
        let geodetic = ecef_to_geodetic(&solution.position);
        let blocks = [
            (
                "$VELACC velocity",
                states.velocity,
                c.velocity,
                STAT_VELOCITY_BOUND,
            ),
            (
                "$VELACC acceleration",
                states.acceleration,
                c.acceleration,
                STAT_ACCELERATION_BOUND,
            ),
        ];
        for (field, ecef, wanted, bound) in blocks {
            let enu =
                ecef_to_enu(&geodetic, &EcefVector::from_raw(ecef.expect("a block"))).into_array();
            for (value, wanted) in enu.iter().zip(&wanted) {
                assert_within(place, field, (value - wanted).abs(), bound, largest);
            }
        }
    } else {
        // `$VELACC` without dynamics
        let geodetic = ecef_to_geodetic(&solution.position);
        match solution.velocity {
            Some(velocity) => {
                let enu = ecef_to_enu(&geodetic, &EcefVector::from_raw(velocity.ecef)).into_array();
                for (value, wanted) in enu.iter().zip(&c.velocity) {
                    let difference = (value - wanted).abs();
                    assert_within(
                        place,
                        "$VELACC velocity",
                        difference,
                        STAT_VELOCITY_BOUND,
                        largest,
                    );
                }
            }
            None => assert_eq!(c.velocity, [0.0; 3], "{context}epoch {index}: velocity"),
        }
        assert_eq!(
            c.acceleration, [0.0; 3],
            "{context}epoch {index}: acceleration"
        ); // C prints the constant 0.0
    }
    // the columns of `$VELACC` with the fixed values: those of `fixed_states()`, 0 before the
    // first fix and without dynamics
    let geodetic = ecef_to_geodetic(&solution.position);
    let fixed_states = rtk.fixed_states();
    let blocks = [
        (
            "$VELACC fixed velocity",
            fixed_states.as_ref().and_then(|states| states.velocity),
            c.fixed_velocity,
            STAT_VELOCITY_BOUND,
        ),
        (
            "$VELACC fixed acceleration",
            fixed_states.as_ref().and_then(|states| states.acceleration),
            c.fixed_acceleration,
            STAT_ACCELERATION_BOUND,
        ),
    ];
    for (field, ecef, wanted, bound) in blocks {
        let ecef = EcefVector::from_raw(ecef.unwrap_or([0.0; 3]));
        let enu = ecef_to_enu(&geodetic, &ecef).into_array();
        for (value, wanted) in enu.iter().zip(&wanted) {
            assert_within(place, field, (value - wanted).abs(), bound, largest);
        }
    }
    // `$CLK`
    let [clock, offsets @ ..] = &c.clock;
    let bias = (solution.clock_bias * NANO - clock).abs();
    assert_within(place, "$CLK clock", bias, STAT_CLOCK_BOUND, largest);
    for (system, wanted) in CLOCK_OFFSET_SYSTEMS.iter().zip(offsets) {
        let offset = solution
            .time_offsets
            .iter()
            .find(|entry| entry.system == *system)
            .map_or(0.0, |entry| entry.offset);
        let difference = (offset * NANO - wanted).abs();
        assert_within(place, "$CLK offset", difference, STAT_CLOCK_BOUND, largest);
    }
    let views = rtk.satellites();
    // h: `$ION`
    if options.ionosphere != RtkIonosphere::Estimate {
        assert!(
            c.ionosphere.is_empty(),
            "{context}epoch {index}: $ION lines"
        );
        assert!(
            views.iter().all(|view| view.ionosphere.is_none()),
            "{context}epoch {index}: ionosphere"
        );
    } else {
        let listed: Vec<_> = views.iter().filter(|view| view.spp_valid).collect();
        let satellites: Vec<_> = listed.iter().map(|view| view.satellite).collect();
        let wanted: Vec<_> = c.ionosphere.iter().map(|i| i.satellite).collect();
        assert_eq!(satellites, wanted, "{context}epoch {index}: the $ION list");
        for (view, i) in listed.into_iter().zip(&c.ionosphere) {
            let angle = |value: Option<f64>| value.expect("an angle").to_degrees();
            assert_within(
                place,
                "$ION azimuth",
                (angle(view.azimuth) - i.azimuth).abs(),
                STAT_ANGLE_BOUND,
                largest,
            );
            assert_within(
                place,
                "$ION elevation",
                (angle(view.elevation) - i.elevation).abs(),
                STAT_ANGLE_BOUND,
                largest,
            );
            assert_optional(
                place,
                "$ION delay",
                view.ionosphere,
                i.delay,
                STAT_ATMOSPHERE_BOUND,
                largest,
            );
            assert_eq!(
                i.fixed_delay, 0.0,
                "{context}epoch {index}: $ION fixed delay"
            ); // the fixed column is 0.0 (the run has no search)
        }
    }
    // g: `$TROP`
    if options.troposphere == RtkTroposphere::Model {
        assert!(
            c.troposphere.is_empty(),
            "{context}epoch {index}: $TROP lines"
        );
        assert_eq!(
            states.troposphere,
            [None, None],
            "{context}epoch {index}: troposphere"
        );
    } else {
        let receivers: Vec<u8> = c.troposphere.iter().map(|t| t.receiver).collect();
        assert_eq!(receivers, [1, 2], "{context}epoch {index}: $TROP receivers");
        for (view, t) in states.troposphere.iter().zip(&c.troposphere) {
            assert_optional(
                place,
                "$TROP delay",
                view.map(|values| values[0]),
                t.delay,
                STAT_ATMOSPHERE_BOUND,
                largest,
            );
            assert_eq!(
                t.fixed_delay, 0.0,
                "{context}epoch {index}: $TROP fixed delay"
            ); // the fixed column is 0.0 (the run has no search)
        }
    }
    // i: `$HWBIAS`
    let fixed_bias = rtk.fixed_states().map_or([None; 2], |s| s.glonass_bias);
    if options.ambiguity.glonass != GlonassAmbiguity::AutoCalibration
        || !options.systems.contains(&System::Glonass)
    {
        assert!(
            c.hardware_bias.is_empty(),
            "{context}epoch {index}: $HWBIAS lines"
        );
        assert_eq!(
            states.glonass_bias, [None; 2],
            "{context}epoch {index}: bias"
        );
    } else {
        let frequencies: Vec<usize> = c.hardware_bias.iter().map(|b| b.frequency).collect();
        let wanted: Vec<usize> = (1..=options.frequencies.min(2)).collect();
        assert_eq!(frequencies, wanted, "{context}epoch {index}: $HWBIAS list");
        for b in &c.hardware_bias {
            let f = b.frequency - 1;
            for (field, port, wanted) in [
                ("$HWBIAS bias", states.glonass_bias[f], b.bias),
                ("$HWBIAS fixed bias", fixed_bias[f], b.fixed_bias),
            ] {
                let difference = (port.unwrap_or(0.0) - wanted).abs();
                assert_within(place, field, difference, STAT_HARDWARE_BIAS_BOUND, largest);
            }
        }
    }
    // d: the list of `$SAT`
    let counted = match options.ionosphere {
        RtkIonosphere::IonoFree => 1,
        _ => options.frequencies,
    };
    assert!(
        views.iter().all(|view| view.frequencies.len() == counted),
        "{context}epoch {index}"
    );
    let listed: Vec<_> = views
        .iter()
        .filter(|view| view.spp_valid)
        .flat_map(|view| {
            view.frequencies
                .iter()
                .enumerate()
                .map(move |(f, status)| (view, f, status))
        })
        .collect();
    let keys: Vec<_> = listed
        .iter()
        .map(|(view, f, _)| (view.satellite, f + 1))
        .collect();
    let wanted: Vec<_> = c
        .satellites
        .iter()
        .map(|s| (s.satellite, usize::from(s.frequency)))
        .collect();
    assert_eq!(keys, wanted, "{context}epoch {index}: the $SAT list");
    for ((view, _, status), c) in listed.into_iter().zip(&c.satellites) {
        let what = |name: &str| {
            format!(
                "{context}epoch {index}: {} L{} {name}",
                c.satellite, c.frequency
            )
        };
        // e: the integer fields
        assert_eq!(status.valid, c.valid, "{}", what("valid"));
        assert_eq!(status.slip, c.slip, "{}", what("slip"));
        assert_eq!(status.lock, c.lock, "{}", what("lock"));
        assert_eq!(status.outage, c.outage, "{}", what("outage"));
        assert_eq!(status.slip_count, c.slip_count, "{}", what("slip count"));
        assert_eq!(
            status.reject_count,
            c.reject_count,
            "{}",
            what("reject count")
        );
        assert_eq!(
            format!("{:.0}", status.snr_rover.unwrap_or(0.0)),
            format!("{:.0}", c.snr),
            "{}",
            what("snr")
        );
        let fix = match status.ambiguity {
            AmbiguityUse::NotUsed => 0,
            AmbiguityUse::LeftOut => 1,
            AmbiguityUse::Used => 2,
            AmbiguityUse::Held => 3,
            other => panic!("{}: {other:?}", what("fix")),
        };
        assert_eq!(fix, c.fix, "{}", what("fix"));
        let bias = status.channel_bias.unwrap_or(0.0);
        let difference = (bias - c.icbias).abs();
        assert!(
            difference <= STAT_CHANNEL_BIAS_BOUND,
            "{}: {bias}",
            what("icbias")
        );
        // f: the numbers
        let angle = |value: Option<f64>| value.expect("an angle").to_degrees();
        assert_within(
            place,
            "$SAT azimuth",
            (angle(view.azimuth) - c.azimuth).abs(),
            STAT_ANGLE_BOUND,
            largest,
        );
        assert_within(
            place,
            "$SAT elevation",
            (angle(view.elevation) - c.elevation).abs(),
            STAT_ANGLE_BOUND,
            largest,
        );
        let numbers = [
            (
                "$SAT resp",
                status.code_residual,
                c.code_residual,
                STAT_RESIDUAL_BOUND,
            ),
            (
                "$SAT resc",
                status.phase_residual,
                c.phase_residual,
                STAT_RESIDUAL_BOUND,
            ),
            ("$SAT bias", status.bias, c.bias, STAT_BIAS_BOUND),
        ];
        for (field, port, wanted, bound) in numbers {
            assert_optional(place, field, port, wanted, bound, largest);
        }
        let field = "$SAT variance";
        let variance = (status.bias_variance, c.bias_variance);
        assert_optional(
            place,
            field,
            variance.0,
            variance.1,
            variance_bound,
            largest,
        );
    }
}

/// The rows of `rows` against the `3 sat=` lines of the trace epoch `c`. `iterations` is the
/// count of iteration passes of the run (`pos2-niter`). C has no pass marker, and the helper
/// takes the rows as `iterations` parts of `Iteration(k)`, k from 0, then one `PostFit` part,
/// all of equal length. That is the C order only for an epoch where every pass ran and kept
/// the same double differences: true in every epoch of `gps_nodyn`. It is not true when the
/// outlier test rejects other double differences in another pass (`gps_kin`, epoch 00:03:30:
/// 4 lines, then 8), or when the epoch ends inside the iteration loop or after a pass with
/// rows; the helper panics on such an epoch. An epoch without rows passes when C has no line.
/// Panics on a difference; `largest` gets every difference.
pub fn assert_double_differences(
    context: &str,
    index: usize,
    rows: &[DoubleDifference],
    iterations: u32,
    c: &RtkTraceEpoch,
    largest: &mut FieldLargest,
) {
    let place = (context, index);
    let lines: Vec<_> = c
        .lines
        .iter()
        .filter_map(|line| match line {
            RtkTraceLine::DoubleDifference(line) => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows.len(),
        lines.len(),
        "{context}epoch {index}: the number of rows"
    );
    let parts = iterations as usize + 1;
    let size = rows.len() / parts;
    assert_eq!(
        size * parts,
        rows.len(),
        "{context}epoch {index}: the rows do not split into {parts} equal passes"
    );
    for (k, part) in rows.chunks(size.max(1)).enumerate() {
        let pass = match u32::try_from(k) {
            Ok(k) if k < iterations => DoubleDifferencePass::Iteration(k),
            _ => DoubleDifferencePass::PostFit,
        };
        assert!(
            part.iter().all(|row| row.pass == pass),
            "{context}epoch {index}: pass {k} is not {pass:?}"
        );
    }
    for (row, line) in rows.iter().zip(lines) {
        let what = |name: &str| {
            format!(
                "{context}epoch {index}: {}-{} {name}",
                line.reference, line.satellite
            )
        };
        assert_eq!(
            Some(row.reference),
            satellite_of_c_number(line.reference),
            "{}",
            what("reference")
        );
        assert_eq!(
            Some(row.satellite),
            satellite_of_c_number(line.satellite),
            "{}",
            what("satellite")
        );
        let kind = if line.code {
            ResidualKind::Code
        } else {
            ResidualKind::Phase
        };
        assert_eq!(row.kind, kind, "{}", what("kind"));
        assert_eq!(
            row.frequency + 1,
            usize::from(line.frequency),
            "{}",
            what("frequency")
        );
        assert_eq!(row.lock, line.lock, "{}", what("lock"));
        assert_eq!(line.icbias, 0.0, "{}", what("icb"));
        let residual = (row.residual - line.residual).abs();
        assert_within(place, "v", residual, TRACE_RESIDUAL_BOUND, largest);
        let reference = (row.reference_variance - line.reference_variance).abs();
        assert_within(
            place,
            "R reference",
            reference,
            TRACE_VARIANCE_BOUND,
            largest,
        );
        let other = (row.satellite_variance - line.satellite_variance).abs();
        assert_within(place, "R satellite", other, TRACE_VARIANCE_BOUND, largest);
        assert_optional(place, "x", row.bias, line.bias, TRACE_STATE_BOUND, largest);
        let variance = (row.bias_variance, line.bias_variance);
        assert_optional(
            place,
            "P",
            variance.0,
            variance.1,
            TRACE_STATE_BOUND,
            largest,
        );
    }
}

/// The baseline length rows of one call against the `3 constbl` lines of the trace epoch `c`.
/// C writes one line for each double difference step with a baseline constraint: first the
/// `iterations` passes of the iteration loop, then the post-fit pass. The counts of rows and
/// lines are equal; row `k` has the pass `Iteration(k)` for `k` below `iterations` and
/// `PostFit` for `k` equal to `iterations`; the residual is within `TRACE_RESIDUAL_BOUND`
/// (field "constbl v") and the variance within `TRACE_VARIANCE_BOUND` (field "constbl R") of
/// the line. An epoch without lines and without rows passes. Panics on a difference;
/// `largest` gets every difference.
pub fn assert_baseline_residuals(
    context: &str,
    index: usize,
    rows: &[BaselineResidual],
    iterations: u32,
    c: &RtkTraceEpoch,
    largest: &mut FieldLargest,
) {
    let place = (context, index);
    let lines: Vec<(f64, f64)> = c
        .lines
        .iter()
        .filter_map(|line| match line {
            RtkTraceLine::BaselineConstraint { residual, variance } => Some((*residual, *variance)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows.len(),
        lines.len(),
        "{context}epoch {index}: the number of baseline rows"
    );
    for (k, (row, (residual, variance))) in rows.iter().zip(lines).enumerate() {
        let pass = match u32::try_from(k) {
            Ok(k) if k < iterations => DoubleDifferencePass::Iteration(k),
            _ => DoubleDifferencePass::PostFit,
        };
        assert_eq!(
            row.pass, pass,
            "{context}epoch {index}: pass of baseline row {k}"
        );
        assert_within(
            place,
            "constbl v",
            (row.residual - residual).abs(),
            TRACE_RESIDUAL_BOUND,
            largest,
        );
        assert_within(
            place,
            "constbl R",
            (row.variance - variance).abs(),
            TRACE_VARIANCE_BOUND,
            largest,
        );
    }
}

/// The events of one call against the message, reset and outage lines of the trace epoch `c`.
/// C side: the lines of `c.lines` that are `Message`, `PositionReset` or `OutageReset`, in
/// file order. Port side: all `events`, in order. The counts are equal and the pairs have the
/// same kind. The kinds with a field rule (six kinds of the stored runs and two more of the
/// multi-system runs), the printed frequency being the port frequency plus 1 in each:
///
/// * `PointPositionFailed` with `GdopError`: the gdop with one decimal is the same text.
/// * `AgeOfDifferential`: the age with one decimal is the same text.
/// * `SlipGeometryFree`: satellite, frequency, and the jump within `TRACE_RESIDUAL_BOUND`.
/// * `OutlierRejected`: both satellites, the kind (`P` is `Code`), frequency, and the
///   residual within `TRACE_RESIDUAL_BOUND`.
/// * `LargeResidual`: both satellites (`None` pairs with 0), the kind (`L` is `Phase`, `P` is
///   `Code`, `C` is `BaselineLength`), frequency, the residual and sigma within
///   `TRACE_RESIDUAL_BOUND`.
/// * `OutageReset`: satellite, frequency and count.
/// * `SlipLossOfLock` with `SlipForward`: satellite, the receiver (the rover is 1 and the
///   base is 2), frequency, the indicator bits `lli`, and `backward` is `false` (the engine
///   runs forward).
/// * `SlipDoppler`: satellite, receiver and frequency as above, the difference and the mean
///   within `TRACE_DOPPLER_BOUND` and the interval within `TRACE_INTERVAL_BOUND`.
///
/// Any other kind on either side panics with both items and the text "no field rule (or the
/// kinds differ)". `largest` gets each number difference, and the absolute differences of
/// gdop and age as information. Panics on a difference.
pub fn assert_events(
    context: &str,
    index: usize,
    events: &[RtkEvent],
    c: &RtkTraceEpoch,
    largest: &mut FieldLargest,
) {
    let lines: Vec<&RtkTraceLine> = c
        .lines
        .iter()
        .filter(|line| {
            matches!(
                line,
                RtkTraceLine::Message { .. }
                    | RtkTraceLine::PositionReset { .. }
                    | RtkTraceLine::OutageReset { .. }
            )
        })
        .collect();
    assert_eq!(
        events.len(),
        lines.len(),
        "{context}epoch {index}: the number of events {events:?} against {lines:?}"
    );
    let place = (context, index);
    for (event, line) in events.iter().zip(lines) {
        let what =
            |name: &str| format!("{context}epoch {index}: {event:?} against {line:?}: {name}");
        // a port satellite equals the satellite of a C number
        let same_satellite = |port: &Satellite, number: u8, name: &str| {
            assert_eq!(Some(*port), satellite_of_c_number(number), "{}", what(name));
        };
        // the port frequency (from 0) plus 1 is the printed frequency
        let same_frequency = |frequency: usize, printed: u8| {
            assert_eq!(frequency + 1, usize::from(printed), "{}", what("frequency"));
        };
        // the printed receiver of C: the rover is 1 and the base is 2 (the same for the
        // Doppler slip and the loss-of-lock slip)
        let same_receiver = |port: &Receiver, printed: u8| {
            let wanted = match port {
                Receiver::Rover => 1,
                Receiver::Base => 2,
            };
            assert_eq!(wanted, printed, "{}", what("receiver"));
        };
        let message = match line {
            RtkTraceLine::Message { message, .. } => Some(message),
            _ => None,
        };
        match (event, message, line) {
            (
                RtkEvent::PointPositionFailed {
                    error: Error::BadGeometry { gdop: Some(got) },
                },
                Some(RtkMessage::PointPositionError(PointErrorMessage::GdopError { gdop, .. })),
                _,
            ) => {
                assert_eq!(
                    format!("{got:.1}"),
                    format!("{gdop:.1}"),
                    "{}",
                    what("gdop")
                );
                largest.add("event gdop", index, (got - gdop).abs());
            }
            (
                RtkEvent::AgeOfDifferential { age },
                Some(RtkMessage::AgeOfDifferentialError { age: wanted }),
                _,
            ) => {
                assert_eq!(
                    format!("{age:.1}"),
                    format!("{wanted:.1}"),
                    "{}",
                    what("age")
                );
                largest.add("event age", index, (age - wanted).abs());
            }
            (
                RtkEvent::SlipGeometryFree {
                    satellite: port_satellite,
                    frequency,
                    jump,
                },
                Some(RtkMessage::SlipGeometryFree {
                    satellite: number,
                    frequency: printed,
                    jump: wanted,
                }),
                _,
            ) => {
                same_satellite(port_satellite, *number, "satellite");
                same_frequency(*frequency, *printed);
                let difference = (jump - wanted).abs();
                assert_within(
                    place,
                    "event jump",
                    difference,
                    TRACE_RESIDUAL_BOUND,
                    largest,
                );
            }
            (
                RtkEvent::OutlierRejected {
                    reference,
                    satellite: port_satellite,
                    kind,
                    frequency,
                    residual,
                },
                Some(RtkMessage::OutlierRejected {
                    reference: c_reference,
                    satellite: number,
                    code,
                    frequency: printed,
                    residual: wanted,
                }),
                _,
            ) => {
                same_satellite(reference, *c_reference, "reference");
                same_satellite(port_satellite, *number, "satellite");
                let wanted_kind = if *code {
                    ResidualKind::Code
                } else {
                    ResidualKind::Phase
                };
                assert_eq!(*kind, wanted_kind, "{}", what("kind"));
                same_frequency(*frequency, *printed);
                let difference = (residual - wanted).abs();
                assert_within(
                    place,
                    "event residual",
                    difference,
                    TRACE_RESIDUAL_BOUND,
                    largest,
                );
            }
            (
                RtkEvent::LargeResidual {
                    reference,
                    satellite: port_satellite,
                    kind,
                    frequency,
                    residual,
                    sigma,
                },
                Some(RtkMessage::LargeResidual {
                    reference: c_reference,
                    satellite: number,
                    kind: letter,
                    frequency: printed,
                    residual: wanted,
                    sigma: wanted_sigma,
                }),
                _,
            ) => {
                let pairs = |port: &Option<_>, number: u8| match port {
                    Some(port) => satellite_of_c_number(number) == Some(*port),
                    None => number == 0,
                };
                assert!(pairs(reference, *c_reference), "{}", what("reference"));
                assert!(pairs(port_satellite, *number), "{}", what("satellite"));
                let wanted_kind = match letter {
                    'L' => ResidualKind::Phase,
                    'P' => ResidualKind::Code,
                    'C' => ResidualKind::BaselineLength,
                    other => panic!("{}", what(&format!("kind letter {other:?}"))),
                };
                assert_eq!(*kind, wanted_kind, "{}", what("kind"));
                same_frequency(*frequency, *printed);
                let difference = (residual - wanted).abs();
                assert_within(
                    place,
                    "event residual",
                    difference,
                    TRACE_RESIDUAL_BOUND,
                    largest,
                );
                let difference = (sigma - wanted_sigma).abs();
                assert_within(
                    place,
                    "event sigma",
                    difference,
                    TRACE_RESIDUAL_BOUND,
                    largest,
                );
            }
            (
                RtkEvent::OutageReset {
                    satellite: port_satellite,
                    frequency,
                    count,
                },
                _,
                RtkTraceLine::OutageReset {
                    satellite: number,
                    frequency: printed,
                    count: wanted,
                },
            ) => {
                same_satellite(port_satellite, *number, "satellite");
                same_frequency(*frequency, *printed);
                assert_eq!(count, wanted, "{}", what("count"));
            }
            (
                RtkEvent::SlipLossOfLock {
                    satellite: port_satellite,
                    receiver,
                    frequency,
                    lli,
                    backward,
                },
                Some(RtkMessage::SlipForward {
                    satellite: number,
                    receiver: printed_receiver,
                    frequency: printed,
                    lli: wanted,
                }),
                _,
            ) => {
                same_satellite(port_satellite, *number, "satellite");
                same_receiver(receiver, *printed_receiver);
                same_frequency(*frequency, *printed);
                assert_eq!(lli, wanted, "{}", what("lli"));
                assert!(!backward, "{}", what("backward"));
            }
            (
                RtkEvent::SlipDoppler {
                    satellite: port_satellite,
                    receiver,
                    frequency,
                    difference,
                    offset,
                    interval,
                },
                Some(RtkMessage::SlipDoppler {
                    satellite: number,
                    receiver: printed_receiver,
                    frequency: printed,
                    difference: wanted_difference,
                    offset: wanted_offset,
                    interval: wanted_interval,
                }),
                _,
            ) => {
                same_satellite(port_satellite, *number, "satellite");
                same_receiver(receiver, *printed_receiver);
                same_frequency(*frequency, *printed);
                let bound = TRACE_DOPPLER_BOUND;
                let field = "event doppler difference";
                assert_within(
                    place,
                    field,
                    (difference - wanted_difference).abs(),
                    bound,
                    largest,
                );
                let field = "event doppler offset";
                assert_within(place, field, (offset - wanted_offset).abs(), bound, largest);
                let field = "event doppler interval";
                let difference = (interval - wanted_interval).abs();
                assert_within(place, field, difference, TRACE_INTERVAL_BOUND, largest);
            }
            _ => panic!("{}", what("no field rule (or the kinds differ)")),
        }
    }
}

/// The `Solution` that a line of a `.pos` file stands for (the inverse of the `PosWriter`
/// text, up to rounding). The position is the geodetic position of the line. The covariance
/// is built from the ENU values: the squares of `sde`, `sdn` and `sdu` on the diagonal, and
/// `s * |s|` of the signed roots of the other three (the print rule of C for the signed
/// roots). `ratio` is `None`; the line must have 0.0. Panics on a Q other than 1, 2, 4 and 5.
pub fn solution_from_pos_line(line: &PosLine) -> Solution {
    let signed_square = |s: f64| s * s.abs();
    let (east, north, up) = (0, 1, 2); // the rows of the ENU matrix
    let mut enu = [[0.0; 3]; 3];
    enu[east][east] = line.sde * line.sde;
    enu[north][north] = line.sdn * line.sdn;
    enu[up][up] = line.sdu * line.sdu;
    enu[north][east] = signed_square(line.sdne);
    enu[east][north] = enu[north][east];
    enu[up][east] = signed_square(line.sdeu);
    enu[east][up] = enu[up][east];
    enu[up][north] = signed_square(line.sdun);
    enu[north][up] = enu[up][north];
    let geodetic = Geodetic::from_raw([
        line.latitude.to_radians(),
        line.longitude.to_radians(),
        line.height,
    ]);
    let status = match line.q {
        1 => SolutionStatus::Fix,
        2 => SolutionStatus::Float,
        4 => SolutionStatus::Dgps,
        5 => SolutionStatus::Single,
        other => panic!("Q {other} in a stored RTK line"),
    };
    assert_eq!(line.ratio, 0.0, "the ratio of a float line");
    Solution {
        time: Time::from_gps_week(line.week, line.tow).expect("a time"),
        position: geodetic_to_ecef(&geodetic),
        covariance: covariance_to_ecef(&geodetic, &enu),
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status,
        satellites: line.ns,
        age: Some(line.age),
        ratio: None,
        raim_excluded: None,
        velocity: None,
    }
}

/// The solution lines that one `PosWriter` writes for `solutions` (the lines that do not
/// start with `%`), each with its line end. The header has the program name `rtklib2 test`,
/// no input and the times of the first and the last solution. Panics on an empty list.
pub fn pos_solution_lines(solutions: &[&Solution]) -> Vec<String> {
    let first = solutions.first().expect("a solution").time;
    let last = solutions.last().expect("a solution").time;
    let header = PosHeader {
        program: "rtklib2 test".to_string(),
        inputs: Vec::new(),
        first_epoch: first,
        last_epoch: last,
    };
    let mut writer = PosWriter::new(Vec::new(), &header).expect("header");
    for solution in solutions {
        writer.write(solution).expect("line");
    }
    let text = String::from_utf8(writer.into_inner()).expect("text");
    pos_solution_text_lines(&text)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The solution lines of the text of a `.pos` file: the lines that do not start with `%`,
/// each with its line end. The one owner of this rule.
pub fn pos_solution_text_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n')
        .filter(|line| !line.starts_with('%'))
        .collect()
}

/// The antennas of the rover and the base of a stored run: the keys `ant1-*` and `ant2-*`,
/// the antenna file of `file-rcvantfile` (none when the key is missing or empty) and the
/// headers of the observation files.
pub fn run_antennas(run: &RtkRun) -> [AntennaSetup; 2] {
    let conf = |key: &str| {
        let entry = run.conf.iter().find(|(name, _)| name == key);
        entry.map_or("", |(_, value)| value.trim())
    };
    let file = match conf("file-rcvantfile") {
        "" => AntennaFile::default(),
        path => read_antenna_file(testdata(path.strip_prefix("testdata/").expect("testdata")))
            .expect("antenna file"),
    };
    [("ant1", &run.stations[0]), ("ant2", &run.stations[1])].map(|(antenna, station)| {
        let delta = ["antdele", "antdeln", "antdelu"].map(|axis| {
            let text = conf(&format!("{antenna}-{axis}"));
            if text.is_empty() {
                0.0
            } else {
                text.parse().expect("a delta")
            }
        });
        let delta = EnuVector::from_raw(delta);
        let name = conf(&format!("{antenna}-anttype"));
        set_up_antenna(name, delta, station, &file)
    })
}

/// The options of the engine for a stored run with the C defaults, with a check of each key of
/// the stored option file that a field stands for. The value of each key is the one that the C
/// program ran with; the field is named in the comment. These keys are read and give a field:
/// `pos1-posmode` (`mode`), `pos1-dynamics` (`dynamics`), `pos1-frequency` (`frequencies`),
/// `pos1-elmask` (`elevation_mask`), `pos2-aroutcnt` (`max_outage`), `pos2-maxage`
/// (`max_age`), `pos2-slipthres` (`slip_threshold_gf`), `pos2-rejphase`
/// (`max_innovation_phase`), `pos2-rejcode` (`max_innovation_code`), `pos2-niter`
/// (`iterations`), `stats-snrmax` (`snr_max`), `stats-errsnr` (`snr_error`), `stats-errrcv`
/// (`receiver_error`), `pos2-arthres1` (`position_variance_limit`), `pos2-arlockcnt`
/// (`min_lock`), the keys of [`ambiguity_options`], `pos1-snrmask_r` and `_b`
/// (`snr_mask_rover`, `snr_mask_base`), `pos1-posopt2` (`antenna_variation`), the keys of
/// [`run_antennas`] (`antenna_rover`, `antenna_base`), `pos1-snrmask_L1` to `_L6`
/// (`snr_mask`; a key that a file does not have stands for levels of 0), `pos1-exclsats`
/// (`excluded_satellites`, `included_satellites`), `pos1-tropopt` (`troposphere`: `saas` is
/// `Model`, `est-ztd` is `Estimate`, `est-ztdgrad` is `EstimateGradient`), `pos1-ionoopt`
/// (`ionosphere`: `brdc` is `Off`, `est-stec` is `Estimate`, `dual-freq` is `IonoFree`) and
/// `out-outsingle` (`output_single`), `misc-timeinterp` (`interpolate_base`: `on` or `off`)
/// and `pos2-baselen` with `pos2-basesig` (`baseline`: a `pos2-baselen` of `0` is `None`,
/// any other text is `Some` of the length and the sigma as numbers; C reads both, and makes
/// a row only for a length above 0). Another word of a key with fixed words panics.
/// The keys asserted below have the value that the default of `RtkOptions` stands for, except
/// `pos1-soltype` (forward), which has no field (the engine runs forward). `systems` is
/// `RtkRun::systems` (`pos1-navsys`, read by `read_rtk_run`). `pos1-frequency` `l1+l2+l5` is
/// 3, and `pos2-dopthres` is `slip_threshold_doppler`: `None` for a value of 0 or below,
/// because C skips the Doppler test then, else `Some` of the value. The other keys of the
/// file are not checked here.
pub fn pair_options(run: &RtkRun) -> RtkOptions {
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
        "static-start" => RtkMode::StaticStart,
        "dgps" => RtkMode::Dgps,
        "fixed" => RtkMode::Fixed,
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
        "l1+l2+l5" => 3,
        other => panic!("pos1-frequency {other:?}"),
    };
    // the same bits as the default of `SppOptions::default` (`spp/options.rs`): degrees to
    // radians
    let elevation_mask = number("pos1-elmask").to_radians();
    let count = |key: &str| -> u32 {
        conf(key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} {:?} is not a count", conf(key)))
    };
    assert_eq!(conf("pos1-soltype"), "forward"); // the engine runs forward
    assert_eq!(conf("pos1-posopt5"), "off"); // raim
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
    if mode == RtkMode::Fixed {
        assert_eq!(conf("ant1-postype"), "xyz", "rover position");
        options.rover_position = Some(EcefPosition::from_raw(
            ["ant1-pos1", "ant1-pos2", "ant1-pos3"].map(number),
        ));
    }
    options.dynamics = flag("pos1-dynamics");
    options.frequencies = frequencies;
    options.troposphere = troposphere;
    options.ionosphere = ionosphere;
    options.elevation_mask = elevation_mask;
    options.position_variance_limit = number("pos2-arthres1");
    options.min_lock = conf("pos2-arlockcnt")
        .parse()
        .unwrap_or_else(|_| panic!("pos2-arlockcnt {:?}", conf("pos2-arlockcnt")));
    options.ambiguity = ambiguity_options(&run.conf);
    options.max_outage = count("pos2-aroutcnt");
    options.max_age = number("pos2-maxage");
    options.slip_threshold_gf = Some(number("pos2-slipthres"));
    // C skips the Doppler test when the threshold is 0 or below.
    options.slip_threshold_doppler = Some(number("pos2-dopthres")).filter(|v| *v > 0.0);
    options.max_innovation_phase = number("pos2-rejphase");
    options.max_innovation_code = number("pos2-rejcode");
    options.iterations = count("pos2-niter");
    options.snr_max = number("stats-snrmax");
    options.snr_error = number("stats-errsnr");
    options.receiver_error = number("stats-errrcv");
    options.snr_mask_rover = flag("pos1-snrmask_r");
    options.snr_mask_base = flag("pos1-snrmask_b");
    let mut levels = [[0.0; 9]; 4];
    for (row, key) in levels.iter_mut().zip(SNR_MASK_KEYS) {
        if let Some((_, value)) = run.conf.iter().find(|(name, _)| name == key) {
            *row = snr_mask_row(value);
        }
    }
    options.snr_mask = SnrMask::try_new(levels).expect("finite levels");
    (options.excluded_satellites, options.included_satellites) =
        satellite_lists(conf("pos1-exclsats"));
    options.antenna_variation = flag("pos1-posopt2");
    [options.antenna_rover, options.antenna_base] = run_antennas(run).map(|setup| setup.antenna);
    options.output_single = flag("out-outsingle");
    options.interpolate_base = flag("misc-timeinterp");
    options.baseline = (conf("pos2-baselen") != "0")
        .then(|| BaselineConstraint::new(number("pos2-baselen"), number("pos2-basesig")));
    options
}

/// The options of the integer search of a stored option file. A key that the file does not
/// have keeps the default. `pos2-armode` is `off`, `continuous`, `instantaneous` or
/// `fix-and-hold`, `pos2-gloarmode` `off`, `on`, `autocal` or `fix-and-hold`; any other text
/// panics with it. The other keys are `pos2-bdsarmode`, `-arfilter`, `-arthres`,
/// `-arthresmin`, `-arthresmax`, `-arelmask` (degrees), `-minfixsats`, `-mindropsats`,
/// `-arminfix`, `-varholdamb`, `-gainholdamb`, `-minholdsats`, `-elmaskhold` (degrees),
/// `-arthres2`, `-arthres3`, `-arthres4`.
pub fn ambiguity_options(conf: &[(String, String)]) -> AmbiguityOptions {
    let text = |key: &str| {
        conf.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.trim())
    };
    let parsed = |key: &str, value: &str| -> f64 {
        value
            .parse()
            .unwrap_or_else(|_| panic!("{key} {value:?} is not a number"))
    };
    let number = |key: &str, default: f64| text(key).map_or(default, |v| parsed(key, v));
    let count = |key: &str, default: u32| {
        text(key).map_or(default, |v| {
            v.parse()
                .unwrap_or_else(|_| panic!("{key} {v:?} is not a count"))
        })
    };
    let flag = |key: &str, default: bool| {
        text(key).map_or(default, |v| match v {
            "on" => true,
            "off" => false,
            other => panic!("{key} {other:?}"),
        })
    };
    let mut options = AmbiguityOptions::default();
    options.mode = match text("pos2-armode") {
        None | Some("off") => AmbiguityMode::Off,
        Some("continuous") => AmbiguityMode::Continuous,
        Some("instantaneous") => AmbiguityMode::Instantaneous,
        Some("fix-and-hold") => AmbiguityMode::FixAndHold,
        Some(other) => panic!("pos2-armode {other:?}"),
    };
    options.glonass = match text("pos2-gloarmode") {
        None | Some("on") => GlonassAmbiguity::On,
        Some("off") => GlonassAmbiguity::Off,
        Some("autocal") => GlonassAmbiguity::AutoCalibration,
        Some("fix-and-hold") => GlonassAmbiguity::FixAndHold,
        Some(other) => panic!("pos2-gloarmode {other:?}"),
    };
    options.beidou = flag("pos2-bdsarmode", options.beidou);
    options.filter_new_satellites = flag("pos2-arfilter", options.filter_new_satellites);
    options.ratio_threshold = number("pos2-arthres", options.ratio_threshold);
    options.ratio_threshold_min = number("pos2-arthresmin", options.ratio_threshold_min);
    options.ratio_threshold_max = number("pos2-arthresmax", options.ratio_threshold_max);
    if let Some(degrees) = text("pos2-arelmask") {
        options.elevation_mask = parsed("pos2-arelmask", degrees).to_radians();
    }
    options.min_fixed_satellites = count("pos2-minfixsats", options.min_fixed_satellites);
    options.min_drop_pairs = count("pos2-mindropsats", options.min_drop_pairs);
    options.min_fixed_epochs = count("pos2-arminfix", options.min_fixed_epochs);
    options.hold_variance = number("pos2-varholdamb", options.hold_variance);
    options.hold_gain = number("pos2-gainholdamb", options.hold_gain);
    options.min_hold_pairs = count("pos2-minholdsats", options.min_hold_pairs);
    if let Some(degrees) = text("pos2-elmaskhold") {
        options.hold_elevation_mask = parsed("pos2-elmaskhold", degrees).to_radians();
    }
    options.glonass_bias = number("pos2-arthres2", options.glonass_bias);
    options.glonass_bias_variance = number("pos2-arthres3", options.glonass_bias_variance);
    options.glonass_bias_noise = number("pos2-arthres4", options.glonass_bias_noise);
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

/// What the engine gave for each epoch of a run.
pub struct Outcome {
    pub results: Vec<Result<Solution, Error>>,
    /// The events of each call.
    pub events: Vec<Vec<RtkEvent>>,
    /// The event counts of the whole run, see [`event_counts`].
    pub counts: [usize; 9],
}

/// Runs the post-processing of the library, forward, over the rover epochs of a run, and
/// gives what the engine gave for each of them.
pub fn run_engine(run: &RtkRun, options: RtkOptions) -> Outcome {
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    let mut outcome = Outcome {
        results: Vec::new(),
        events: Vec::new(),
        counts: [0; 9],
    };
    process(&input, &PostOptions::relative(options), &mut |step| {
        outcome
            .results
            .push(step.solution.cloned().map_err(Clone::clone));
        let events = step.rtk.expect("a relative run").events();
        event_counts(events, &mut outcome.counts);
        outcome.events.push(events.to_vec());
        ControlFlow::Continue(())
    })
    .expect("valid options");
    outcome
}

/// Rule RT: whether `check_whole_c_text` asserts the whole C text. True only on the host of
/// the stored C output (`common::STORED_OUTPUT_HOST`, macOS on ARM64) in a build without
/// debug assertions. The equal text comes from the optimization: from opt-level 1 LLVM joins
/// `sin` and `cos` of one angle into one call of `__sincos_stret`, as the `-O2` build of the
/// C program does. A test cannot read the opt-level, so it reads `debug_assertions`: Cargo
/// turns them off with `--release` and on without it. The test profile of this workspace
/// changes only the opt-level. Measured with macOS 27.0.1, stable 1.100.1, release build: every
/// solution line of the 23 runs of `RTK_RUNS` and `RTK_OPTION_RUNS` outside
/// `KNOWN_DIFFERENCE_RUNS`, 2672 lines. K10 of `rtklib2_formats::pos` (the port keeps the
/// covariance as `f64`, C as `float`) could change a last digit of a deviation; on these runs
/// it changes none.
pub const WHOLE_C_TEXT_RULE: bool = STORED_OUTPUT_HOST && !cfg!(debug_assertions);

/// A stored run that a known difference reaches: rule RT is not applied to it (the number of
/// lines with the whole C text is only printed), and the position and the six deviations are
/// held as the entry says. The C files of the run stay the base line.
pub struct KnownDifferenceRun {
    /// The name of the run.
    pub run: &'static str,
    /// The label of the known difference, defined in the module documentation of
    /// `rtklib2_core::rtk`.
    pub label: &'static str,
    /// The bound of each position axis (m).
    pub position_bound: f64,
    /// Whether the six deviations are a rule (within the bound of the test) or information.
    pub deviations_are_a_rule: bool,
}

/// The bound of each position axis of `gps_iflc` (m): 0.15 m, 1.6 times the largest axis
/// difference from C, 0.0934 m (north, first epoch; measured, debug and release build on macOS
/// ARM64, C as the base line). The bound leaves room for a small change of the filter. The
/// other differences of this run: 0.0320 m east and 0.0364 m up at most, 0.00037 m at the last
/// epoch, and at most 0.74 m in the deviations.
pub const IONOSPHERE_FREE_POSITION_BOUND: f64 = 0.15;

/// The runs that a known difference reaches. `multi_dop`: known difference KD-RK8 of the
/// module documentation of `rtklib2_core::rtk` (the reference satellite) changes digits of the
/// deviations, not the position. `gps_iflc`: known differences KD-RK11 (the variance factor of
/// the ionosphere-free combination) and KD-RK16 (the unit of the bias options with it) of the
/// same documentation change the weights and the bias variances, so the position moves from C
/// by up to `IONOSPHERE_FREE_POSITION_BOUND` and the deviations are information.
pub const KNOWN_DIFFERENCE_RUNS: [KnownDifferenceRun; 2] = [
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
pub fn known_difference(name: &str) -> Option<&'static KnownDifferenceRun> {
    KNOWN_DIFFERENCE_RUNS.iter().find(|entry| entry.run == name)
}

/// Information (S-R21) on every build and target: prints the number of stored solution lines
/// of the `.pos` file of `name` whose whole text equals the `PosWriter` text of the `Ok`
/// solutions, in order (helper `pos_solution_lines`); the header lines (`%`) are not compared.
/// Rule RT when `WHOLE_C_TEXT_RULE` is true: the number of lines is equal (the panic names
/// the run and both numbers) and every line is equal (the panic names the run, the first line
/// that differs, both texts and the printed number). A run of `KNOWN_DIFFERENCE_RUNS` gets a
/// line with the label of its known difference instead, and nothing is asserted. A debug
/// build does not give the C text in every run, so there the number is not a rule.
pub fn check_whole_c_text(name: &str, solutions: &[&Solution]) {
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

/// The data of the run `post_<name>.conf` with its three input files, and the direction of
/// its option file. `end` is the end of the span of the option `-te`, as a time of the GPS
/// week.
pub fn read_post_run(
    name: &str,
    inputs: [&str; 3],
    end: Option<(i32, f64)>,
) -> (RtkRun, Direction) {
    read_post_run_step(name, inputs, end, None)
}

/// [`read_post_run`] with the epochs of the step `step` (s) of the option `-ti`
/// ([`read_obs_step`]).
pub fn read_post_run_step(
    name: &str,
    inputs: [&str; 3],
    end: Option<(i32, f64)>,
    step: Option<f64>,
) -> (RtkRun, Direction) {
    let mut conf = conf_entries(&read_stable_or_original_text(&format!("post_{name}.conf")));
    let mut direction = Direction::Forward;
    // `pair_options` of the harness takes forward option files only.
    for (key, value) in &mut conf {
        if key == "pos1-soltype" {
            direction = match value.trim() {
                "forward" => Direction::Forward,
                "backward" => Direction::Backward,
                "combined" => Direction::Combined,
                "combined-nophasereset" => Direction::CombinedKeepFilter,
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
    let [rover, base, nav] = inputs;
    let rover = read_obs_step(rover, step);
    let base = read_obs_step(base, step);
    let stations = [rover.station, base.station];
    let (mut rover, mut base) = (rover.epochs, base.epochs);
    if let Some((week, tow)) = end {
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
        stations,
    };
    (run, direction)
}

/// The solutions of the library for a relative run.
pub fn solve_post_run(run: &RtkRun, direction: Direction) -> Vec<Solution> {
    let mut options = PostOptions::relative(pair_options(run));
    options.direction = direction;
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("options");
    assert!(!result.stopped);
    result.solutions
}

/// Checks solutions against the text of a `.pos` file. `fixed_deviation_bound` is the
/// bound of the deviations of a fixed line (m).
pub fn check_post_lines(
    name: &str,
    text: &str,
    solutions: &[Solution],
    fixed_deviation_bound: f64,
) {
    check_post_values(name, text, solutions, fixed_deviation_bound);
    if WHOLE_C_TEXT_RULE {
        let references: Vec<&Solution> = solutions.iter().collect();
        let written = pos_solution_lines(&references);
        let stored = pos_solution_text_lines(text);
        for (index, (port, c)) in written.iter().zip(&stored).enumerate() {
            assert_eq!(port, c, "{name}: line {index}");
        }
    }
}

/// The checks of [`check_post_lines`] without rule RT, for a stored file of a C program on
/// another platform than rule RT names. The number of lines with the whole C text is only
/// printed.
pub fn check_post_values(
    name: &str,
    text: &str,
    solutions: &[Solution],
    fixed_deviation_bound: f64,
) {
    check_post_values_within(name, text, solutions, fixed_deviation_bound, POSITION_BOUND);
}

/// [`check_post_values`] with another bound of a position (m).
pub fn check_post_values_within(
    name: &str,
    text: &str,
    solutions: &[Solution],
    fixed_deviation_bound: f64,
    position_bound: f64,
) {
    let lines: Vec<PosLine> = parse_pos_lines(text);
    assert_eq!(solutions.len(), lines.len(), "{name}: solutions");
    let stored = pos_solution_text_lines(text);
    let references: Vec<&Solution> = solutions.iter().collect();
    let written = pos_solution_lines(&references);
    let equal = written
        .iter()
        .zip(&stored)
        .filter(|(a, b)| a.as_str() == **b)
        .count();
    println!(
        "{name}: lines with the whole C text: {equal} of {}",
        lines.len()
    );
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        let deviation = if line.q == 1 {
            fixed_deviation_bound
        } else {
            DEVIATION_BOUND
        };
        assert_pos_values(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            position_bound,
            deviation,
        );
        let age = solution.age.expect("an age");
        assert_eq!(
            format!("{age:.2}"),
            format!("{:.2}", line.age),
            "{name}: line {index}: age"
        );
        let ratio = solution.ratio.unwrap_or(0.0);
        assert!(
            (ratio - line.ratio).abs() <= RTK_RATIO_BOUND,
            "{name}: line {index}: ratio {ratio} against {}",
            line.ratio
        );
    }
}
