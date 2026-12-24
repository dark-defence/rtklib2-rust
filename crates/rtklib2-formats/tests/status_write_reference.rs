//! The status file of RTK runs and of a single point run against the C program.
//!
//! Source of the expected values: the stored status files of the C program
//! (`testdata/reference/rtk_*.pos.stat`) with the lines of the C program with one changed
//! function (`testdata/reference/stable_status/`), described in
//! `testdata/reference/commands.txt`, sections 14, 45 and 46. The single point run is
//! `post_stat_single.pos.stat` with the options of `post_stat_single.conf` (section 42). The
//! run of level `state` with receiver bias lines is `post_stat_state.pos.stat` with the
//! options of `post_stat_state.conf` (section 42); the C program with the changed lines of
//! section 45 writes the same bytes.

mod common;

mod float_doppler;

mod rtk_harness;

mod status_text;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::BufReader;

use common::{
    conf_entries, conf_value, read_original_run_file, read_reference_text, str1_epochs, str1_nav,
    testdata,
};
use float_doppler::cast_dopplers;
use rtk_harness::{pair_options, read_rtk_run};
use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::Rtk;
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Spp, SppIonosphere, SppOptions, SppSatellite};
use rtklib2_formats::options::read_options_file;
use rtklib2_formats::rinex::{ObsReadOptions, read_nav_file, read_obs_file, read_obs_with};
use rtklib2_formats::status::{StatusLevel, StatusWriter};
use status_text::{
    STATUS_FOLDER, VIEW_RUN_LINES, WHOLE_FILE_RUN, changed_lines, check_status_text, check_writers,
    expected_status, information_of, lines_file_name, without_satellite_lines, writers,
};

/// The fields that name a status line: the kind, the week and the time of week, and for a
/// satellite line also the fields that name the satellite and the frequency or receiver.
fn line_key(line: &str) -> Vec<&str> {
    let fields: Vec<&str> = line.split(',').collect();
    let count = match fields[0] {
        "$SAT" | "$ION" | "$TROP" => 5,
        _ => 3,
    };
    fields[..count].to_vec()
}

/// The rows of the table of section 46 of `commands.txt`: the run, the lines of the stored
/// file and its bytes.
fn recorded_files() -> Vec<(String, usize, usize)> {
    let text = read_reference_text("commands.txt");
    let section = &text[text.find("\n46. ").expect("section 46")..];
    let table = &section[section.find("SHA-256\n").expect("table")..];
    table
        .lines()
        .skip(1)
        .map_while(|row| {
            let columns: Vec<&str> = row.split_whitespace().collect();
            let [run, _, stored, bytes, _] = columns[..] else {
                return None;
            };
            Some((
                run.to_string(),
                stored.parse().expect("lines"),
                bytes.parse().expect("bytes"),
            ))
        })
        .collect()
}

#[test]
fn the_stored_status_lines_fit_the_stored_files() {
    let recorded = recorded_files();
    let mut names = BTreeSet::new();
    for (run, lines, bytes) in &recorded {
        let name = if run == WHOLE_FILE_RUN {
            format!("rtk_{run}.pos.stat")
        } else {
            lines_file_name(run)
        };
        let text = read_reference_text(&format!("{STATUS_FOLDER}/{name}"));
        assert_eq!(text.lines().count(), *lines, "{run}: lines");
        assert_eq!(text.len(), *bytes, "{run}: bytes");
        names.insert(name);
        if run == WHOLE_FILE_RUN {
            continue;
        }
        let stored = read_original_run_file(run, ".pos.stat");
        let stored: Vec<&str> = stored.lines().collect();
        let mut previous = 0;
        for (number, line) in changed_lines(&text) {
            assert!(number > previous, "{run}: line {number} is out of order");
            previous = number;
            let old = stored[number - 1];
            assert_eq!(line_key(line), line_key(old), "{run}: line {number}");
            assert_ne!(line, old, "{run}: line {number} is equal");
        }
    }
    let found: BTreeSet<String> = std::fs::read_dir(testdata("reference").join(STATUS_FOLDER))
        .expect("status folder")
        .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
        .collect();
    assert_eq!(found, names, "the files of the folder and of section 46");
}

#[test]
fn the_whole_file_of_the_kinematic_run_has_velocities() {
    let text = expected_status(WHOLE_FILE_RUN);
    let epochs = text
        .lines()
        .filter(|line| line.starts_with("$POS,"))
        .count();
    assert_eq!(epochs, 120);
    // the velocity of the states: the three fields after the status
    let moving = text
        .lines()
        .filter(|line| line.starts_with("$VELACC,"))
        .filter(|line| {
            line.split(',')
                .skip(4)
                .take(3)
                .any(|field| field.parse::<f64>().expect("a number") != 0.0)
        })
        .count();
    assert!(moving > 0);
}

/// The runs that test T1 of `rtk_reference.rs` does not have, with their lines.
const OTHER_RUNS: [&str; 3] = [WHOLE_FILE_RUN, "gps_ar_cont", "gps_ar_gap"];

/// The lines of the status files of the 22 runs that are compared: those of the 19 runs of
/// T1 and those of [`OTHER_RUNS`].
const STATUS_LINES: usize = 69_384;

#[test]
fn the_status_text_of_three_more_runs_is_that_of_c() {
    let mut lines = 0;
    for name in OTHER_RUNS {
        let run = read_rtk_run(name);
        let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
        let mut writers = writers();
        for (index, rover) in run.rover.iter().enumerate() {
            let base = run.engine_base(index);
            let Ok(solution) = rtk.solve(rover, &base, &run.base_position, &run.nav) else {
                continue;
            };
            for writer in &mut writers {
                writer.write_rtk(&solution, &rtk).expect("written");
            }
        }
        lines += check_writers(name, writers, &[]);
    }
    assert_eq!(VIEW_RUN_LINES + lines, STATUS_LINES);
}

/// The fields of the velocity of a `$VELACC` line.
const VELOCITY_FIELDS: [(&str, std::ops::Range<usize>); 1] = [("$VELACC", 4..7)];

/// The runs whose rover has Doppler, with the count of `$VELACC` lines that may differ from
/// C on macOS on ARM64 in a release build when the Doppler is that of the reader (known
/// difference K8, point 7, of `rtklib2_formats::rinex::obs`). The limit 12 is what rtklib2
/// gives there, not a value of RTKLIB-EX. `multi_static` prints the constant velocity of
/// its filter.
const REAL_DOPPLER_RUNS: [(&str, std::ops::RangeInclusive<usize>); 4] = [
    ("multi_kin", 1..=12),
    ("multi_dop", 1..=12),
    ("multi_l3", 1..=12),
    ("multi_static", 0..=0),
];

/// Two engines over the same epochs: one with the Doppler of the reader, one with the
/// Doppler cast to `f32` as C holds it. The text of the first is compared with the C status
/// file, with the velocity at most one unit apart. Every other result of the two engines is
/// equal, so the cast reaches the velocity only.
#[test]
fn the_doppler_of_the_reader_changes_only_the_velocity() {
    for (name, velocity_lines) in REAL_DOPPLER_RUNS {
        let real = read_rtk_run(name);
        let mut cast = read_rtk_run(name);
        let changed = cast_dopplers(&mut cast.rover) + cast_dopplers(&mut cast.base);
        assert!(changed > 0, "{name}: the cast changes no Doppler");
        let mut engine = Rtk::new(pair_options(&real)).expect("valid options");
        let mut cast_engine = Rtk::new(pair_options(&cast)).expect("valid options");
        let mut writer = StatusWriter::new(Vec::new(), StatusLevel::Residual);
        let mut velocity_differs = 0;
        for (index, rover) in real.rover.iter().enumerate() {
            let base = real.engine_base(index);
            let mut result = engine.solve(rover, &base, &real.base_position, &real.nav);
            let base = cast.engine_base(index);
            let rover = &cast.rover[index];
            let mut other = cast_engine.solve(rover, &base, &cast.base_position, &cast.nav);
            if let Ok(solution) = &result {
                writer.write_rtk(solution, &engine).expect("written");
            }
            if let (Ok(a), Ok(b)) = (&mut result, &mut other) {
                velocity_differs += usize::from(a.velocity != b.velocity);
                (a.velocity, b.velocity) = (None, None);
            }
            assert_eq!(result, other, "{name}: epoch {index}");
            let [states, other_states] = [&engine, &cast_engine].map(|engine| {
                [Some(engine.states()), engine.fixed_states()].map(|states| {
                    states.map(|mut states| {
                        states.velocity = None;
                        states
                    })
                })
            });
            assert_eq!(states, other_states, "{name}: epoch {index}: states");
            assert_eq!(
                engine.satellites(),
                cast_engine.satellites(),
                "{name}: epoch {index}: satellites"
            );
            assert_eq!(
                engine.events(),
                cast_engine.events(),
                "{name}: epoch {index}: events"
            );
        }
        let written = String::from_utf8(writer.into_inner()).expect("text");
        let expected = expected_status(name);
        let information = information_of(name);
        let (_, differ) =
            check_status_text(name, &written, &expected, information, &VELOCITY_FIELDS);
        println!(
            "{name}: velocity lines that differ: {differ}; epochs with another velocity \
             after the cast: {velocity_differs}; Doppler values that the cast changes: {changed}"
        );
        if rtk_harness::WHOLE_C_TEXT_RULE {
            assert!(velocity_lines.contains(&differ), "{name}: {differ} lines");
        }
        assert!(velocity_differs > 0, "{name}: the velocity is the same");
    }
}

/// The run of single point positioning with a stored status file.
const SINGLE_RUN: &str = "post_stat_single";

/// The interval (s) of the epochs of [`SINGLE_RUN`]: its option `-ti`.
const SINGLE_INTERVAL: f64 = 600.0;

/// The options of [`SINGLE_RUN`], from its option file.
fn single_options() -> SppOptions {
    let path = testdata("reference").join(format!("{SINGLE_RUN}.conf"));
    let (set, notes) = read_options_file(path).expect("option file");
    assert!(notes.is_empty(), "{notes:?}");
    let (options, unsupported) = set.spp_options();
    assert!(unsupported.is_empty(), "{unsupported:?}");
    options
}

/// The epochs of [`SINGLE_RUN`].
fn single_epochs() -> Vec<ObsEpoch> {
    let mut epochs = str1_epochs();
    epochs.retain(|epoch| epoch.time.to_gps_week().1 % SINGLE_INTERVAL == 0.0);
    epochs
}

/// The status text of the single point solution of `epochs`, at both levels.
fn single_status(epochs: &[ObsEpoch]) -> [String; 2] {
    let nav = str1_nav();
    let mut spp = Spp::new(single_options());
    let mut writers = writers();
    for epoch in epochs {
        let (solution, satellites) = spp.solve_with_satellites(epoch, &nav).expect("a solution");
        for writer in &mut writers {
            writer
                .write_single(&solution, &satellites)
                .expect("written");
        }
    }
    writers.map(|writer| String::from_utf8(writer.into_inner()).expect("text"))
}

/// The status file of a single point run is that of C with the Doppler as C holds it, and
/// with the Doppler of the reader the velocity is at most one unit apart (known difference
/// K8, point 7, of `rtklib2_formats::rinex::obs`).
#[test]
fn the_status_text_of_a_single_point_run_is_that_of_c() {
    let expected = read_reference_text(&format!("{SINGLE_RUN}.pos.stat"));
    assert_eq!(expected.lines().count(), 230);
    let mut epochs = single_epochs();
    assert_eq!(epochs.len(), 6);
    let [real, _] = single_status(&epochs);
    let (_, differ) = check_status_text(SINGLE_RUN, &real, &expected, &[], &VELOCITY_FIELDS);
    println!("{SINGLE_RUN}: velocity lines that differ with the Doppler of the reader: {differ}");

    assert!(
        cast_dopplers(&mut epochs) > 0,
        "the cast changes no Doppler"
    );
    let [residual, state] = single_status(&epochs);
    check_status_text(SINGLE_RUN, &residual, &expected, &[], &[]);
    let expected = without_satellite_lines(&expected);
    check_status_text(SINGLE_RUN, &state, &expected, &[], &[]);
}

/// The run of RTK with a stored status file of level `state`: static with dynamics, the
/// ionosphere and the troposphere gradients estimated, GLONASS auto calibration.
const STATE_RUN: &str = "post_stat_state";

/// The interval (s) of the epochs of [`STATE_RUN`]: its option `-ti`.
const STATE_INTERVAL: f64 = 300.0;

/// The status text of level `state` of a run over files is that of C, with every line kind
/// of that level: the receiver bias lines and the fixed fields of the atmosphere too.
#[test]
fn the_status_text_of_a_run_of_level_state_is_that_of_c() {
    let conf = conf_entries(&read_reference_text(&format!("{STATE_RUN}.conf")));
    let base_position =
        EcefPosition::from_raw(["ant2-pos1", "ant2-pos2", "ant2-pos3"].map(|key| {
            let value = conf_value(&conf, key).trim().parse();
            value.expect("a coordinate")
        }));
    let path = testdata("reference").join(format!("{STATE_RUN}.conf"));
    let (set, notes) = read_options_file(path).expect("option file");
    assert!(notes.is_empty(), "{notes:?}");
    let (options, unsupported) = set.rtk_options();
    assert!(unsupported.is_empty(), "{unsupported:?}");

    // the reader with a step keeps the slip flags of the epochs that it leaves out
    let mut read = ObsReadOptions::default();
    read.interval = Some(STATE_INTERVAL);
    let [rover, base] = ["STR100", "STR200"].map(|station| {
        let name = format!("{station}AUS_R_20263000000_01H_30S_MO.rnx");
        let file = File::open(testdata("rinex").join(name)).expect("observation file");
        let observations = read_obs_with(BufReader::new(file), &read);
        observations.expect("observation file").epochs
    });
    assert_eq!(rover.len(), base.len());

    let nav = str1_nav();
    let mut rtk = Rtk::new(options).expect("valid options");
    let mut writer = StatusWriter::new(Vec::new(), StatusLevel::State);
    for (rover, base) in rover.iter().zip(&base) {
        assert_eq!(rover.time, base.time);
        let solution = rtk
            .solve(rover, base, &base_position, &nav)
            .expect("a solution");
        writer.write_rtk(&solution, &rtk).expect("written");
    }
    let written = String::from_utf8(writer.into_inner()).expect("text");
    let expected = read_reference_text(&format!("{STATE_RUN}.pos.stat"));
    let biases = expected.lines().filter(|line| line.starts_with("$HWBIAS,"));
    assert_eq!((expected.lines().count(), biases.count()), (507, 24));
    check_status_text(STATE_RUN, &written, &expected, &[], &[]);
}

/// One change of the single point options, or none.
type OptionChange = (&'static str, fn(&mut SppOptions));

/// The option sets of the comparison of the two solve entries.
const OPTION_CHANGES: [OptionChange; 4] = [
    ("default", |_| {}),
    ("QZSS ionosphere", |options| {
        options.ionosphere = SppIonosphere::BroadcastQzss;
    }),
    ("Doppler error", |options| options.doppler_error = 0.5),
    ("RAIM", |options| options.raim = true),
];

/// The results of both entries over `epochs` are equal, and the entries of the list fit the
/// solution and the epoch. Returns the text of the results and the number of epochs with a
/// record that RAIM left out. The text of a number holds every bit of it.
fn compare_entries(
    name: &str,
    options: &SppOptions,
    epochs: &[ObsEpoch],
    nav: &Navigation,
) -> (String, usize) {
    let mut plain = Spp::new(options.clone());
    let mut with_list = Spp::new(options.clone());
    let (mut text, mut excluded) = (String::new(), 0);
    for (index, epoch) in epochs.iter().enumerate() {
        let expected = plain.solve(epoch, nav);
        let detail = with_list.solve_with_satellites(epoch, nav);
        let result = detail
            .as_ref()
            .map(|(solution, _)| solution)
            .map_err(Clone::clone);
        let expected_text = format!("{:?}", expected.as_ref().map_err(Clone::clone));
        assert_eq!(
            format!("{result:?}"),
            expected_text,
            "{name}: epoch {index}"
        );
        text.push_str(&expected_text);
        let Ok((solution, satellites)) = detail else {
            continue;
        };
        let records: Vec<Satellite> = epoch
            .satellites
            .iter()
            .map(|record| record.satellite)
            .filter(|satellite| options.systems.contains(&satellite.system()))
            .collect();
        let listed: Vec<Satellite> = satellites.iter().map(|entry| entry.satellite).collect();
        assert_eq!(listed, records, "{name}: epoch {index}: order");
        let used = satellites.iter().filter(|entry| entry.used).count();
        assert_eq!(used, solution.satellites, "{name}: epoch {index}: used");
        for entry in &satellites {
            assert_eq!(
                entry.residual.is_some(),
                entry.used,
                "{name}: {index}: {entry:?}"
            );
        }
        if let Some(dropped) = solution.raim_excluded {
            let is_left = |entry: &SppSatellite| entry.satellite == dropped && !entry.used;
            assert!(satellites.iter().any(is_left), "{name}: epoch {index}");
            excluded += 1;
        }
    }
    (text, excluded)
}

/// `solve_with_satellites` gives the result of `solve`, bit by bit, over the hour of STR1
/// and over the fault file with RAIM. Each option that is switched on changes a result, so
/// that the comparison covers it.
#[test]
fn solve_with_satellites_gives_the_result_of_solve() {
    let clean = str1_epochs();
    let fault = read_obs_file(testdata("rinex").join("str1_raim_fault.rnx"))
        .expect("stored observation file")
        .epochs;
    let mut default_text = String::new();
    for (name, change) in OPTION_CHANGES {
        let mut options = single_options();
        change(&mut options);
        let epochs = if options.raim { &fault } else { &clean };
        let (text, excluded) = compare_entries(name, &options, epochs, &str1_nav());
        if name == "default" {
            default_text = text;
        } else {
            assert_ne!(text, default_text, "{name}: the option changes nothing");
        }
        assert_eq!(excluded > 0, options.raim, "{name}: {excluded} epochs");
    }
}

/// The two solve entries take the same ionosphere values when the values of GPS and those
/// of QZSS differ: with no values of QZSS, and with both sets. The values of GPS are the
/// default ones of RTKLIB-EX, those of QZSS come from a stored navigation header.
#[test]
fn solve_with_satellites_takes_the_ionosphere_of_the_option() {
    let epochs = str1_epochs();
    let mut broadcast = single_options();
    broadcast.ionosphere = SppIonosphere::Broadcast;
    let mut quasi_zenith = single_options();
    quasi_zenith.ionosphere = SppIonosphere::BroadcastQzss;
    for with_qzss in [false, true] {
        let mut nav = str1_nav();
        nav.merge(Navigation::new(Vec::new(), Some(Klobuchar::DEFAULT)));
        if with_qzss {
            let header = testdata("rinex").join("brdc3050_header.12q");
            nav.merge(read_nav_file(header).expect("stored header"));
        }
        assert_eq!(nav.qzss_klobuchar().is_some(), with_qzss);
        assert_ne!(nav.klobuchar(), nav.qzss_klobuchar());
        let name = format!("QZSS values: {with_qzss}");
        let (gps_text, _) = compare_entries(&name, &broadcast, &epochs, &nav);
        let (text, _) = compare_entries(&name, &quasi_zenith, &epochs, &nav);
        assert_ne!(text, gps_text, "{name}: the option changes nothing");
    }
}

/// The satellite lines come in the order of `Satellite`, also for an epoch whose records
/// come in another order.
#[test]
fn the_satellite_lines_of_single_point_are_sorted() {
    let mut epochs = single_epochs();
    epochs.truncate(1);
    epochs[0].satellites.reverse();
    let [residual, _] = single_status(&epochs);
    let written: Vec<Satellite> = residual
        .lines()
        .filter(|line| line.starts_with("$SAT,"))
        .map(|line| line.split(',').nth(3).expect("field").parse().expect("id"))
        .collect();
    assert!(written.len() > 1);
    assert!(written.is_sorted(), "{written:?}");
}
