//! SP3 and clock readers, the stores of precise orbits and clocks, the satellite state
//! and the antenna offset against two sources.
//!
//! First source: `testdata/reference/precise_products.txt`, the values that the functions
//! of RTKLIB-EX (commit 62d4677, unchanged) gave for the files of `testdata/precise/`
//! (`testdata/reference/commands.txt`, section 71). For a known difference of the port
//! the expected values are those of a file that RTKLIB-EX reads right, or of a time at
//! which its values are right.
//!
//! Second source: the broadcast records of the same day for a GLONASS satellite.
//!
//! The engines: `spp_precise_str1.pos` and `rtk_precise_static.pos` of
//! `testdata/reference/`, made by the program `rnx2rtkp` of RTKLIB-EX with the option
//! files `spp_precise.conf` and `rtk_precise_static.conf` and the orbit file
//! `testdata/precise/str1_made_up.sp3` (`commands.txt`, section 71). That file holds
//! positions and clocks made from the broadcast records of the station STR1.

mod common;
mod rtk_harness;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, assert_pos_values, parse_pos_lines, print_largest,
    read_bytes, read_reference_text, str1_epochs, str1_nav, testdata,
};
use rtk_harness::{check_post_values, read_obs_step};
use rtklib2_core::consts::{CLIGHT, FREQL1, FREQL2};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::earth::{EarthOrientation, sun_moon_positions};
use rtklib2_core::ephemeris::{EphemerisSource, GroupDelay, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::post::{PostInput, PostMethod, PostOptions, process};
use rtklib2_core::precise::{
    ClockEpoch, OrbitEpoch, PreciseProducts, PreciseState, SatelliteAntenna,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::rinex::{read_clock, read_file_type, read_nav_file};
use rtklib2_formats::sp3::read_sp3;

/// The made-up antenna offsets that the reference gives every satellite.
const OFFSETS: [[f64; 3]; 2] = [[0.279, -0.104, 1.561], [0.131, 0.215, 0.894]];

/// Step of the orbit epochs of the reference files (s), and the epochs from the ends from
/// which the tighter bounds of a state hold.
const ORBIT_STEP_S: f64 = 900.0;
const INNER_EPOCHS: f64 = 5.0;

/// Bounds of a state: at 5 epochs or more from the ends of the orbit, and nearer or
/// outside. They come from the states of the reference with each sine and cosine moved by
/// up to a unit in the last place: the positions moved by 3.0e-8 and 7.4e-6 m, the
/// velocities by 3.0e-5 and 1.04e-2 m/s and the clocks by 1.7e-14 and 4.3e-12 s.
const POSITION_BOUNDS_M: [f64; 2] = [2e-7, 5e-5];
const VELOCITY_BOUNDS_M_PER_S: [f64; 2] = [2e-4, 5e-2];
const CLOCK_BOUNDS_S: [f64; 2] = [1e-13, 2e-11];
const DRIFT_BOUND: f64 = 1e-15;

/// Bound of the change that an antenna makes to the clock bias of a state (s). The errors of
/// the clock itself and of the velocity cancel in the change. What stays: a few units in the
/// last place of a clock (about 1e-19 s), and twice the offset times the velocity error
/// over `c^2` (about 5e-19 s at the outer epochs).
const ANTENNA_CLOCK_BOUND_S: f64 = 1e-17;

/// The largest of these changes in the reference is above this (s).
const ANTENNA_CLOCK_SEEN_S: f64 = 1e-14;

/// Bound of an antenna offset (m).
const OFFSET_BOUND_M: f64 = 1e-9;

/// An `offset` line whose satellite is nearer than this angle (rad) to the line through
/// the centre of the Earth and the sun has no value to compare. The y axis of the body
/// is normal to the directions to the Earth and to the sun. Its direction has the
/// rounding error of those two (taken as 1e-13 rad; one unit in the last place of each
/// sine and cosine moves the sun by 3e-14 rad) divided by the sine of the angle between
/// them. With offsets of 5.5 m in the combination, an angle of 1e-3 rad keeps the error
/// below 6e-10 m, under [`OFFSET_BOUND_M`]. On the line itself the axis is rounding
/// noise: another platform gives another one.
const SUN_LINE_RAD: f64 = 1e-3;

/// A drift of RTKLIB-EX above this is one of KD-PE2: the clocks of these files drift by
/// about 1e-11.
const DRIFT_NONSENSE: f64 = 1e-8;

/// Bound of the precise position of a GLONASS satellite against its broadcast record
/// (m), for the frames of the two and the antenna.
const BROADCAST_BOUND_M: f64 = 20.0;

/// The words of the lines of one kind, without the kind.
fn lines(kind: &str, count: usize) -> Vec<Vec<String>> {
    let text = read_reference_text("precise_products.txt");
    let lines: Vec<Vec<String>> = text
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            (words.next() == Some(kind)).then(|| words.map(str::to_owned).collect())
        })
        .collect();
    assert_eq!(lines.len(), count, "lines of kind {kind}");
    lines
}

fn numbers(words: &[String]) -> Vec<f64> {
    words.iter().map(|w| w.parse().unwrap()).collect()
}

/// The time of the two words: whole seconds since 1970 and the fraction.
fn time(words: &[String]) -> Time {
    Time::from_parts(words[0].parse().unwrap(), words[1].parse().unwrap()).unwrap()
}

fn satellite(word: &str) -> Satellite {
    word.parse().unwrap()
}

fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|v| v.to_bits()).collect()
}

fn assert_near(got: &[f64], want: &[f64], bound: f64, case: &str) {
    assert_eq!(got.len(), want.len(), "{case}");
    for (got, want) in got.iter().zip(want) {
        assert!((got - want).abs() <= bound, "{case}: {got} {want}");
    }
}

fn orbit_file(name: &str) -> Vec<OrbitEpoch> {
    read_sp3(read_bytes(&format!("precise/{name}")).as_slice()).unwrap()
}

fn clock_file(name: &str) -> Vec<ClockEpoch> {
    read_clock(read_bytes(&format!("precise/{name}")).as_slice()).unwrap()
}

/// The products of a set of files joined by commas, added in that order.
fn products(set: &str) -> PreciseProducts {
    let mut products = PreciseProducts::default();
    for name in set.split(',') {
        if name.ends_with(".clk") {
            products.clocks.add(clock_file(name)).unwrap();
        } else {
            products.orbits.add(orbit_file(name)).unwrap();
        }
    }
    products
}

/// The epochs of one set of the reference: the time and the satellite lines.
type Stored = Vec<(Time, BTreeMap<Satellite, Vec<f64>>)>;

fn stored(kind: &str, count: usize) -> BTreeMap<String, Stored> {
    let mut sets: BTreeMap<String, Stored> = BTreeMap::new();
    for line in lines(kind, count) {
        let epochs = sets.entry(line[0].clone()).or_default();
        let at = time(&line[1..3]);
        if line[3] == "-" {
            epochs.push((at, BTreeMap::new()));
        } else {
            let (last, satellites) = epochs.last_mut().unwrap();
            assert_eq!(*last, at);
            satellites.insert(satellite(&line[3]), numbers(&line[4..]));
        }
    }
    sets
}

/// The records of a file that have a value or a standard deviation, in the form of the
/// `sp3` lines: position, clock, four standard deviations.
fn read_values(epochs: &[OrbitEpoch]) -> Stored {
    epochs
        .iter()
        .map(|epoch| {
            let records = epoch.records.iter().filter_map(|record| {
                let [x, y, z] = record.position.map_or([0.0; 3], EcefPosition::into_array);
                let [sx, sy, sz] = record.position_std.map(f64::from);
                let clock = record.clock.unwrap_or(0.0);
                let std = f64::from(record.clock_std);
                let values = vec![x, y, z, clock, sx, sy, sz, std];
                values
                    .iter()
                    .any(|&v| v != 0.0)
                    .then_some((record.satellite, values))
            });
            (epoch.time, records.collect())
        })
        .collect()
}

/// Times and positions and clocks of equal bits, standard deviations within one unit of
/// the last place of an `f32` (they come from `pow`).
fn assert_orbit_values(got: &Stored, want: &Stored, case: &str) {
    let times = |s: &Stored| s.iter().map(|(t, _)| *t).collect::<Vec<_>>();
    assert_eq!(times(got), times(want), "{case}");
    for ((at, got), (_, want)) in got.iter().zip(want) {
        let mut want = want.clone();
        // KD-SP4: a position with a missing axis is no position.
        for values in want.values_mut() {
            if values[..3].contains(&0.0) {
                values[..3].fill(0.0);
            }
        }
        want.retain(|_, values| values.iter().any(|&v| v != 0.0));
        assert_eq!(
            got.keys().collect::<Vec<_>>(),
            want.keys().collect::<Vec<_>>(),
            "{case} {at:?}"
        );
        for (satellite, got) in got {
            let want = &want[satellite];
            assert_eq!(bits(&got[..4]), bits(&want[..4]), "{case} {satellite}");
            for (&got, &want) in got[4..].iter().zip(&want[4..]) {
                let (got, want) = (got as f32, want as f32);
                assert!(
                    got.to_bits().abs_diff(want.to_bits()) <= 1,
                    "{case} {satellite}: {got} {want}"
                );
            }
        }
    }
}

#[test]
fn sp3_records() {
    let sets = stored("sp3", 1858);
    assert_eq!(sets.len(), 16);
    for (file, want) in &sets {
        assert_orbit_values(&read_values(&orbit_file(file)), want, file);
    }
    // Files that RTKLIB-EX reads wrong, against the twin that it reads right.
    let twins = [
        ("events.sp3", "gps.sp3"),     // KD-SP1: event lines
        ("comment.sp3", "gps.sp3"),    // KD-SP1: a comment inside an epoch
        ("count.sp3", "gps.sp3"),      // KD-SP1: the count of the header
        ("old_a.sp3", "old_a_c.sp3"),  // KD-SP1: version a
        ("old_b.sp3", "old_b_c.sp3"),  // KD-SP1: version b
        ("tai.sp3", "gps.sp3"),        // KD-SP2
        ("bdt.sp3", "gps.sp3"),        // KD-SP2
        ("axis.sp3", "axis_zero.sp3"), // KD-SP4
    ];
    for (file, twin) in twins {
        assert_orbit_values(&read_values(&orbit_file(file)), &sets[twin], file);
    }
}

/// The stored clocks and their sigmas, seen through the clock at each epoch: at an epoch
/// the values are those of its record.
fn assert_clock_store(set: &str, want: &Stored, case: &str) {
    let products = products(set);
    let times: Vec<Time> = want.iter().map(|(t, _)| *t).collect();
    assert_eq!(products.clocks.times(), times, "{case}");
    let satellites: BTreeSet<Satellite> =
        want.iter().flat_map(|(_, s)| s.keys()).copied().collect();
    for (at, records) in want {
        for &satellite in &satellites {
            let want = records
                .get(&satellite)
                .filter(|values| values[0] != 0.0)
                .map(|values| {
                    let std = f64::from(values[1] as f32) * CLIGHT;
                    [values[0], std * std]
                });
            let got = products.clock(satellite, *at).map(|(b, v)| [b, v]);
            assert_eq!(
                got.map(|v| bits(&v)),
                want.map(|v| bits(&v)),
                "{case} {satellite} {at:?}"
            );
        }
    }
}

#[test]
fn clock_records() {
    let sets = stored("clk", 507);
    assert_eq!(sets.len(), 11);
    for (file, want) in &sets {
        assert_clock_store(file, want, file);
    }
    // KD-PC1: files in another time system, against the GPS time twin. `v304.clk` holds
    // the values of `gps.clk` in the columns of version 3.04.
    for file in ["tai.clk", "bdt.clk", "utc.clk"] {
        assert_clock_store(file, &sets["gps.clk"], file);
    }
    let v304 = read_bytes("precise/v304.clk");
    assert_eq!(read_file_type(v304.as_slice()).unwrap(), Some('C'));
}

#[test]
fn combined_clocks() {
    let sets = stored("clock", 76);
    assert_eq!(sets.len(), 3);
    for (set, want) in &sets {
        assert_clock_store(set, want, set);
    }
    // KD-PE4: the earlier day added last, against the files in the order of the days.
    assert_clock_store("day2.clk,day1.clk", &sets["day1.clk,day2.clk"], "KD-PE4");
}

/// Epochs of the interpolation of an orbit.
const NODES: usize = 11;

/// Whether RTKLIB-EX has a state at the epoch `k`: the satellite has a position at the 11
/// epochs around the time and around 1 ms later. The last epoch before the epoch `k` is
/// `k - 1`, the one before 1 ms later is `k`.
fn has_positions(want: &Stored, satellite: Satellite, k: usize) -> bool {
    let last = want.len() - 1;
    [k.saturating_sub(1), k.min(last - 1)].iter().all(|&index| {
        let start = index.saturating_sub(NODES / 2).min(want.len() - NODES);
        want[start..start + NODES].iter().all(|(_, records)| {
            records
                .get(&satellite)
                .is_some_and(|values| values[..3].iter().any(|&v| v != 0.0))
        })
    })
}

#[test]
fn combined_orbits() {
    let sets = stored("orbit", 624);
    assert_eq!(sets.len(), 4);
    for (set, want) in &sets {
        let products = products(set);
        let times: Vec<Time> = want.iter().map(|(t, _)| *t).collect();
        assert_eq!(products.orbits.times(), times, "{set}");
        for (k, (at, records)) in want.iter().enumerate() {
            for (&satellite, values) in records {
                let case = format!("{set} {satellite} {k}");
                let state = products.state(satellite, *at, None);
                assert_eq!(state.is_some(), has_positions(want, satellite, k), "{case}");
                let Some(state) = state else {
                    continue;
                };
                // At an epoch the polynomial gives the record.
                assert_near(
                    state.position.as_array(),
                    &values[..3],
                    POSITION_BOUNDS_M[1],
                    &case,
                );
                // With no clock file the clock is the one of the orbit record.
                let clock = products.clock(satellite, *at).map(|(bias, _)| bias);
                let want_clock = (values[3] != 0.0).then_some(values[3]);
                assert_eq!(
                    clock.map(f64::to_bits),
                    want_clock.map(f64::to_bits),
                    "{case}"
                );
            }
        }
    }
}

/// One `state` line.
struct Line {
    set: String,
    satellite: Satellite,
    time: Time,
    antenna: bool,
    status: bool,
    /// Position, velocity, clock bias, drift, variance.
    values: Vec<f64>,
}

fn state_lines() -> Vec<Line> {
    lines("state", 828)
        .into_iter()
        .map(|words| Line {
            set: words[0].clone(),
            satellite: satellite(&words[1]),
            time: time(&words[2..4]),
            antenna: words[4] == "1",
            status: words[5] == "1",
            values: numbers(&words[6..]),
        })
        .collect()
}

fn state(products: &PreciseProducts, line: &Line) -> Option<PreciseState> {
    let antenna = SatelliteAntenna::new(OFFSETS);
    products.state(line.satellite, line.time, line.antenna.then_some(&antenna))
}

/// 0 when the time is 5 epochs or more from both ends of the orbit, else 1.
fn group(products: &PreciseProducts, at: Time) -> usize {
    let times = products.orbits.times();
    let inner = INNER_EPOCHS * ORBIT_STEP_S;
    let (first, last) = (times[0], times[times.len() - 1]);
    usize::from(at - first < inner || last - at < inner)
}

/// What the drift of a line must be: the one of the line, or for KD-PE2 the one of a
/// time at which RTKLIB-EX has both clocks.
fn right_drift(line: &Line, lines: &[Line]) -> f64 {
    let drift = line.values[7];
    if drift.abs() < DRIFT_NONSENSE {
        return drift;
    }
    // The pair of records around the time is also that of a time shortly before.
    let earlier = lines
        .iter()
        .filter(|other| {
            other.set == line.set
                && other.satellite == line.satellite
                && other.antenna == line.antenna
                && other.time - line.time < -5e-4
                && other.values[7] != 0.0
                && other.values[7].abs() < DRIFT_NONSENSE
        })
        .max_by(|a, b| (a.time - b.time).total_cmp(&0.0))
        .unwrap();
    earlier.values[7]
}

/// Compares the port with a line, and its drift with `drift`.
fn assert_state(products: &PreciseProducts, line: &Line, drift: f64, case: &str) {
    let got = state(products, line);
    if !line.status {
        assert_eq!(got, None, "{case}");
        return;
    }
    let got = got.unwrap_or_else(|| panic!("no state: {case}"));
    let group = group(products, line.time);
    let want = &line.values;
    assert_near(
        got.position.as_array(),
        &want[..3],
        POSITION_BOUNDS_M[group],
        case,
    );
    assert_near(
        &got.velocity,
        &want[3..6],
        VELOCITY_BOUNDS_M_PER_S[group],
        case,
    );
    assert_eq!(got.clock.is_some(), want[6] != 0.0, "{case}");
    if let Some((bias, got_drift)) = got.clock {
        assert_near(&[bias], &want[6..7], CLOCK_BOUNDS_S[group], case);
        assert_near(&[got_drift], &[drift], DRIFT_BOUND, case);
    }
    assert_eq!(got.variance.to_bits(), want[8].to_bits(), "{case}");
}

#[test]
fn states() {
    let lines = state_lines();
    let mut loaded = BTreeMap::new();
    let mut nonsense = 0;
    for line in &lines {
        let products = loaded
            .entry(line.set.clone())
            .or_insert_with(|| products(&line.set));
        let case = format!(
            "{} {} {:?} {}",
            line.set, line.satellite, line.time, line.antenna
        );
        nonsense += usize::from(line.values[7].abs() >= DRIFT_NONSENSE);
        assert_state(products, line, right_drift(line, &lines), &case);
    }
    assert_eq!(nonsense, 10, "drifts of KD-PE2");
}

/// The relativity term of the clock takes the position that the state gives, so an antenna
/// changes the clock. Each case stands twice in the reference, without and with it.
#[test]
fn antenna_changes_the_clock_of_a_state() {
    let lines = state_lines();
    let mut loaded = BTreeMap::new();
    let mut compared = 0;
    let (mut deviation, mut seen) = (0.0f64, 0.0f64);
    let (pairs, rest) = lines.as_chunks::<2>();
    assert!(rest.is_empty());
    for [without, with] in pairs {
        assert_eq!(
            (&without.set, without.satellite, without.time),
            (&with.set, with.satellite, with.time)
        );
        assert!(!without.antenna && with.antenna);
        if [without, with]
            .iter()
            .any(|line| !line.status || line.values[6] == 0.0)
        {
            continue;
        }
        let products = loaded
            .entry(without.set.clone())
            .or_insert_with(|| products(&without.set));
        let bias = |line| state(products, line).unwrap().clock.unwrap().0;
        let got = bias(with) - bias(without);
        let want = with.values[6] - without.values[6];
        deviation = deviation.max((got - want).abs());
        seen = seen.max(want.abs());
        compared += 1;
    }
    assert_eq!(compared, 282);
    assert!(seen > ANTENNA_CLOCK_SEEN_S, "{seen:e}");
    assert!(deviation <= ANTENNA_CLOCK_BOUND_S, "{deviation:e}");
}

// KD-PE1: two files of one day with a hole of 17 hours between them give what each file
// gives alone, and nothing in the hole.
#[test]
fn states_beside_a_hole() {
    let both = products("igs15904_start.sp3,igs15904_end.sp3");
    let lines = state_lines();
    let alone: Vec<&Line> = lines
        .iter()
        .filter(|l| l.set == "igs15904_start.sp3" || l.set == "igs15904_end.sp3")
        .collect();
    assert_eq!(alone.len(), 204);
    for line in alone {
        let case = format!("{} {} {:?}", line.set, line.satellite, line.time);
        // The group of a bound is that of the file alone.
        let single = products(&line.set);
        let got = state(&both, line);
        assert_eq!(got, state(&single, line), "{case}");
        assert_state(&single, line, line.values[7], &case);
    }
    let start = both.orbits.times()[0];
    for seconds in [9901.0, 36_000.0, 69_000.0] {
        let g05 = satellite("G05");
        assert_eq!(both.state(g05, start + seconds, None), None, "{seconds}");
        assert_eq!(both.clock(g05, start + seconds), None, "{seconds}");
    }
}

#[test]
fn clocks() {
    let mut loaded = BTreeMap::new();
    for words in lines("pclk", 414) {
        let set = words[0].clone();
        let products = loaded.entry(set.clone()).or_insert_with(|| products(&set));
        let got = products.clock(satellite(&words[1]), time(&words[2..4]));
        let want = (words[4] == "1").then(|| numbers(&words[5..]));
        assert_eq!(
            got.map(|(b, v)| bits(&[b, v])),
            want.map(|v| bits(&v)),
            "{}",
            words.join(" ")
        );
    }
}

/// The sine of the angle at the satellite between the direction to the centre of the
/// Earth and the direction to the sun. Not a number for a satellite at that centre.
fn sun_line_sine(at: Time, position: [f64; 3]) -> f64 {
    let sun = sun_moon_positions(at.gps_to_utc(), &EarthOrientation::default()).sun;
    let [sx, sy, sz] = sun.into_array();
    let [x, y, z] = position;
    let [u, v, w] = [sx - x, sy - y, sz - z];
    let cross = [y * w - z * v, z * u - x * w, x * v - y * u];
    let length = |a: [f64; 3]| a.iter().map(|c| c * c).sum::<f64>().sqrt();
    length(cross) / length(position) / length([u, v, w])
}

/// The largest size of a component of an offset (m): the factors of the combination of
/// the system times the sum of the sizes of the three offsets of each frequency. It holds
/// for any three axes of a length of 1 at most, also when they are not normal to each
/// other, as on the line to the sun.
fn largest_component(system: System, offsets: [[f64; 3]; 2]) -> f64 {
    let (first, second) = match system {
        System::Gps => (FREQL1, FREQL2),
        other => panic!("no factors for {other:?}"),
    };
    let (f1, f2) = (first * first, second * second);
    let [a, b] = offsets.map(|offset| offset.iter().map(|v| v.abs()).sum::<f64>());
    (f1 * a + f2 * b) / (f1 - f2) * (1.0 + 1e-12)
}

/// On the line to the sun (see [`SUN_LINE_RAD`]) the result is held to be finite and of a
/// possible size; everywhere else it is the one of RTKLIB-EX.
#[test]
fn antenna_offsets() {
    let (mut compared, mut on_line) = (0, 0);
    for words in lines("offset", 142) {
        let values = numbers(&words[3..]);
        let position = EcefPosition::try_new(values[0], values[1], values[2]).unwrap();
        let offsets = [
            [values[3], values[4], values[5]],
            [values[6], values[7], values[8]],
        ];
        let antenna = SatelliteAntenna::new(offsets);
        let (satellite, at) = (satellite(&words[0]), time(&words[1..3]));
        let got = antenna.offset(satellite, at, position);
        let case = words.join(" ");
        if sun_line_sine(at, position.into_array()) < SUN_LINE_RAD {
            let largest = largest_component(satellite.system(), offsets);
            for value in got.into_array() {
                assert!(
                    value.is_finite() && value.abs() <= largest,
                    "{case}: {value}"
                );
            }
            on_line += 1;
        } else {
            assert_near(got.as_array(), &values[9..], OFFSET_BOUND_M, &case);
            compared += 1;
        }
    }
    assert_eq!((compared, on_line), (140, 2));
}

/// A GLONASS satellite has no channel here (KD-PE3): its state is finite, and near the
/// one of its broadcast record.
#[test]
fn glonass_against_broadcast_records() {
    let products = products("igl15253.sp3");
    let nav = read_nav_file(testdata("rinex").join("brdc0910.09g")).unwrap();
    let antenna = SatelliteAntenna::new([[0.0, 0.0, 1.0]; 2]);
    let r13 = satellite("R13");
    for minute in [30.0, 90.0, 150.0, 210.0] {
        let fields = [
            2009.0,
            4.0,
            1.0,
            (minute / 60.0f64).floor(),
            minute % 60.0,
            0.0,
        ];
        let at = Time::from_calendar(CalendarFields::from_raw(fields)).unwrap();
        let precise = products.state(r13, at, Some(&antenna)).unwrap();
        let broadcast = nav.satellite_state(r13, at, 0.0).unwrap();
        assert!(precise.position.as_array().iter().all(|v| v.is_finite()));
        let difference: f64 = precise
            .position
            .as_array()
            .iter()
            .zip(broadcast.position.as_array())
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            .sqrt();
        assert!(difference < BROADCAST_BOUND_M, "{minute}: {difference}");
    }
}

/// The navigation data of the station STR1 with the products of the made-up orbit file.
fn precise_nav() -> Navigation {
    let mut nav = str1_nav();
    nav.set_precise(Some(products("str1_made_up.sp3")));
    nav
}

fn option_set(name: &str) -> OptionSet {
    let (set, notes) = read_options_file(testdata("reference").join(name)).unwrap();
    assert_eq!(notes, [], "{name}");
    set
}

/// The options of `spp_precise.conf` with the systems of its run, `-sys G,R,E,J,C`.
fn precise_spp_options() -> SppOptions {
    let (mut options, unsupported) = option_set("spp_precise.conf").spp_options();
    assert_eq!(unsupported, []);
    assert_eq!(options.ephemeris, EphemerisSource::Precise);
    options.systems = vec![
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
    ];
    options
}

fn solve_spp(options: SppOptions, epochs: &[ObsEpoch], nav: &Navigation) -> Vec<Solution> {
    let mut spp = Spp::new(options);
    epochs
        .iter()
        .enumerate()
        .map(|(index, epoch)| {
            spp.solve(epoch, nav)
                .unwrap_or_else(|error| panic!("epoch {index}: {error:?}"))
        })
        .collect()
}

#[test]
fn precise_spp_run_equals_c() {
    let solutions = solve_spp(precise_spp_options(), &str1_epochs(), &precise_nav());
    let lines = parse_pos_lines(&read_reference_text("spp_precise_str1.pos"));
    assert_eq!((lines.len(), solutions.len()), (120, 120));
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert_pos_values(
            "spp_precise_str1.pos: ",
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
    }
    print_largest(&largest);
}

/// The rover and base epochs of the static run and its options and base position.
fn precise_rtk_run() -> (Vec<ObsEpoch>, Vec<ObsEpoch>, PostOptions, EcefPosition) {
    let set = option_set("rtk_precise_static.conf");
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let rover = str1_epochs();
    let base = read_obs_step("rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx", None).epochs;
    (rover, base, options, set.base_position().unwrap())
}

fn solve_rtk(
    rover: &[ObsEpoch],
    base: &[ObsEpoch],
    options: &PostOptions,
    base_position: EcefPosition,
    nav: &Navigation,
) -> Vec<Solution> {
    let input = PostInput::relative(rover, base, base_position, nav);
    let result = process(&input, options, &mut |_| ControlFlow::Continue(())).unwrap();
    assert!(!result.stopped);
    result.solutions
}

/// The stored file comes from a Linux build of RTKLIB-EX (section 71), so the whole text
/// of its lines is no rule on any platform.
#[test]
fn precise_rtk_run_equals_c() {
    let (rover, base, options, base_position) = precise_rtk_run();
    let solutions = solve_rtk(&rover, &base, &options, base_position, &precise_nav());
    assert_eq!(solutions.len(), 120);
    check_post_values(
        "rtk_precise_static.pos",
        &read_reference_text("rtk_precise_static.pos"),
        &solutions,
        DEVIATION_BOUND,
    );
}

/// A GLONASS satellite needs no broadcast record for its state with precise products
/// (KD-PE3): the states are those of the store with records, which the runs above compare
/// with RTKLIB-EX. The single point run solves each epoch without the GLONASS records; it
/// leaves GLONASS out, which has no channel then.
#[test]
fn glonass_runs_without_broadcast_records() {
    let with = precise_nav();
    let mut without = Navigation::new(with.ephemerides().to_vec(), with.klobuchar().copied());
    without.set_precise(with.precise().cloned());
    assert!(!with.glonass_ephemerides().is_empty());
    let options = precise_spp_options();

    let epochs = str1_epochs();
    let mut compared = 0;
    for observed in &epochs[0].satellites {
        let satellite = observed.satellite;
        if satellite.system() != System::Glonass {
            continue;
        }
        let at = epochs[0].time;
        let state = |nav: &Navigation| {
            let source = EphemerisSource::Precise;
            nav.satellite_state_from(source, satellite, at, at, 2.2e7)
        };
        let Some(got) = state(&without) else {
            continue;
        };
        let want = state(&with).unwrap();
        assert_eq!(
            (got.position, got.velocity, got.clock_bias, got.variance),
            (want.position, want.velocity, want.clock_bias, want.variance)
        );
        compared += 1;
    }
    assert!(compared >= 5, "{compared}");

    let solutions = solve_spp(options.clone(), &epochs, &without);
    let records = solve_spp(options, &epochs, &with);
    assert_eq!(solutions.len(), 120);
    for (got, want) in solutions.iter().zip(&records) {
        assert!(got.satellites < want.satellites);
        // Fewer satellites and no group delay of GLONASS: some metres.
        for (a, b) in got
            .position
            .into_array()
            .iter()
            .zip(want.position.into_array())
        {
            assert!((a - b).abs() < 30.0, "{a} {b}");
        }
    }
}

/// Each step of the RTK engine takes the precise states, also the states of the base
/// epoch before, which the interpolation of the base reads. A store with no broadcast
/// record gives the same solutions as one with records whose group delays are 0 (all that
/// a precise state takes from a record of GPS): a step that still read the broadcast
/// records would have no state there.
#[test]
fn precise_rtk_with_an_interpolated_base_needs_no_broadcast_record() {
    let (rover, base, mut options, base_position) = precise_rtk_run();
    let PostMethod::Relative(rtk) = &mut options.method else {
        panic!("a relative run");
    };
    // GPS alone: a GLONASS phase needs the channel of a broadcast record.
    rtk.systems = vec![System::Gps];
    let base: Vec<ObsEpoch> = base.into_iter().step_by(2).collect();
    let stored = precise_nav();
    let records = stored.ephemerides().iter().map(|record| {
        let mut record = record.clone();
        record.group_delay = GroupDelay::Tgd(0.0);
        record
    });
    let klobuchar = stored.klobuchar().copied();
    let mut with = Navigation::new(records.collect(), klobuchar);
    with.set_precise(stored.precise().cloned());
    let mut only = Navigation::new(Vec::new(), klobuchar);
    only.set_precise(stored.precise().cloned());

    let plain = solve_rtk(&rover, &base, &options, base_position, &with);
    let PostMethod::Relative(rtk) = &mut options.method else {
        panic!("a relative run");
    };
    rtk.interpolate_base = true;
    let interpolated = solve_rtk(&rover, &base, &options, base_position, &with);
    assert_ne!(plain, interpolated, "the interpolation must change results");
    let alone = solve_rtk(&rover, &base, &options, base_position, &only);
    assert_eq!(alone, interpolated);
}
