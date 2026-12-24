//! A step over the observation epochs, on stored files. The slip flags of the epochs that
//! are left out are compared with a small reader in this file, and the positions from the
//! thinned files with the stored C output of the run `base_prefix`
//! (`testdata/reference/commands.txt`, section 42: static, base position of the station
//! file, step 900 s).

mod common;
mod rtk_harness;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, assert_rtk_pos_line, conf_entries, conf_value,
    parse_pos_lines, read_reference_text, testdata,
};
use rtk_harness::{
    RtkRun, WHOLE_C_TEXT_RULE, navsys_systems, pair_base_epochs, pair_options, pos_solution_lines,
    pos_solution_text_lines, read_rtk_run, run_engine,
};
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::signal::Code;
use rtklib2_formats::rinex::{ObsReadOptions, read_nav_file, read_obs_with};
use std::collections::BTreeSet;

const ROVER: &str = "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx";
const BASE: &str = "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx";
const NAVIGATION: &str = "rinex/STR100AUS_R_20263000000_01D_MN.rnx";

fn thinned(name: &str, step: f64) -> Vec<ObsEpoch> {
    let file = std::fs::File::open(testdata(name)).unwrap();
    let mut options = ObsReadOptions::default();
    options.interval = Some(step);
    read_obs_with(std::io::BufReader::new(file), &options)
        .unwrap()
        .epochs
}

/// A satellite and code with a slip flag, at a kept epoch.
type Flag = (usize, String, Code);

/// Reads a RINEX 3 file with this step by its columns and moves each slip flag of a left out
/// epoch to the next kept record with a phase. Gives the number of kept epochs, the flags of
/// the kept epochs, and how many of them come from left out ones.
fn flags_by_columns(name: &str, step: f64) -> (usize, BTreeSet<Flag>, usize) {
    let text = std::fs::read_to_string(testdata(name)).unwrap();
    let mut lines = text.lines();
    let mut types: Vec<(char, Vec<String>)> = Vec::new();
    for line in lines.by_ref() {
        let label = line.get(60..).unwrap_or("").trim_end();
        if label == "END OF HEADER" {
            break;
        }
        if label != "SYS / # / OBS TYPES" {
            continue;
        }
        let names = line[7..60].split_whitespace().map(str::to_owned);
        match line.chars().next() {
            Some(' ') => types.last_mut().unwrap().1.extend(names),
            Some(system) => types.push((system, names.collect())),
            None => {}
        }
    }
    let (mut kept, mut moved) = (0, 0);
    let mut held = BTreeSet::new();
    let mut flags = BTreeSet::new();
    let mut keep = false;
    for line in lines {
        if let Some(epoch) = line.strip_prefix('>') {
            let fields: Vec<f64> = epoch
                .split_whitespace()
                .map(|field| field.parse().unwrap())
                .collect();
            assert_eq!(fields[6], 0.0, "epoch flag");
            // All epochs are in one day, so the step counts from its start.
            let second = fields[3] * 3600.0 + fields[4] * 60.0 + fields[5];
            keep = (second + 0.025) % step <= 0.05;
            kept += usize::from(keep);
            continue;
        }
        let satellite = line[..3].to_owned();
        let system = satellite.chars().next().unwrap();
        let names = &types.iter().find(|(s, _)| *s == system).unwrap().1;
        for (slot, name) in names.iter().enumerate() {
            let Some(rest) = name.strip_prefix('L') else {
                continue;
            };
            let code = Code::from_rinex(rest).unwrap();
            let start = 3 + 16 * slot;
            let value = line.get(start..start + 14).unwrap_or("").trim();
            let phase = value.parse::<f64>().is_ok_and(|v| v != 0.0);
            let digit = line.get(start + 14..start + 15).unwrap_or("");
            let slip = digit.parse::<u8>().is_ok_and(|d| d & 1 != 0);
            let key = (satellite.clone(), code);
            if !keep {
                if slip {
                    held.insert(key);
                }
                continue;
            }
            let carried = phase && held.remove(&key);
            moved += usize::from(carried && !slip);
            // A kept record with no phase keeps its own flag.
            if carried || slip {
                flags.insert((kept - 1, satellite.clone(), code));
            }
        }
    }
    (kept, flags, moved)
}

#[test]
fn steps_move_the_slip_flags_as_a_reader_by_columns_does() {
    // All steps divide a day, so the step of the day is the step of the GPS week.
    for (step, epochs) in [(150.0, 24), (300.0, 12)] {
        let mut moved = 0;
        for name in [ROVER, BASE] {
            let (kept, want, carried) = flags_by_columns(name, step);
            let got = thinned(name, step);
            assert_eq!((got.len(), kept), (epochs, epochs), "{name} {step}");
            let got: BTreeSet<Flag> = got
                .iter()
                .enumerate()
                .flat_map(|(index, epoch)| {
                    epoch.satellites.iter().flat_map(move |sat| {
                        sat.signals
                            .iter()
                            .filter(|signal| signal.lli & 1 != 0)
                            .map(move |s| (index, sat.satellite.to_string(), s.code))
                    })
                })
                .collect();
            assert_eq!(got, want, "{name} {step}");
            moved += carried;
        }
        assert!(moved > 0, "step {step} moves no flag");
    }
}

#[test]
fn the_step_of_900_seconds_gives_the_positions_of_c() {
    let conf = conf_entries(&read_reference_text("post_base_prefix.conf"));
    let systems = navsys_systems(conf_value(&conf, "pos1-navsys").trim().parse().unwrap());
    // The first matching line of `testdata/station/stations.pos`.
    let base_position = geodetic_to_ecef(
        &Geodetic::try_new(
            (-35.316218_f64).to_radians(),
            149.010149_f64.to_radians(),
            802.5,
        )
        .unwrap(),
    );
    let (rover, base) = (thinned(ROVER, 900.0), thinned(BASE, 900.0));
    let times = |epochs: &[ObsEpoch]| epochs.iter().map(|e| e.time).collect::<Vec<_>>();
    let pairs = pair_base_epochs(&times(&rover), &times(&base), false);
    let run = RtkRun {
        conf,
        systems,
        rover,
        base,
        nav: read_nav_file(testdata(NAVIGATION)).unwrap(),
        base_position,
        pairs,
        stations: Default::default(),
    };
    let solutions: Vec<_> = run_engine(&run, pair_options(&run))
        .results
        .into_iter()
        .map(|result| result.expect("a solution"))
        .collect();
    let text = read_reference_text("post_base_prefix.pos");
    let lines = parse_pos_lines(&text);
    assert_eq!((solutions.len(), lines.len()), (4, 4));
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert_rtk_pos_line(
            "base_prefix, ",
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
    }
    if WHOLE_C_TEXT_RULE {
        let refs: Vec<_> = solutions.iter().collect();
        assert_eq!(pos_solution_lines(&refs), pos_solution_text_lines(&text));
    }
}

#[test]
fn engine_signals_only_changes_no_solution() {
    for name in ["multi_kin", "gps_nodyn"] {
        let mut run = read_rtk_run(name);
        let whole = run_engine(&run, pair_options(&run));
        let [rover, base, _] = rtk_harness::rtk_run_inputs(name);
        for (path, epochs) in [(rover, &mut run.rover), (base, &mut run.base)] {
            let file = std::fs::File::open(testdata(path)).unwrap();
            let mut options = ObsReadOptions::default();
            options.engine_signals_only = true;
            *epochs = read_obs_with(std::io::BufReader::new(file), &options)
                .unwrap()
                .epochs;
            let mut satellites = epochs.iter().flat_map(|epoch| &epoch.satellites);
            assert!(satellites.all(|sat| sat.signals.len() <= 4), "{name}");
        }
        let thin = run_engine(&run, pair_options(&run));
        assert_eq!(
            format!("{:?}", thin.results),
            format!("{:?}", whole.results),
            "{name}"
        );
    }
}
