//! Satellite states and engine runs with state space corrections against RTKLIB-EX.
//!
//! `testdata/reference/ssr_states.txt` and `ssr_states_aode.txt` hold the states that
//! RTKLIB-EX (commit 62d4677) gave with the made-up corrections of
//! `testdata/rtcm/str1_ssr_60s.rtcm3`, and the `.pos` files `spp_ssr_*` and `rtk_ssr_*`
//! the solutions of its program `rnx2rtkp` (`testdata/reference/commands.txt`, section
//! 75). RTKLIB-EX looks for the record of a BeiDou correction by the field AODE of a
//! RINEX file, so it has two sets of values: for the stored navigation file, and for a
//! file in which that field holds the number of the decoded records, `(toc / 720) mod
//! 240`. The port finds the record by that number in both files (KD-RS6): its results
//! are those of the second file.

mod common;

mod rtk_harness;

use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, assert_pos_values, parse_pos_lines, print_largest,
    read_bytes, read_reference_text, read_rtcm3_frames, str1_epochs, str1_nav, testdata,
};
use rtk_harness::{check_post_values, check_post_values_within, read_obs_step};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::corrections::{
    ClockCorrection, CorrectionPart, Corrections, HighRateClock, OrbitCorrection, RangeAccuracy,
    Validity,
};
use rtklib2_core::ephemeris::{EphemerisSource, Navigation, SatState};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::post::PostMethod;
use rtklib2_core::precise::PreciseProducts;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::antex::read_antenna_file;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output, SsrMessage};
use rtklib2_formats::sp3::read_sp3;

/// The pseudorange of each observation of the reference (m).
const RANGE: f64 = 2.2e7;

/// Bound of a position (m): this value, plus [`AXIS_BOUND_M_PER_S`] times the length of
/// the orbit offset over the speed of the satellite. The second term is for the along
/// axis of a satellite that stands nearly still in the Earth-fixed frame. The bounds of a
/// state come from the states of RTKLIB-EX with each sine, cosine and arc tangent moved by
/// up to a unit in the last place: positions moved by 2.4e-8 m (1.6e-5 m for BeiDou GEO
/// and QZSS), velocities by 7.6e-5 m/s and clocks by 1.5e-14 s.
const POSITION_BOUND_M: f64 = 2e-7;
const AXIS_BOUND_M_PER_S: f64 = 2e-4;
const VELOCITY_BOUND_M_PER_S: f64 = 2e-4;
const CLOCK_BOUND_S: f64 = 1e-13;

/// Relative bound of a clock drift and of a variance.
const RELATIVE_BOUND: f64 = 1e-15;

/// Bound of a position of the long runs (m). The float solution of the 3,500 km baseline
/// (deviations 0.7 to 2.7 m) grows the last digit of the platform math: RTKLIB-EX itself,
/// with those functions moved by one unit in the last place, moves these positions by up
/// to 1e-3 m (`commands.txt`, section 75).
const LONG_POSITION_BOUND: f64 = 1e-3;

/// The lines of the reference: the states and the lines without a state of the systems but
/// BeiDou, and all BeiDou lines and those without a state.
const OTHER_STATES: usize = 425;
const OTHER_NONE: usize = 36;
const BEIDOU_LINES: usize = 290;
const BEIDOU_NONE: usize = 22;

fn start() -> Time {
    let fields = CalendarFields::from_raw([2026.0, 10.0, 27.0, 0.0, 0.0, 0.0]);
    Time::from_calendar(fields).unwrap()
}

/// The messages of the stream, in order.
struct Stream(VecDeque<SsrMessage>);

impl Stream {
    fn new() -> Stream {
        let bytes = read_bytes("rtcm/str1_ssr_60s.rtcm3");
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(start());
        let (frames, _) = read_rtcm3_frames(&bytes, 4096);
        let messages = frames
            .iter()
            .map(|frame| match decoder.decode_frame(frame).unwrap() {
                Rtcm3Output::Corrections(message) => message,
                other => panic!("{other:?}"),
            });
        Stream(messages.collect())
    }

    /// Applies the messages up to `time` that are not applied yet. The reader of the
    /// program has at an epoch the messages up to that epoch.
    fn apply_up_to(&mut self, time: Time, store: &mut Corrections) {
        while let Some(message) = self.0.front()
            && message.time - time <= 0.5
        {
            message.apply(store);
            self.0.pop_front();
        }
    }
}

/// The made-up antennas of the reference.
fn antennas() -> PreciseProducts {
    let file = read_antenna_file(testdata("antenna/sat_run.atx")).unwrap();
    let mut products = PreciseProducts::default();
    products.antennas = file.satellite_antennas(start());
    products
}

/// The stored navigation data of the station STR1, with the antennas.
fn stored_nav() -> Navigation {
    let mut nav = str1_nav();
    nav.set_precise(Some(antennas()));
    nav
}

/// [`stored_nav`] with the BeiDou records numbered as the decoded ones.
fn numbered_nav() -> Navigation {
    let mut nav = stored_nav();
    let mut records = nav.ephemerides().to_vec();
    let mut changed = 0;
    for eph in &mut records {
        if eph.satellite.system() == System::BeiDou {
            let (_, seconds) = eph.toc.gps_to_bdt().to_bdt_week();
            let number = (seconds / 720.0) as i32 % 240;
            changed += usize::from(eph.iode != number);
            eph.iode = number;
        }
    }
    assert!(changed > 400, "{changed}");
    nav.replace_ephemerides(records);
    nav
}

/// One state of the reference.
struct Line {
    /// `epoch <seconds> <source> <satellite>` or `case <name> <source> <satellite>`.
    name: String,
    kind: String,
    label: String,
    source: EphemerisSource,
    satellite: Satellite,
    /// Health and the nine values; `None` when RTKLIB-EX gives no state.
    values: Option<(u32, [f64; 9])>,
}

fn number<T: std::str::FromStr>(word: &str) -> T {
    word.parse().unwrap_or_else(|_| panic!("number {word}"))
}

fn state_line(line: &str) -> Line {
    let words: Vec<&str> = line.split(' ').collect();
    let source = match words[2] {
        "apc" => EphemerisSource::CorrectedAntenna,
        "com" => EphemerisSource::CorrectedMass,
        other => panic!("source {other}"),
    };
    let values = (words[4] == "1").then(|| {
        let values: Vec<f64> = words[6..].iter().map(|w| number(w)).collect();
        (number(words[5]), values.try_into().unwrap())
    });
    Line {
        name: words[..4].join(" "),
        kind: words[0].to_owned(),
        label: words[1].to_owned(),
        source,
        satellite: number(words[3]),
        values,
    }
}

/// The time of two words, whole seconds and fraction; `None` for `0 0`.
fn time_of(words: &[&str]) -> Option<Time> {
    let secs: i64 = number(words[0]);
    (secs != 0).then(|| Time::from_parts(secs, number(words[1])).unwrap())
}

/// The corrections of an `input` line after the satellite and the time.
fn input_corrections(satellite: Satellite, words: &[&str]) -> Corrections {
    let value = |i: usize| number::<f64>(words[i]);
    let mut store = Corrections::default();
    if let Some(time) = time_of(&words[0..]) {
        let validity = Validity::new(time, value(2), number(words[3]));
        let offset = [value(5), value(6), value(7)];
        let rate = [value(8), value(9), value(10)];
        let orbit = OrbitCorrection::new(validity, number(words[4]), offset, rate);
        store.apply(satellite, CorrectionPart::Orbit(orbit));
    }
    if let Some(time) = time_of(&words[11..]) {
        let validity = Validity::new(time, value(13), number(words[14]));
        let clock = ClockCorrection::new(validity, [value(15), value(16), value(17)]);
        store.apply(satellite, CorrectionPart::Clock(clock));
    }
    if let Some(time) = time_of(&words[18..]) {
        let validity = Validity::new(time, 0.0, number(words[20]));
        let high = HighRateClock::new(validity, value(21));
        store.apply(satellite, CorrectionPart::HighRateClock(high));
    }
    let validity = Validity::new(start(), 0.0, 0);
    let accuracy = RangeAccuracy::new(validity, number(words[22]));
    store.apply(satellite, CorrectionPart::Accuracy(accuracy));
    store
}

/// The navigation data and the time of the observation of the states of one label.
type Given = (Rc<Navigation>, Time);

/// The data of each `input` line, by its name and satellite.
fn inputs(nav: &Navigation) -> BTreeMap<String, Given> {
    let text = read_reference_text("ssr_states.txt");
    text.lines()
        .filter_map(|line| line.strip_prefix("input "))
        .map(|rest| {
            let words: Vec<&str> = rest.split(' ').collect();
            let mut own = nav.clone();
            own.set_corrections(Some(input_corrections(number(words[1]), &words[4..])));
            let given = (Rc::new(own), time_of(&words[2..]).unwrap());
            (words[..2].join(" "), given)
        })
        .collect()
}

/// The states of a file of the reference, each with the navigation data and the time of
/// its observation. The inputs of both files are those of `ssr_states.txt`.
fn states(file: &str, nav: &Navigation) -> Vec<(Line, Given)> {
    let inputs = inputs(nav);
    let mut epochs: BTreeMap<String, Given> = BTreeMap::new();
    read_reference_text(file)
        .lines()
        .map(|line| line.strip_prefix("aode ").unwrap_or(line))
        .filter(|line| !line.starts_with("input "))
        .map(|line| {
            let line = state_line(line);
            let given = if line.kind == "epoch" {
                let given = epochs.entry(line.label.clone()).or_insert_with(|| {
                    let seconds: f64 = number(&line.label);
                    let mut own = nav.clone();
                    Stream::new().apply_up_to(start() + seconds, own.corrections_mut());
                    (Rc::new(own), start() + (seconds + 7.3))
                });
                given.clone()
            } else {
                inputs[&format!("{} {}", line.label, line.satellite)].clone()
            };
            (line, given)
        })
        .collect()
}

fn distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f64>()
        .sqrt()
}

fn state_of(line: &Line, nav: &Navigation, time: Time) -> Option<SatState> {
    nav.satellite_state_from(line.source, line.satellite, time, time, RANGE)
}

/// Compares the states and gives the number of compared states and of lines with no
/// state.
fn compare(states: &[(Line, Given)]) -> (usize, usize) {
    let (mut compared, mut none) = (0, 0);
    let mut largest = [0.0f64; 4];
    for (line, (nav, time)) in states {
        let name = &line.name;
        let got = state_of(line, nav, *time);
        let Some((health, want)) = line.values else {
            assert_eq!(got, None, "{name}");
            none += 1;
            continue;
        };
        let got = got.unwrap_or_else(|| panic!("no state: {name}"));
        assert_eq!(got.health, health, "{name}");
        let offset = nav
            .corrections()
            .and_then(|store| store.satellite(line.satellite))
            .and_then(|entry| entry.orbit.as_ref())
            .map_or(0.0, |orbit| distance(&orbit.offset, &[0.0; 3]));
        let speed = distance(&want[3..6], &[0.0; 3]);
        let position_bound = POSITION_BOUND_M + AXIS_BOUND_M_PER_S * offset / speed;
        let position = distance(got.position.as_array(), &want[..3]);
        let velocity = distance(&got.velocity, &want[3..6]);
        let clock = (got.clock_bias - want[6]).abs();
        assert!(position <= position_bound, "{name}: {position} m");
        assert!(velocity <= VELOCITY_BOUND_M_PER_S, "{name}: {velocity} m/s");
        assert!(clock <= CLOCK_BOUND_S, "{name}: {clock} s");
        let drift = (got.clock_drift - want[7]).abs();
        assert!(drift <= RELATIVE_BOUND * want[7].abs(), "{name}: {drift}");
        let variance = (got.variance - want[8]).abs();
        assert!(variance <= RELATIVE_BOUND * want[8], "{name}: {variance}");
        for (largest, value) in largest.iter_mut().zip([position, velocity, clock, drift]) {
            *largest = largest.max(value);
        }
        compared += 1;
    }
    println!(
        "compared {compared}, no state {none}; largest position {:e} m, velocity {:e} m/s, \
         clock {:e} s, drift {:e}",
        largest[0], largest[1], largest[2], largest[3]
    );
    (compared, none)
}

fn is_beidou(line: &Line) -> bool {
    line.satellite.system() == System::BeiDou
}

/// Compares all states of the reference with those of `nav`.
fn check_all_states(nav: &Navigation) {
    let all = states("ssr_states.txt", nav);
    let (beidou, other): (Vec<_>, Vec<_>) = all.into_iter().partition(|(line, ..)| is_beidou(line));
    assert_eq!(compare(&other), (OTHER_STATES, OTHER_NONE));
    let (compared, none) = compare(&beidou);
    assert_eq!((compared + none, none), (BEIDOU_LINES, BEIDOU_NONE));
}

/// KD-RS6: the stored file numbers its BeiDou records by AODE. RTKLIB-EX then has no
/// BeiDou state; the port has those of the number of the time of clock.
#[test]
fn states_of_the_stored_navigation_file() {
    let nav = stored_nav();
    check_all_states(&nav);
    let c = states("ssr_states_aode.txt", &nav);
    assert_eq!(c.len(), BEIDOU_LINES);
    assert!(
        c.iter()
            .all(|(line, _)| is_beidou(line) && line.values.is_none())
    );
}

/// With the BeiDou records numbered as the decoded ones, the states are the same.
#[test]
fn states_of_records_with_the_numbers_of_the_messages() {
    check_all_states(&numbered_nav());
}

fn option_set(name: &str) -> OptionSet {
    let (set, notes) = read_options_file(testdata("reference").join(name)).unwrap();
    assert_eq!(notes, [], "{name}");
    set
}

/// The options of `spp_ssr_apc.conf` with the systems of its run, `-sys G,R,E,J,C`.
fn spp_options() -> SppOptions {
    let (mut options, unsupported) = option_set("spp_ssr_apc.conf").spp_options();
    assert_eq!(unsupported, []);
    assert_eq!(options.ephemeris, EphemerisSource::CorrectedAntenna);
    options.systems = vec![
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
    ];
    options
}

/// The single point run of STR1; the store gets the messages before each epoch.
fn solve_spp(options: SppOptions, mut nav: Navigation) -> Vec<Solution> {
    let mut stream = Stream::new();
    let mut spp = Spp::new(options);
    str1_epochs()
        .iter()
        .map(|epoch| {
            stream.apply_up_to(epoch.time, nav.corrections_mut());
            spp.solve(epoch, &nav).unwrap()
        })
        .collect()
}

fn check_spp(name: &str, solutions: &[Solution]) {
    let lines = parse_pos_lines(&read_reference_text(name));
    assert_eq!((lines.len(), solutions.len()), (120, 120), "{name}");
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert_pos_values(
            &format!("{name}: "),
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

/// The largest distance between the positions of two runs (m).
fn apart(a: &[Solution], b: &[Solution]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(a, b)| distance(a.position.as_array(), b.position.as_array()))
        .fold(0.0, f64::max)
}

#[test]
fn spp_runs_equal_c() {
    let numbered = solve_spp(spp_options(), numbered_nav());
    check_spp("spp_ssr_apc.pos", &numbered);
    let stored = solve_spp(spp_options(), stored_nav());
    assert_eq!(stored, numbered);
    check_more_satellites("spp_ssr_apc_aode.pos", &stored);
}

/// KD-RS6: each solution has more satellites than that of RTKLIB-EX with the stored file,
/// which uses no BeiDou satellite.
fn check_more_satellites(name: &str, solutions: &[Solution]) {
    let lines = parse_pos_lines(&read_reference_text(name));
    assert_eq!(lines.len(), solutions.len(), "{name}");
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert!(solution.satellites > line.ns, "{name}: line {index}");
    }
}

/// The rover and base epochs of a relative run.
type Pair = (Vec<ObsEpoch>, Vec<ObsEpoch>);

fn static_pair() -> Pair {
    let base = read_obs_step("rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx", None);
    (str1_epochs(), base.epochs)
}

fn long_pair() -> Pair {
    let rover = read_obs_step("tides/longa.obs", None).epochs;
    let base = read_obs_step("tides/longb.obs", None).epochs;
    (rover, base)
}

/// The options and the base position of a relative run. No option of a file names the
/// corrections, so the list of all that a run cannot do has the key.
fn rtk_setup(name: &str) -> (RtkOptions, EcefPosition) {
    let set = option_set(name);
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, [], "{name}");
    assert_eq!(set.unsupported().len(), 1, "{name}");
    let PostMethod::Relative(rtk) = options.method else {
        panic!("{name}: a relative run");
    };
    (*rtk, set.base_position().unwrap())
}

fn solve_rtk(name: &str, pair: &Pair, mut nav: Navigation) -> Vec<Solution> {
    let (options, base_position) = rtk_setup(name);
    let mut stream = Stream::new();
    let mut rtk = Rtk::new(options).unwrap();
    let (rover, base) = pair;
    assert_eq!(rover.len(), base.len());
    rover
        .iter()
        .zip(base)
        .map(|(rover, base)| {
            assert_eq!(rover.time, base.time);
            stream.apply_up_to(rover.time, nav.corrections_mut());
            rtk.solve(rover, base, &base_position, &nav).unwrap()
        })
        .collect()
}

fn check_rtk(file: &str, solutions: &[Solution]) {
    check_post_values(file, &read_reference_text(file), solutions, DEVIATION_BOUND);
}

#[test]
fn static_rtk_runs_equal_c() {
    let (name, pair) = ("rtk_ssr_static.conf", static_pair());
    let numbered = solve_rtk(name, &pair, numbered_nav());
    check_rtk("rtk_ssr_static.pos", &numbered);
    let stored = solve_rtk(name, &pair, stored_nav());
    assert_eq!(numbered.len(), 120);
    assert_eq!(stored, numbered);
    check_more_satellites("rtk_ssr_static_aode.pos", &stored);
}

fn check_long_rtk(file: &str, solutions: &[Solution]) {
    let text = read_reference_text(file);
    check_post_values_within(file, &text, solutions, DEVIATION_BOUND, LONG_POSITION_BOUND);
}

/// On a baseline of 3,500 km the corrections of the satellites move the position by
/// metres, and the antenna offsets of the centre of mass by centimetres.
#[test]
fn long_rtk_runs_equal_c() {
    let pair = long_pair();
    let apc = solve_rtk("rtk_ssr_long_apc.conf", &pair, stored_nav());
    check_long_rtk("rtk_ssr_long_apc.pos", &apc);
    let com = solve_rtk("rtk_ssr_long_com.conf", &pair, stored_nav());
    check_long_rtk("rtk_ssr_long_com.pos", &com);
    assert_eq!((apc.len(), com.len()), (20, 20));
    let moved = apart(&apc, &com);
    assert!(moved > 0.01 && moved < 0.1, "{moved}");
}

/// The broadcast and the precise source do not read the store of corrections.
#[test]
fn other_sources_ignore_the_corrections() {
    let precise = || {
        let mut products = PreciseProducts::default();
        let orbits = read_sp3(read_bytes("precise/str1_made_up.sp3").as_slice()).unwrap();
        products.orbits.add(orbits).unwrap();
        products
    };
    for source in [EphemerisSource::Broadcast, EphemerisSource::Precise] {
        let mut options = spp_options();
        options.ephemeris = source;
        let mut nav = str1_nav();
        nav.set_precise(Some(precise()));
        let mut spp = Spp::new(options.clone());
        let without: Vec<Solution> = str1_epochs()
            .iter()
            .map(|epoch| spp.solve(epoch, &nav).unwrap())
            .collect();
        assert_eq!(solve_spp(options, nav), without, "{source:?}");
    }
}

/// The single point run and the static run of STR1 with `change` made to the store after
/// the messages of each epoch.
fn solve_with(change: impl Fn(&mut Corrections)) -> [Vec<Solution>; 2] {
    let mut nav = numbered_nav();
    let mut stream = Stream::new();
    let mut spp = Spp::new(spp_options());
    let (options, base_position) = rtk_setup("rtk_ssr_static.conf");
    let mut rtk = Rtk::new(options).unwrap();
    let (rover, base) = static_pair();
    let both = rover.iter().zip(&base).map(|(rover, base)| {
        stream.apply_up_to(rover.time, nav.corrections_mut());
        change(nav.corrections_mut());
        let single = spp.solve(rover, &nav).unwrap();
        let relative = rtk.solve(rover, base, &base_position, &nav).unwrap();
        (single, relative)
    });
    let (single, relative) = both.unzip();
    [single, relative]
}

/// Known difference D20: a satellite with a correction that is not finite is left out, as
/// a satellite without corrections, and the other satellites give the solutions.
#[test]
fn a_satellite_with_a_correction_that_is_not_finite_is_left_out() {
    let satellite = Satellite::new(System::Gps, 5).unwrap();
    let without = solve_with(|store| store.remove(satellite));
    let clean = solve_with(|_| {});
    for (clean, without) in clean.iter().zip(&without) {
        assert!(clean[0].satellites > without[0].satellites);
    }
    let not_finite = solve_with(|store| {
        let entry = store.satellite(satellite).unwrap();
        let mut clock = entry.clock.clone().unwrap();
        clock.polynomial[0] = f64::NAN;
        store.apply(satellite, CorrectionPart::Clock(clock));
    });
    assert_eq!(not_finite, without);
}

/// Both epochs of a relative run select their records at the time of the rover epoch. The
/// base epoch is 30 s earlier. Of each GPS record with a `toe` after the rover time a copy
/// with bad health is added that is the nearest record at the base time only.
#[test]
fn a_relative_run_selects_the_base_records_at_the_rover_time() {
    let (rover, base) = static_pair();
    let (rover, base) = (&rover[2], &base[1]);
    assert_eq!(rover.time - base.time, 30.0);
    let (mut options, base_position) = rtk_setup("rtk_ssr_static.conf");
    options.ephemeris = EphemerisSource::Broadcast;
    let solve = |nav: &Navigation| {
        let mut rtk = Rtk::new(options.clone()).unwrap();
        rtk.solve(rover, base, &base_position, nav).unwrap()
    };
    let nav = str1_nav();
    let mut records = nav.ephemerides().to_vec();
    let mut copies = 0;
    for record in &rover.satellites {
        let satellite = record.satellite;
        if satellite.system() != System::Gps {
            continue;
        }
        if let Some(eph) = nav.select(satellite, rover.time)
            && eph.toe - rover.time > 0.0
        {
            let mut copy = eph.clone();
            copy.toe = rover.time + (-30.0 - (eph.toe - rover.time));
            copy.svh = 1;
            records.push(copy);
            copies += 1;
        }
    }
    assert!(copies > 0);
    let mut with_copies = nav.clone();
    with_copies.replace_ephemerides(records);
    let mut nearest_at_base = 0;
    for record in &rover.satellites {
        let satellite = record.satellite;
        let healthy = nav.select(satellite, rover.time);
        assert_eq!(with_copies.select(satellite, rover.time), healthy);
        nearest_at_base += usize::from(with_copies.select(satellite, base.time) != healthy);
    }
    assert_eq!(nearest_at_base, copies);
    assert_eq!(solve(&with_copies), solve(&nav));
}
