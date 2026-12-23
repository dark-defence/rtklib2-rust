//! Checks of the live SPP session (`rtklib2_stream::session`).
//!
//! `start_position_does_not_change_the_result` (rule C8),
//! `start_position_does_not_change_the_multi_system_result` (rule C8M) and
//! `sbas_records_of_the_public_log_follow_c` (rules SB0 to SB3) run on public data. The
//! tests that start with `local_` read the local receiver log of every data set of the
//! record (`run_sets`). They are ignored and run only with `--ignored` and the variable
//! `RTKLIB2_LOCAL_TESTDATA`. `local_live_spp` uses the options of run 3 (GPS only).
//! `local_live_spp_gre` and `local_live_spp_all` use the systems of runs 4 and 5 of the
//! local data set; `local_live_spp_all_weighted` uses those of run 5 with the signal
//! strength weight on; all four share the function `check_live`.
//! The long public-data check compares the bounded store with unbounded navigation.
//! Each assert message starts with the id of its check; search the id in this file
//! to find the check.
//!
//! The local tests show no data. A failing check writes only its location (see
//! `quiet_panics`), so no value of the local files reaches the output. They compare with
//! `assert!` and a fixed text that starts with a rule id, and each cause has a line of its
//! own. No type of this file derives `Debug`.
//!
//! The oracle is the chain of the tests of `rtklib2-formats`: `decode_ubx_log`, the store
//! `Navigation::new` of the Kepler records (`NavEvent::Ephemeris`) of the log with the last
//! Klobuchar values and `Navigation::insert_glonass` of the GLONASS records, and `run_spp`
//! with the same options, on the epochs with their satellites sorted by satellite number
//! (the satellite order of RTKLIB-EX), as the session sorts them. The oracle
//! is not the `.pos` file of `rnx2rtkp`: the
//! 2.11 files round their values. The link to the C program is the tests `local_spp`,
//! `local_spp_304_gre` and `local_spp_304_all` of `tests/ubx_reference.rs` of
//! `rtklib2-formats`.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/convbin/mod.rs"]
mod convbin;
#[path = "../../rtklib2-formats/tests/local_record/mod.rs"]
mod local_record;

use convbin::{UbxLog, decode_ubx_log, run_spp};
use local_record::{Checked, LocalSet, Skip, premise, run_sets, ubx_log_relative};
use rtklib2_core::Error;
use rtklib2_core::ephemeris::{LiveNavigation, Navigation, SbasEphemeris};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasNav;
use rtklib2_formats::rinex::{
    NavFileKind, NavHeader, read_nav_file, read_obs_file, write_sbas_ephemeris,
};
use rtklib2_formats::ubx::FrameReader;
use rtklib2_stream::session::{SessionEvent, SessionStats, UbxSppSession};

/// The bound of a coordinate of two positions of the same epoch, in m (a start value,
/// `untested`; one constant for the rules C8 and L5). The two runs differ only in the
/// start position of the iteration. The last step of the iteration is below 1e-4 m
/// (`CONVERGENCE_LIMIT` of `spp/position.rs`). The step after it would be smaller by about
/// the ratio of the residuals to the distance of a satellite, which is far below 0.01. Each
/// iteration also takes the elevation mask, the weights, the troposphere and the
/// ionosphere at the current position (about 1e-4 of the troposphere delay per m of
/// height), and these changes with the position set the size of the next step too, but
/// they stay far below 0.01. So two runs that end near the same point differ by much less
/// than 1e-6 m, plus the rounding of a coordinate of 6.4e6 m in f64 (about 1e-9 m). This is
/// a sketch, not a proof. The rule C8 checks two starts only: (0, 0, 0) and the converged
/// position of the epoch before, on public data.
const LIVE_POSITION_BOUND: f64 = 1e-6;

/// The piece sizes for the byte stream: 1, 7, 10 * 10 and 1 << 12 bytes.
const PIECE_SIZES: [usize; 4] = [1, 7, 10 * 10, 1 << 12];

/// The two results of one epoch must agree: both `Ok` or both `Err`; two errors of the
/// same variant; two solutions with the same status, the same number of satellites and
/// each ECEF coordinate within `LIVE_POSITION_BOUND`, and the same systems in the list of
/// time offsets, in the same order (L5G). It is not `#[track_caller]` on
/// purpose: the line of each assert names its cause.
fn same_result(live: &Result<Solution, Error>, expected: &Result<Solution, Error>) {
    assert!(
        live.is_ok() == expected.is_ok(),
        "L5A one result is Ok and the other is Err"
    );
    if let (Err(live), Err(expected)) = (live, expected) {
        assert!(
            core::mem::discriminant(live) == core::mem::discriminant(expected),
            "L5B the errors have different variants"
        );
    }
    if let (Ok(live), Ok(expected)) = (live, expected) {
        assert!(live.status == expected.status, "L5C the statuses differ");
        assert!(
            live.satellites == expected.satellites,
            "L5D the numbers of satellites differ"
        );
        assert!(
            live.position
                .as_array()
                .iter()
                .zip(expected.position.as_array().iter())
                .all(|(a, b)| (a - b).abs() <= LIVE_POSITION_BOUND),
            "L5E a coordinate is outside the bound"
        );
        assert!(
            live.time_offsets
                .iter()
                .map(|offset| offset.system)
                .eq(expected.time_offsets.iter().map(|offset| offset.system)),
            "L5G the systems of the time offsets differ"
        );
    }
}

/// LB1: every field, including the representation of every floating value. The
/// destructuring makes an added solution field require an explicit comparison here.
fn same_solution_bits(live: &Solution, expected: &Solution) -> bool {
    let Solution {
        time,
        position,
        covariance,
        clock_bias,
        time_offsets,
        status,
        satellites,
        age,
        ratio,
        raim_excluded,
        velocity,
    } = live;
    let time_equal = time.secs() == expected.time.secs()
        && time.frac().to_bits() == expected.time.frac().to_bits();
    let numbers_equal = position
        .as_array()
        .iter()
        .chain(covariance.iter().flatten())
        .chain(core::iter::once(clock_bias))
        .map(|value| value.to_bits())
        .eq(expected
            .position
            .as_array()
            .iter()
            .chain(expected.covariance.iter().flatten())
            .chain(core::iter::once(&expected.clock_bias))
            .map(|value| value.to_bits()));
    let offsets_equal = time_offsets
        .iter()
        .map(|value| (value.system, value.offset.to_bits()))
        .eq(expected
            .time_offsets
            .iter()
            .map(|value| (value.system, value.offset.to_bits())));
    let velocity_equal = match (velocity, &expected.velocity) {
        (None, None) => true,
        (Some(live), Some(expected)) => {
            live.ecef
                .iter()
                .chain(live.covariance.iter().flatten())
                .map(|value| value.to_bits())
                .eq(expected
                    .ecef
                    .iter()
                    .chain(expected.covariance.iter().flatten())
                    .map(|value| value.to_bits()))
                && live.clock_drift.map(f64::to_bits) == expected.clock_drift.map(f64::to_bits)
        }
        _ => false,
    };
    time_equal
        && numbers_equal
        && offsets_equal
        && velocity_equal
        && *status == expected.status
        && *satellites == expected.satellites
        && age.map(f64::to_bits) == expected.age.map(f64::to_bits)
        && ratio.map(f64::to_bits) == expected.ratio.map(f64::to_bits)
        && *raim_excluded == expected.raim_excluded
}

/// LB1 also checks error payloads; a NaN and a signed zero keep their bits.
fn same_error_bits(live: &Error, expected: &Error) -> bool {
    match (live, expected) {
        (Error::BadGeometry { gdop: a }, Error::BadGeometry { gdop: b }) => {
            a.map(f64::to_bits) == b.map(f64::to_bits)
        }
        (Error::AgeOfDifferential { age: a }, Error::AgeOfDifferential { age: b }) => {
            a.to_bits() == b.to_bits()
        }
        _ => live == expected,
    }
}

/// LB1: controlled long uploads from public values. Shift all absolute record and
/// observation times by whole GPS weeks, keeping each original within-week value.
/// The repetitions and timing are made up; this proves equivalence, not accuracy.
/// Both stores see all records, in the same fixed input order. The ordinary store is
/// never pruned or built from selected winners. Each later week first solves before
/// uploads, then uploads the whole file and solves every original epoch.
#[test]
fn long_live_navigation_keeps_every_solution_and_error_bit() {
    /// More repetitions than needed for a second expiry; no runtime threshold.
    const WEEKS: i32 = 32;
    /// GPS week in seconds (`Time::from_gps_week`).
    const WEEK_S: f64 = 604_800.0;
    let source =
        read_nav_file(common::testdata("rinex/07590920.05n")).expect("LB1 public navigation file");
    let epochs = read_obs_file(common::testdata("rinex/07590920.05o"))
        .expect("LB1 public observations")
        .epochs;
    assert!(!epochs.is_empty(), "LB1 public epochs exist");
    let mut full = Navigation::new(Vec::new(), source.klobuchar().copied());
    let mut live = LiveNavigation::new();
    if let Some(value) = source.klobuchar() {
        assert!(
            live.set_klobuchar(*value).is_ok(),
            "LB1 finite public ionosphere"
        );
    }
    let options = SppOptions::default();
    let mut full_spp = Spp::new(options.clone());
    let mut live_spp = Spp::new(options);
    let mut successes_after_expiry = 0;
    let mut errors = 0;
    let mut negative_checked = false;
    for week in 0..WEEKS {
        let shift = f64::from(week) * WEEK_S;
        let mut first = epochs[0].clone();
        first.time = first.time + shift;
        // No uploaded record of the new week exists in either store yet.
        assert!(
            live.set_epoch(first.time, live_spp.state_satellites(&first))
                .is_ok(),
            "LB1 forward epoch needs no lost history"
        );
        let empty = live_spp.solve(&first, live.navigation());
        let expected = full_spp.solve(&first, &full);
        same_result(&empty, &expected);
        assert!(
            matches!((&empty, &expected), (Err(a), Err(b)) if same_error_bits(a, b)),
            "LB1 the pre-upload error and all payloads agree"
        );
        errors += 1;
        for original in source.ephemerides() {
            let mut record = original.clone();
            record.toe = record.toe + shift;
            record.toc = record.toc + shift;
            record.ttr = record.ttr + shift;
            record.week += week;
            full.insert(record.clone());
            assert!(
                live.insert(record).is_ok(),
                "LB1 a fixed upload fits the live bound"
            );
        }
        for original in &epochs {
            let mut epoch = original.clone();
            epoch.time = epoch.time + shift;
            assert!(
                live.set_epoch(epoch.time, live_spp.state_satellites(&epoch))
                    .is_ok(),
                "LB1 forward observation needs no lost history"
            );
            let result = live_spp.solve(&epoch, live.navigation());
            let expected = full_spp.solve(&epoch, &full);
            same_result(&result, &expected);
            match (&result, &expected) {
                (Ok(result), Ok(expected)) => {
                    assert!(
                        same_solution_bits(result, expected),
                        "LB1 a solution bit differs"
                    );
                    if week > 0 && live.navigation().ephemerides().len() < full.ephemerides().len()
                    {
                        successes_after_expiry += 1;
                    }
                    if !negative_checked {
                        let mut changed = expected.clone();
                        changed.covariance[0][0] =
                            f64::from_bits(changed.covariance[0][0].to_bits() ^ 1);
                        assert!(
                            !same_solution_bits(&changed, expected),
                            "LB1 a one-bit covariance change must fail"
                        );
                        negative_checked = true;
                    }
                }
                (Err(result), Err(expected)) => {
                    assert!(
                        same_error_bits(result, expected),
                        "LB1 an error payload differs"
                    );
                    errors += 1;
                }
                _ => panic!("LB1 result kind differs"),
            }
        }
    }
    assert!(
        successes_after_expiry > 0,
        "LB1 solutions follow actual expiry"
    );
    assert!(errors >= WEEKS, "LB1 ordinary errors were compared");
    assert!(negative_checked, "LB1 the changed-bit negative example ran");
    assert!(
        live.navigation().ephemerides().len() < full.ephemerides().len(),
        "LB1 the full oracle grows while live records expire"
    );
}

/// The pairs of C8 and C8M: for each epoch k of 1 or more, a new `Spp` that solves only
/// epoch k, and a new `Spp` that solves epoch k-1 and then epoch k, agree (`same_result`).
/// Returns the number of pairs where both epochs give `Ok`. This is the basis of L5: the
/// session starts each epoch where the last epoch ended, the oracle run starts them in
/// another way. Only a pair where both epochs give `Ok` counts, because after an epoch with
/// an error the second `Spp` can still start at (0, 0, 0): an epoch that does not converge
/// leaves the position of the engine as it was, and only an error after the convergence (a
/// bad geometry) moves it (doc of `Spp::solve`).
fn agreeing_pairs(epochs: &[ObsEpoch], nav: &Navigation, options: &SppOptions) -> usize {
    let mut pairs_ok = 0;
    for pair in epochs.windows(2) {
        let alone = Spp::new(options.clone()).solve(&pair[1], nav);
        let mut after_previous = Spp::new(options.clone());
        let previous = after_previous.solve(&pair[0], nav);
        let chained = after_previous.solve(&pair[1], nav);
        same_result(&alone, &chained);
        if previous.is_ok() && alone.is_ok() {
            pairs_ok += 1;
        }
    }
    pairs_ok
}

/// C8 (public data): the start position of `Spp` does not change the result beyond
/// `LIVE_POSITION_BOUND`, for the default options, with the full stored navigation file
/// (`agreeing_pairs`). The test proves the agreement within the bound for these files, not
/// for every input.
#[test]
fn start_position_does_not_change_the_result() {
    let epochs = read_obs_file(common::testdata("rinex/07590920.05o"))
        .expect("stored observation file")
        .epochs;
    let nav =
        read_nav_file(common::testdata("rinex/07590920.05n")).expect("stored navigation file");
    assert!(epochs.len() >= 2, "C8 the stored file has two epochs");
    assert!(
        agreeing_pairs(&epochs, &nav, &SppOptions::default()) >= 1,
        "C8 at least one pair where both epochs give Ok"
    );
}

/// C8M (public data): the same as C8 for the systems of run 5 (`-sys G,R,E,J,C`,
/// `convbin::RUN_5_SYSTEMS`) on the files of the station STR1 of
/// `rtklib2-formats/tests/spp_multi_reference.rs`. It is the basis of L5 for all systems.
#[test]
fn start_position_does_not_change_the_multi_system_result() {
    let Ok(obs) = read_obs_file(common::testdata(
        "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    )) else {
        panic!("C8M the stored observation file cannot be read");
    };
    let Ok(nav) = read_nav_file(common::testdata("rinex/STR100AUS_R_20263000000_01D_MN.rnx"))
    else {
        panic!("C8M the stored navigation file cannot be read");
    };
    assert!(obs.epochs.len() >= 2, "C8M the stored file has two epochs");
    let options = convbin::options_of(&convbin::RUN_5_SYSTEMS);
    assert!(
        agreeing_pairs(&obs.epochs, &nav, &options) >= 1,
        "C8M at least one pair where both epochs give Ok"
    );
}

/// Rules SB0 to SB3: the SBAS records of the session for the public log
/// `testdata/raw/ubx_20080526.ubx`. Source of the expected values: the navigation file
/// that the C program `convbin` wrote for this log, run u1 of section 19 of
/// `testdata/reference/commands.txt`. The converter of RTKLIB-EX writes a record each
/// time its SBAS correction store takes a new one; its real-time server runs the same
/// store update (RTKLIB-EX source, read).
///
/// * SB0 the file has 4 SBAS records and at most 2 of each satellite, so the store of 2
///   records for each PRN holds all of them after the log;
/// * SB1 the session gives one `Ephemeris` event for each, in the order of the file (the
///   reader keeps the order of the SBAS record compare of RTKLIB-EX, which for this
///   file is the order of its lines);
/// * SB2 after the log the store holds them in the order of the array of RTKLIB-EX: the
///   current record of each PRN, by PRN, then the previous ones;
/// * SB3 each record of the store writes the RINEX 3.04 text of its record of the file
///   (the file has 13 significant digits of each value).
#[test]
fn sbas_records_of_the_public_log_follow_c() {
    let c_nav = read_nav_file(common::testdata("reference/ubx_20080526_304.nav"))
        .expect("the navigation file of run u1");
    let c_records = c_nav.sbas_ephemerides();
    let of_satellite = |record: &SbasEphemeris| {
        c_records
            .iter()
            .filter(|other| other.satellite == record.satellite)
            .count()
    };
    assert!(
        c_records.len() == 4 && c_records.iter().all(|record| of_satellite(record) <= 2),
        "SB0 the file has 4 SBAS records, at most 2 of each satellite"
    );

    let bytes = std::fs::read(common::testdata("raw/ubx_20080526.ubx")).expect("the public log");
    let mut session = UbxSppSession::new(SppOptions::default());
    let mut events = Vec::new();
    session.push_bytes(&bytes, &mut events);
    let sbas_events: Vec<Satellite> = events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Ephemeris { satellite } if satellite.system() == System::Sbas => {
                Some(*satellite)
            }
            _ => None,
        })
        .collect();
    let file_order: Vec<Satellite> = c_records.iter().map(|record| record.satellite).collect();
    assert_eq!(
        sbas_events, file_order,
        "SB1 the SBAS events follow the file"
    );

    // Slot `prn - 120` of the array of RTKLIB-EX holds the current record, slot
    // `prn - 120 + 39` the previous one.
    let is_previous = |record: &SbasEphemeris| {
        c_records
            .iter()
            .any(|other| other.satellite == record.satellite && other.t0 > record.t0)
    };
    let mut expected: Vec<&SbasEphemeris> = c_records.iter().collect();
    expected.sort_by_key(|record| (is_previous(record), record.satellite));
    let held = session.navigation().sbas_ephemerides();
    let key = |record: &SbasEphemeris| (record.satellite, record.t0);
    assert_eq!(
        held.iter().map(key).collect::<Vec<_>>(),
        expected
            .iter()
            .map(|record| key(record))
            .collect::<Vec<_>>(),
        "SB2 the store holds the records in the order of the C array"
    );

    let mut header = NavHeader::new(304, NavFileKind::Mixed);
    header.systems = Vec::from([System::Sbas]);
    let text = |record: &SbasEphemeris| {
        let mut out = String::new();
        write_sbas_ephemeris(&mut out, &header, record).expect("the record text");
        out
    };
    for (record, want) in held.iter().zip(&expected) {
        assert_eq!(text(record), text(want), "SB3 {}", record.satellite);
    }
}

/// What the local tests need, read once (premises L0).
struct LocalLog {
    bytes: Vec<u8>,
    log: UbxLog,
    /// The epochs of the oracle: the epochs of the log with the satellites of each epoch
    /// sorted by satellite number, as RTKLIB-EX does. The sort is written here with
    /// `sort_by_key`, not with the function of the session.
    epochs: Vec<ObsEpoch>,
    /// The store of the oracle: the Kepler records and the GLONASS records of the log, the
    /// last Klobuchar values.
    full: Navigation,
    options: SppOptions,
}

/// Reads the log and prepares the oracle for `options` (rule L0, and the set-up causes).
fn read_local_log(set: &LocalSet, options: SppOptions) -> Result<LocalLog, Skip> {
    let log_file = set.file(&ubx_log_relative(set.name()));
    let bytes = std::fs::read(log_file);
    assert!(bytes.is_ok(), "K-LOG the log can be read");
    let bytes = bytes.unwrap_or_default();
    let log = decode_ubx_log(&bytes);
    premise(!log.epochs.is_empty(), "L0A the oracle gives an epoch")?;
    premise(
        log.nav.iter().any(
            |event| matches!(event, NavEvent::Ephemeris(eph) if eph.satellite.system() == System::Gps)
        ),
        "L0B the oracle gives a GPS ephemeris event",
    )?;
    premise(
        log.nav
            .iter()
            .any(|event| matches!(event, NavEvent::Klobuchar(_))),
        "L0C the oracle gives a Klobuchar event",
    )?;
    premise(
        !log.glonass_ephemerides().is_empty(),
        "L0D the oracle gives a GLONASS record",
    )?;
    let mut epochs = log.epochs.clone();
    for epoch in &mut epochs {
        epoch.satellites.sort_by_key(|obs| obs.satellite);
    }
    let records = log
        .nav
        .iter()
        .filter_map(|event| match event {
            NavEvent::Ephemeris(eph) => Some(eph.clone()),
            _ => None,
        })
        .collect();
    let mut full = Navigation::new(records, log.last_klobuchar().copied());
    for glonass in log.glonass_ephemerides() {
        full.insert_glonass(glonass.clone());
    }
    Ok(LocalLog {
        bytes,
        log,
        epochs,
        full,
        options,
    })
}

/// The result of one run of a session over the log.
struct LiveRun {
    events: Vec<SessionEvent>,
    navigation: Navigation,
    stats: SessionStats,
    /// For each `Epoch` event, in order: whether the store of the session gives the same
    /// inputs as the full store (see `is_complete`).
    complete: Vec<bool>,
    /// The frames that the reader cut.
    frames: u64,
}

/// An epoch is complete when, for each satellite of the epoch of the oracle whose system
/// is in the options, the session and the full store select the same record at the epoch
/// time and hold the same first record of the satellite (that one gives the group delay;
/// for GLONASS also the channel), and both hold the same Klobuchar values. For a GLONASS
/// satellite the records are the GLONASS records (`select_glonass`); for every other
/// system they are the Kepler records (`select`). An epoch that the oracle does not have
/// is not complete (the rule L1A fails then).
fn is_complete(
    epoch: Option<&ObsEpoch>,
    time: Time,
    live: &Navigation,
    full: &Navigation,
    options: &SppOptions,
) -> bool {
    let Some(epoch) = epoch else {
        return false;
    };
    live.klobuchar() == full.klobuchar()
        && epoch
            .satellites
            .iter()
            .filter(|obs| options.systems.contains(&obs.satellite.system()))
            .all(|obs| {
                let satellite = obs.satellite;
                if satellite.system() == System::Glonass {
                    let first = |nav: &Navigation| {
                        nav.glonass_ephemerides()
                            .iter()
                            .find(|eph| eph.satellite == satellite)
                            .cloned()
                    };
                    live.select_glonass(satellite, time) == full.select_glonass(satellite, time)
                        && first(live) == first(full)
                } else {
                    let first = |nav: &Navigation| {
                        nav.ephemerides()
                            .iter()
                            .find(|eph| eph.satellite == satellite)
                            .cloned()
                    };
                    live.select(satellite, time) == full.select(satellite, time)
                        && first(live) == first(full)
                }
            })
}

/// Cuts the log into frames with one `FrameReader` and gives each frame to
/// `push_frame` of one session.
fn run_frames(local: &LocalLog) -> LiveRun {
    let mut reader = FrameReader::new();
    reader.push(&local.bytes);
    let mut session = UbxSppSession::new(local.options.clone());
    let mut events = Vec::new();
    let mut complete = Vec::new();
    let mut frames = 0;
    while let Some(frame) = reader.next_frame() {
        frames += 1;
        let before = events.len();
        session.push_frame(&frame, &mut events);
        for event in &events[before..] {
            if let SessionEvent::Epoch { time, .. } = event {
                let epoch = local.epochs.get(complete.len());
                complete.push(is_complete(
                    epoch,
                    *time,
                    session.navigation(),
                    &local.full,
                    &local.options,
                ));
            }
        }
    }
    LiveRun {
        events,
        navigation: session.navigation().clone(),
        stats: session.stats(),
        complete,
        frames,
    }
}

/// The `Epoch` events of a run, as (time, result).
fn epoch_events(events: &[SessionEvent]) -> Vec<(Time, &Result<Solution, Error>)> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Epoch { time, result } => Some((*time, result)),
            _ => None,
        })
        .collect()
}

/// Rules L0 to L5: the session with `options`, run frame by frame over the local log,
/// against the oracle. `shown` lists the systems (other than GPS) that the log must hold
/// and that a complete epoch must show in the solution of the session (L0E, L0F, L4C to
/// L4E).
///
/// * L1 the `Epoch` events come in the order and with the times of the epochs of the
///   oracle, and in the oracle the satellites of an epoch are sorted;
/// * L2 after the log the Kepler records (`ephemerides()`), the GLONASS records
///   (`glonass_ephemerides()`) and the Klobuchar values of the store equal those of the
///   full store, and the numbers of `Ephemeris` and `Klobuchar` events equal those of the
///   oracle (L2C counts the `Ephemeris` events of the session, Kepler, GLONASS and SBAS,
///   against the `Ephemeris` and `GlonassEphemeris` events of the log and the SBAS
///   messages of the log that give a new record to an `SbasNav`);
/// * L3 no waiting message was dropped (the log is within `EARLY_SUBFRAME_LIMIT`);
/// * L4 the log has a complete epoch, and one where both runs give `Ok`; for each system of
///   `shown`, a complete epoch where both runs give `Ok` and the solution of the session
///   lists the system in `time_offsets` (L4C GLONASS, L4D Galileo, L4E BeiDou);
/// * L5 for each complete epoch the session and `run_spp` over the full store agree
///   (`same_result`, within `LIVE_POSITION_BOUND`, and the same systems in `time_offsets`).
///
/// The function does not prove that an incomplete epoch is right, and a pass says only
/// "within the bound".
fn check_live(set: &LocalSet, options: SppOptions, shown: &[System]) -> Checked {
    let local = read_local_log(set, options)?;
    let wants = |system: System| shown.contains(&system);
    premise(
        !wants(System::Galileo) || !local.log.ephemerides_of(System::Galileo).is_empty(),
        "L0E the oracle gives a Galileo record",
    )?;
    premise(
        !wants(System::BeiDou) || !local.log.ephemerides_of(System::BeiDou).is_empty(),
        "L0F the oracle gives a BeiDou record",
    )?;
    let run = run_frames(&local);
    let epochs = epoch_events(&run.events);

    // L3 comes first: a dropped waiting message would fail L1 and L2 before this rule.
    premise(
        run.stats.dropped_subframes == 0,
        "L3 a waiting message was dropped",
    )?;

    // L1: an event for every epoch, also without a solution (LD6 of
    // `rtklib2_stream::session`).
    assert!(
        epochs.len() == local.epochs.len(),
        "L1A the number of epochs differs from the oracle"
    );
    assert!(
        epochs
            .iter()
            .zip(local.epochs.iter())
            .all(|((time, _), epoch)| *time == epoch.time),
        "L1B an epoch time differs from the oracle"
    );

    // L2
    assert!(
        run.navigation.ephemerides() == local.full.ephemerides(),
        "L2A the records of the store differ from the oracle"
    );
    assert!(
        run.navigation.klobuchar() == local.full.klobuchar(),
        "L2B the Klobuchar values differ from the oracle"
    );
    assert!(
        run.navigation.glonass_ephemerides() == local.full.glonass_ephemerides(),
        "L2E the GLONASS records of the store differ from the oracle"
    );
    let mut oracle_sbas = SbasNav::new();
    let oracle_ephemeris = local
        .log
        .nav
        .iter()
        .filter(|event| match event {
            NavEvent::Ephemeris(_) | NavEvent::GlonassEphemeris(_) => true,
            NavEvent::SbasMessage(message) => oracle_sbas.push(message).is_some(),
            _ => false,
        })
        .count();
    let live_ephemeris = run
        .events
        .iter()
        .filter(|event| matches!(event, SessionEvent::Ephemeris { .. }))
        .count();
    assert!(
        live_ephemeris == oracle_ephemeris,
        "L2C the number of Ephemeris events differs from the oracle"
    );
    let oracle_klobuchar = local
        .log
        .nav
        .iter()
        .filter(|event| matches!(event, NavEvent::Klobuchar(_)))
        .count();
    let live_klobuchar = run
        .events
        .iter()
        .filter(|event| matches!(event, SessionEvent::Klobuchar))
        .count();
    assert!(
        live_klobuchar == oracle_klobuchar,
        "L2D the number of Klobuchar events differs from the oracle"
    );

    // L4 and L5
    let expected = run_spp(local.options.clone(), &local.epochs, &local.full);
    assert!(
        run.complete.len() == epochs.len() && expected.len() == epochs.len(),
        "L5F the lists of epochs have different lengths"
    );
    premise(
        run.complete.iter().any(|complete| *complete),
        "L4A the log has no complete epoch",
    )?;
    let both_ok = run
        .complete
        .iter()
        .zip(epochs.iter().zip(expected.iter()))
        .filter(|(complete, ((_, live), expected))| **complete && live.is_ok() && expected.is_ok())
        .count();
    premise(both_ok >= 1, "L4B no complete epoch gives Ok in both runs")?;
    let shown_in_both = |system: System| {
        run.complete
            .iter()
            .zip(epochs.iter().zip(expected.iter()))
            .any(|(complete, ((_, live), expected))| {
                *complete
                    && expected.is_ok()
                    && live.as_ref().is_ok_and(|solution| {
                        solution
                            .time_offsets
                            .iter()
                            .any(|offset| offset.system == system)
                    })
            })
    };
    premise(
        !wants(System::Glonass) || shown_in_both(System::Glonass),
        "L4C no complete epoch uses a GLONASS satellite",
    )?;
    premise(
        !wants(System::Galileo) || shown_in_both(System::Galileo),
        "L4D no complete epoch uses a Galileo satellite",
    )?;
    premise(
        !wants(System::BeiDou) || shown_in_both(System::BeiDou),
        "L4E no complete epoch uses a BeiDou satellite",
    )?;
    for (complete, ((_, live), expected)) in
        run.complete.iter().zip(epochs.iter().zip(expected.iter()))
    {
        if *complete {
            same_result(live, expected);
        }
    }
    Ok(())
}

/// Rules L0 to L5 with the options of run 3 (`-sys G`, `convbin::gps_options`): no system
/// is shown.
#[test]
#[ignore = "local data"]
fn local_live_spp() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_live(set, convbin::gps_options(), &[])
    });
}

/// Rules L0 to L5 with the systems of run 4 (`-sys G,R,E`): GLONASS and Galileo are shown.
#[test]
#[ignore = "local data"]
fn local_live_spp_gre() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_live(
            set,
            convbin::options_of(&convbin::RUN_4_SYSTEMS),
            &[System::Glonass, System::Galileo],
        )
    });
}

/// Rules L0 to L5 with the systems of run 5 (`-sys G,R,E,J,C`): GLONASS, Galileo and BeiDou
/// are shown.
#[test]
#[ignore = "local data"]
fn local_live_spp_all() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_live(
            set,
            convbin::options_of(&convbin::RUN_5_SYSTEMS),
            &[System::Glonass, System::Galileo, System::BeiDou],
        )
    });
}

/// Rules L0 to L5 with the systems of run 5 and the signal strength weight on
/// (`SppOptions::snr_error` 0.003 m): the session and the file path with the same options
/// give the same results. It compares the two paths only, not the output of the C program.
#[test]
#[ignore = "local data"]
fn local_live_spp_all_weighted() {
    run_sets(&common::local_testdata_dir(), |set| {
        let mut options = convbin::options_of(&convbin::RUN_5_SYSTEMS);
        options.snr_error = 0.003;
        check_live(
            set,
            options,
            &[System::Glonass, System::Galileo, System::BeiDou],
        )
    });
}

/// Rule L6: the byte stream pushed with `push_bytes` in pieces of the sizes of
/// `PIECE_SIZES` gives the events of the frame run, the same store, and a reader that
/// cut the same number of frames.
#[test]
#[ignore = "local data"]
fn local_live_chunks() {
    run_sets(&common::local_testdata_dir(), check_chunks);
}

/// The check of `local_live_chunks` on one data set.
fn check_chunks(set: &LocalSet) -> Checked {
    let local = read_local_log(set, convbin::gps_options())?;
    let run = run_frames(&local);
    for size in PIECE_SIZES {
        let mut session = UbxSppSession::new(local.options.clone());
        let mut events = Vec::new();
        for piece in local.bytes.chunks(size) {
            session.push_bytes(piece, &mut events);
        }
        assert!(events == run.events, "L6A the events depend on the pieces");
        assert!(
            session.navigation().ephemerides() == run.navigation.ephemerides(),
            "L6B the store depends on the pieces"
        );
        assert!(
            session.stats().reader.frames == run.frames,
            "L6C the number of frames depends on the pieces"
        );
    }
    Ok(())
}
