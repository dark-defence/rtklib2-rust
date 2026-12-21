//! Local tests that check the UBX decoders against the C output made from the local
//! receiver log, and the SPP solutions against the site point. Every test here is ignored
//! and starts with `local_`: it runs only with `--ignored` and the variable
//! `RTKLIB2_LOCAL_TESTDATA`. Each test runs its check on every data set of the record
//! (`run_sets`). These tests show no data. A failing check writes only its location (see
//! `quiet_panics`), so no value of the local files reaches the output. They compare with
//! `assert!` and a rule id, never with a macro that shows both values. The prints are the
//! status lines of `run_sets` and the line of band counts of `check_site`: counts of
//! epochs only, no value, no position and no time. Each assert message starts with the id
//! of its check; search the id in this file to find the check.

mod common;
mod convbin;
mod local_record;

use common::PosLine;
use convbin::{NavValue, Q_VALUES, RINEX_VERSION, SppCounts, SppRule, glonass_file_svh};
use local_record::{
    Checked, LOCAL_FOLDER_PREFIX, LocalRecord, LocalSet, RECORD_SYSTEM_ORDER, RECORD_SYSTEMS,
    data_set_files, premise, rinex2_gnav_relative, rinex2_nav_relative, rinex2_obs_relative,
    rinex3_nav_combined_relative, rinex3_nav_no_sbas_relative, rinex3_nav_relative,
    rinex3_obs_combined_relative, rinex3_obs_no_sbas_relative, rinex3_obs_relative, run_sets,
    spp_all_pos_relative, spp_gps_pos_relative, spp_gre_pos_relative, ubx_log_relative,
};
use rtklib2_core::Error;
use rtklib2_core::ephemeris::{GlonassEphemeris, GroupDelay, Navigation, SbasEphemeris, ura_index};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::System;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasNav;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

/// A count of the log as the `u64` of the record.
fn as_record_count(number: usize) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

/// The number of satellites of each system, in the order of the record counts (G R E S J
/// C I).
fn counts_per_system(
    satellites: impl Iterator<Item = rtklib2_core::sat::Satellite>,
) -> [u64; RECORD_SYSTEMS] {
    let mut counts = [0; RECORD_SYSTEMS];
    for satellite in satellites {
        let position = RECORD_SYSTEM_ORDER
            .iter()
            .position(|system| *system == satellite.system());
        if let Some(position) = position {
            counts[position] += 1;
        }
    }
    counts
}

/// Rule R4: the block of the data set passes the rules P1, P2 and P4 to P11 with the table, it
/// lists the 12 files of the record script in `testdata-local/reference/data-sets.txt`, and each
/// file is in the local folder with the size of its line. Rule R4B: the second block lists the
/// files of runs 9 and 11, and each listed file is in the local folder with the size of its
/// line. The SHA-256 values are checked by hand, not by a test.
///
/// The existence of each file is checked by `local_file`, which is `#[track_caller]`, so
/// the location of a failure names the line of the call.
#[test]
#[ignore = "local data"]
fn local_record() {
    run_sets(&common::local_testdata_dir(), check_record);
}

/// Each file of the block is in the local folder with the size of its line (R4 and R4B).
fn check_listed_files(set: &LocalSet, record: &LocalRecord) {
    for (path, size) in record.files() {
        let relative = path.strip_prefix(LOCAL_FOLDER_PREFIX);
        assert!(
            relative.is_some(),
            "R4 the path starts with the local folder"
        );
        let on_disk = set.file(relative.unwrap_or_default());
        let metadata = std::fs::metadata(on_disk);
        assert!(metadata.is_ok(), "R4 the file has metadata");
        let on_disk_size = metadata.map_or(0, |m| m.len());
        assert!(
            on_disk_size == size,
            "R4 the size of the file is the size of the record"
        );
    }
}

/// The check of `local_record` on one data set.
fn check_record(set: &LocalSet) -> Checked {
    let record = set.record();
    let listed: Vec<String> = record.files().map(|(path, _)| path.to_string()).collect();
    assert!(
        listed == data_set_files(set.name()),
        "R4 the block lists the files of the data set"
    );
    check_listed_files(set, &record);
    let record_b = set.record_b();
    for relative in [
        rinex3_obs_combined_relative(set.name()),
        rinex3_nav_combined_relative(set.name()),
        rinex3_obs_no_sbas_relative(set.name()),
        rinex3_nav_no_sbas_relative(set.name()),
    ] {
        let path = format!("{LOCAL_FOLDER_PREFIX}{relative}");
        assert!(
            record_b.files().any(|(listed, _)| listed == path),
            "R4B the second block lists the run 9 and run 11 files"
        );
    }
    check_listed_files(set, &record_b);
    Ok(())
}

/// Rules O0 to O5: the observations that the RAWX decoder gives, after the rules that
/// convbin applies (`convbin::written_epochs`), against the 2.11 observation file of
/// run 1 and against the record. The counts come from the record (`count`), never from
/// this test.
#[test]
#[ignore = "local data"]
fn local_observations() {
    run_sets(&common::local_testdata_dir(), check_observations);
}

/// The check of `local_observations` on one data set.
fn check_observations(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let obs_file = set.file(&rinex2_obs_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "O0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let obs = convbin::read_obs_211(&obs_file);
    let (written, shared) = convbin::written_epochs(&log.epochs, &obs.types);

    // O0 premises. K2 of `rtklib2_formats::ubx::rawx`: C reads measurements only while
    // `n<MAXOBS` (`src/rcv/ublox.c:443`) and `n` grows at `src/rcv/ublox.c:532`, so an epoch
    // with exactly MAXOBS satellites already loses the later signals. The premise is fewer than
    // MAXOBS satellites.
    premise(
        log.epochs
            .iter()
            .all(|epoch| epoch.satellites.len() < convbin::MAXOBS),
        "O0 an epoch has MAXOBS satellites or more (K2)",
    )?;
    premise(shared == 0, "O0 a slot has two signals (K1)")?;

    // O1 the number of types and of epochs. The set must have epochs, so the comparison
    // below cannot pass on an empty set.
    premise(record.count("N01")[0] > 0, "O1 the file has epochs")?;
    assert!(
        as_record_count(obs.types.len()) == record.count("N04")[0],
        "O1 the number of types"
    );
    assert!(
        as_record_count(obs.epochs.len()) == record.count("N01")[0],
        "O1 the number of epochs of the file"
    );
    assert!(
        as_record_count(written.len()) == record.count("N01")[0],
        "O1 the number of written epochs"
    );

    // O2 the satellites per system against the record; the record has none of J C I.
    let in_file = counts_per_system(
        obs.epochs
            .iter()
            .flat_map(|epoch| epoch.satellites.iter().copied()),
    );
    let in_written = counts_per_system(
        written
            .iter()
            .flat_map(|epoch| epoch.satellites.iter().map(|sat| sat.satellite)),
    );
    let by_system = record.count("N02");
    assert!(
        RECORD_SYSTEM_ORDER
            .iter()
            .zip(by_system)
            .all(|(system, n)| convbin::in_version_211(*system) || *n == 0),
        "O2 the record has no system that a 2.11 file cannot hold"
    );
    assert!(in_file[..] == by_system[..], "O2 the systems in the file");
    assert!(
        in_written[..] == by_system[..],
        "O2 the systems in the written epochs"
    );

    for (written_epoch, epoch_text) in written.iter().zip(&obs.epochs) {
        // O3 the same satellites in the same order, and the time.
        let same_satellites = written_epoch
            .satellites
            .iter()
            .map(|sat| sat.satellite)
            .eq(epoch_text.satellites.iter().copied());
        assert!(same_satellites, "O3 the satellites and their order");
        let text_time = Time::from_calendar(CalendarFields::from_raw(epoch_text.calendar));
        assert!(text_time.is_ok(), "O3 the time of the file is a time");
        let time_difference = written_epoch.time - text_time.unwrap_or(written_epoch.time);
        assert!(
            time_difference.abs() <= convbin::print_bound(convbin::SECOND_DECIMALS),
            "O3 the epoch time"
        );

        for (sat, fields) in written_epoch.satellites.iter().zip(&epoch_text.fields) {
            let codes = convbin::slot_codes(&sat.slots);
            for (rinex_type, field) in obs.types.iter().zip(fields) {
                // O4 the value of the field.
                let kind = rinex_type.bytes().next().unwrap_or(b'?');
                assert!(
                    matches!(kind, b'C' | b'P' | b'L' | b'D' | b'S'),
                    "O4 the type has a known kind"
                );
                let slot = convbin::rinex2_slot(
                    convbin::RINEX_VERSION,
                    sat.satellite.system(),
                    &codes,
                    rinex_type,
                );
                let signal = slot.and_then(|index| sat.slots[index].as_ref());
                let kind = char::from(kind);
                let value = signal.and_then(|signal| convbin::signal_kind_value(signal, kind));
                assert!(
                    value.is_some() == field.value.is_some(),
                    "O4 the field is blank exactly when there is no value"
                );
                if let (Some(value), Some(printed)) = (value, field.value) {
                    assert!(
                        convbin::printed_value_matches(value, printed),
                        "O4 the value of the field"
                    );
                }

                // O5 the LLI digit of a phase field and the blank deviation.
                let expected_lli = convbin::printed_lli(signal, kind);
                assert!(field.lli == expected_lli, "O5 the LLI digit");
                assert!(field.deviation_blank, "O5 the deviation column is blank");
            }
        }
    }
    Ok(())
}

/// Checks one ION value: `|x - p| <= 0.51 * 10^(E-4)` and for a printed zero
/// `|x| < 1e-99`. One call for each value, so the location names the value.
#[track_caller]
fn same_ion_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::ION_DIGITS),
        "N3 an ION value"
    );
}

/// Rules N0 to N3: the GPS ephemerides and the ION values that the SFRBX decoder gives,
/// against the 2.11 GPS navigation file of run 1 and against the record. The k-th GPS
/// ephemeris event of the log pairs with the k-th record of the file: both write a record
/// at each new ephemeris, from a fresh state, in log order, and version 2.11 has no QZSS
/// (`src/convrnx.c:1480`).
///
/// Premise of the week: C sets the week of an ephemeris from the clock of the computer
/// (`adjgpsweek`, `src/rcvraw.c:1084`). The decoder uses the formula of `adjgpsweek` with
/// the time of the epoch in place of the clock (`full_week`, `src/navmsg/gps_lnav.rs`).
/// The two weeks are equal when the clock of the C run is in the window of `adjgpsweek` for
/// the week of the data (section 10 of `testdata/reference/commands.txt`, "GPS week"). If
/// the clock of the run was outside it, the `week` line of N2 fails.
///
/// The pairing by order also needs that C and the decoder start a new record by the same
/// rule (IODE, IODC, `toe` or `toc` differ); a difference shows as N1 or N2.
#[test]
#[ignore = "local data"]
fn local_navigation() {
    run_sets(&common::local_testdata_dir(), check_navigation);
}

/// The check of `local_navigation` on one data set.
fn check_navigation(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&rinex2_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "N0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let nav = convbin::read_nav_211(&nav_file);
    let events = log.gps_ephemerides();

    // N0 premise: the log has an epoch.
    premise(!log.epochs.is_empty(), "N0 the log has an epoch")?;

    // N1 the number of records and of lines left, against the record and the log. The
    // set must have records, so the loop below cannot pass on an empty set.
    premise(record.count("N06")[0] > 0, "N1 the file has records")?;
    assert!(
        as_record_count(nav.records.len()) == record.count("N06")[0],
        "N1 the number of records"
    );
    assert!(
        nav.records.len() == events.len(),
        "N1 the number of ephemeris events"
    );
    assert!(
        as_record_count(nav.lines_left) == record.count("N06")[1],
        "N1 the lines left"
    );

    for (eph, rec) in events.iter().zip(&nav.records) {
        // N2 the satellite and the time of clock.
        assert!(
            eph.satellite.system() == System::Gps,
            "N2 the satellite is GPS"
        );
        assert!(eph.satellite.prn() == rec.prn, "N2 the PRN of the record");
        let toc = Time::from_calendar(CalendarFields::from_raw(rec.toc));
        assert!(toc.is_ok(), "N2 the toc of the record is a time");
        let toc_difference = eph.toc - toc.unwrap_or(eph.toc);
        assert!(
            toc_difference.abs() <= convbin::print_bound(convbin::TOC_DECIMALS),
            "N2 the toc"
        );

        convbin::assert_gps_record(eph, &rec.values, eph.fit, "N2");
    }

    // N3 the ION lines, against the record, and the values. C writes no ION line when
    // all 8 values are 0 (`src/rinex.c:2614`), so then the decoded values are 0.
    assert!(
        as_record_count(nav.ion_alpha_lines) == record.count("N09")[0],
        "N3 the ION ALPHA lines"
    );
    assert!(
        as_record_count(nav.ion_beta_lines) == record.count("N09")[1],
        "N3 the ION BETA lines"
    );
    let klobuchar = log.last_klobuchar();
    premise(klobuchar.is_some(), "N3 the log has a Klobuchar event")?;
    if let Some(klobuchar) = klobuchar {
        let [a0, a1, a2, a3] = klobuchar.alpha;
        let [b0, b1, b2, b3] = klobuchar.beta;
        if nav.ion.is_empty() {
            assert!(
                klobuchar
                    .alpha
                    .iter()
                    .chain(&klobuchar.beta)
                    .all(|x| *x == 0.0),
                "N3 no ION line but a value that is not 0"
            );
        } else {
            let [p0, p1, p2, p3, p4, p5, p6, p7] = nav.ion.as_slice() else {
                panic!("N3 the number of ION values");
            };
            same_ion_value(a0, p0);
            same_ion_value(a1, p1);
            same_ion_value(a2, p2);
            same_ion_value(a3, p3);
            same_ion_value(b0, p4);
            same_ion_value(b1, p5);
            same_ion_value(b2, p6);
            same_ion_value(b3, p7);
        }
    }
    Ok(())
}

/// Factor from m to km of a position, velocity and acceleration: C writes them with `/1E3`
/// (`src/rinex.c:2972-2986`).
const M_TO_KM: f64 = 1E3;

/// Checks one value of a GLONASS record: `|x - p| <= 0.51 * 10^(E-12)` as
/// `assert_gps_record` does. It has its own text and its own `#[track_caller]` line for
/// each value that the caller names. The text holds no data.
#[track_caller]
fn same_gnav_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::NAV_DIGITS),
        "G2 a value of the record"
    );
}

/// Rules G0 to G2: the GLONASS ephemerides that the SFRBX decoder gives, against the
/// 2.11 GLONASS navigation file of run 1 and against the record. The k-th GLONASS event
/// of the log pairs with the k-th record of the file: both make a record at each new
/// ephemeris, from a fresh state, in log order, and version 2.11 writes the GLONASS
/// records to a file of their own (`src/convrnx.c:1100-1141`).
///
/// G0 guards the time: C decodes an SFRBX frame before the first RAWX with `raw->time`
/// set to `str->tstart` (conversion pass, `src/convrnx.c:1357`, `:1402`, `:322`; time of
/// the first message with time in the scan pass, `:298-300`), the oracle with the time of
/// the first epoch; they differ with `-ts` or with a NAV-SOL, NAV-TIME or TRK message
/// first. The day of a GLONASS record comes from that time (`src/rcvraw.c:961`). So no
/// GLONASS event may come from such a frame.
#[test]
#[ignore = "local data"]
fn local_glonass_records() {
    run_sets(&common::local_testdata_dir(), check_glonass_records);
}

/// The check of `local_glonass_records` on one data set.
fn check_glonass_records(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let gnav_file = set.file(&rinex2_gnav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "G0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let gnav = convbin::read_gnav_211(&gnav_file);
    let events = log.glonass_ephemerides();

    // G0 premise: the log has an epoch, and no GLONASS event comes from a frame before it.
    premise(!log.epochs.is_empty(), "G0 the log has no epoch")?;
    let early_glonass = log
        .nav
        .iter()
        .take(log.nav_before_first_epoch)
        .any(|event| matches!(event, NavEvent::GlonassEphemeris(_)));
    premise(!early_glonass, "G0 a GLONASS event before the first epoch")?;

    // G1 the number of records and of lines left, against the record and the log. The
    // set must have records, so the loop below cannot pass on an empty set. The number
    // of records and the lines left check the parser and the file against the record
    // script, which takes both counts from the same body lines
    // (`testdata-local/reference/data-sets.txt`, N07: lines divided by 4 and lines modulo 4);
    // the number of ephemeris events is the check of the decoder.
    premise(record.count("N07")[0] > 0, "G1 the file has no records")?;
    assert!(
        as_record_count(gnav.records.len()) == record.count("N07")[0],
        "G1 the number of records"
    );
    assert!(
        gnav.records.len() == events.len(),
        "G1 the number of ephemeris events"
    );
    assert!(
        as_record_count(gnav.lines_left) == record.count("N07")[1],
        "G1 the lines left"
    );

    for (eph, rec) in events.iter().zip(&gnav.records) {
        // G2 the slot and the time of ephemeris (UTC in the file, `src/rinex.c:2953-2958`).
        assert!(eph.satellite.prn() == rec.prn, "G2 the slot of the record");
        let toe = Time::from_calendar(CalendarFields::from_raw(rec.toc));
        assert!(toe.is_ok(), "G2 the toe of the record is not a time");
        let toe_utc = eph.toe.gps_to_utc();
        let toe_difference = toe_utc - toe.unwrap_or(toe_utc);
        assert!(
            toe_difference.abs() <= convbin::print_bound(convbin::TOC_DECIMALS),
            "G2 the toe"
        );

        // G2 the 15 values in the order of template (g), `src/rinex.c:2967-2987`.
        let [
            minus_taun,
            gamn,
            tof,
            pos_x,
            vel_x,
            acc_x,
            health,
            pos_y,
            vel_y,
            acc_y,
            channel,
            pos_z,
            vel_z,
            acc_z,
            age,
        ] = rec.values.as_slice()
        else {
            panic!("G2 the record has 15 values");
        };
        same_gnav_value(-eph.taun, minus_taun);
        same_gnav_value(eph.gamn, gamn);
        same_gnav_value(convbin::gnav_tof_value(eph.tof), tof);
        same_gnav_value(eph.position.as_array()[0] / M_TO_KM, pos_x);
        same_gnav_value(eph.velocity[0] / M_TO_KM, vel_x);
        same_gnav_value(eph.acceleration[0] / M_TO_KM, acc_x);
        same_gnav_value(f64::from(glonass_file_svh(eph.svh, RINEX_VERSION)), health);
        same_gnav_value(eph.position.as_array()[1] / M_TO_KM, pos_y);
        same_gnav_value(eph.velocity[1] / M_TO_KM, vel_y);
        same_gnav_value(eph.acceleration[1] / M_TO_KM, acc_y);
        same_gnav_value(f64::from(eph.channel), channel);
        same_gnav_value(eph.position.as_array()[2] / M_TO_KM, pos_z);
        same_gnav_value(eph.velocity[2] / M_TO_KM, vel_z);
        same_gnav_value(eph.acceleration[2] / M_TO_KM, acc_z);
        same_gnav_value(f64::from(eph.age), age);
    }
    Ok(())
}

/// Checks one value of a Galileo record: `|x - p| <= 0.51 * 10^(E-12)` as
/// `assert_gps_record` does. It has its own text and its own `#[track_caller]` line for
/// each value that the caller names. The text holds no data.
#[track_caller]
fn same_galileo_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::NAV_DIGITS),
        "E2 a value of the record"
    );
}

/// Rules E0 to E2: the Galileo ephemerides that the SFRBX decoder gives, against the `E`
/// records of the 3.04 navigation file of run 2 and against the record. The k-th Galileo
/// event of the log pairs with the k-th `E` record of the file: both make a record at each
/// new ephemeris, in log order, and the 3.04 file holds all systems in one file
/// (`src/convrnx.c:1100-1171`).
///
/// E0 are the premises of the pairing. E0B and E0C: C decodes Galileo pages from the F/NAV
/// frames (`sigId` 3) and from UBX-TRK-SFRBX, and the library does not, so the log must hold
/// none of them. E1B to E1D check the parser and the file against the record script (both
/// count the same body lines); only E1E (the events equal the parsed `E` records) and E2 check
/// the decoder. E2 the satellite, the time of clock and the 29 values of template
/// (h) (`src/rinex.c:2815-2893`).
#[test]
#[ignore = "local data"]
fn local_galileo_records() {
    run_sets(&common::local_testdata_dir(), check_galileo_records);
}

/// The check of `local_galileo_records` on one data set.
fn check_galileo_records(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&rinex3_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "E0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let log = convbin::decode_ubx_log(&log_bytes);
    let premises = convbin::sfrbx_premises(&log_bytes);
    let nav = convbin::read_nav_304(&nav_file);
    let events = log.galileo_ephemerides();

    // E0 premises.
    premise(!log.epochs.is_empty(), "E0A the log has no epoch")?;
    premise(premises.fnav_pages == 0, "E0B the log has an F/NAV page")?;
    premise(
        premises.trk_sfrbx_frames == 0,
        "E0C the log has a TRK-SFRBX frame",
    )?;

    // E1B to E1D check the parser and the file against the record script (both count the
    // same body lines); E1E and E2 check the decoder.
    premise(record.count("N08")[2] > 0, "E1A the file has no E record")?;
    assert!(
        as_record_count(nav.galileo.len()) == record.count("N08")[2],
        "E1B the number of E records"
    );
    for (index, letter) in convbin::NAV_304_LETTERS.iter().enumerate() {
        if *letter == 'E' {
            continue;
        }
        let parsed = nav.letters.iter().filter(|found| *found == letter).count();
        assert!(
            as_record_count(parsed) == record.count("N08")[index],
            "E1C the number of records of another letter"
        );
    }
    assert!(
        as_record_count(nav.letters.len()) == record.count("N16")[2],
        "E1D the number of records of the file"
    );
    assert!(
        nav.galileo.len() == events.len(),
        "E1E the number of ephemeris events"
    );

    for (eph, rec) in events.iter().zip(&nav.galileo) {
        // E2 the satellite and the time of clock (GPS time in the file).
        assert!(eph.satellite.prn() == rec.prn, "E2 the PRN of the record");
        let toc = Time::from_calendar(CalendarFields::from_raw(rec.toc));
        assert!(toc.is_ok(), "E2 the toc of the record is not a time");
        let toc_difference = eph.toc - toc.unwrap_or(eph.toc);
        assert!(
            toc_difference.abs() <= convbin::print_bound(convbin::NAV_304_SECOND_DECIMALS),
            "E2 the toc"
        );

        // E2 the 29 values in the order of template (h).
        let [
            f0,
            f1,
            f2,
            iode,
            crs,
            deln,
            m0,
            cuc,
            e,
            cus,
            sqrt_a,
            toes,
            cic,
            omg0,
            cis,
            i0,
            crc,
            omg,
            omgd,
            idot,
            code,
            week,
            spare_1,
            sisa,
            svh,
            bgd_e5a,
            bgd_e5b,
            ttr,
            spare_2,
        ] = rec.values.as_slice()
        else {
            panic!("E2 the record has 29 values");
        };
        let GroupDelay::Galileo { e1_e5a, e1_e5b } = eph.group_delay else {
            panic!("E2 the group delay is a Galileo one");
        };
        same_galileo_value(eph.f0, f0);
        same_galileo_value(eph.f1, f1);
        same_galileo_value(eph.f2, f2);
        same_galileo_value(f64::from(eph.iode), iode);
        same_galileo_value(eph.crs, crs);
        same_galileo_value(eph.deln, deln);
        same_galileo_value(eph.m0, m0);
        same_galileo_value(eph.cuc, cuc);
        same_galileo_value(eph.e, e);
        same_galileo_value(eph.cus, cus);
        same_galileo_value(eph.a.sqrt(), sqrt_a);
        same_galileo_value(eph.toes, toes);
        same_galileo_value(eph.cic, cic);
        same_galileo_value(eph.omg0, omg0);
        same_galileo_value(eph.cis, cis);
        same_galileo_value(eph.i0, i0);
        same_galileo_value(eph.crc, crc);
        same_galileo_value(eph.omg, omg);
        same_galileo_value(eph.omgd, omgd);
        same_galileo_value(eph.idot, idot);
        same_galileo_value(f64::from(eph.code), code);
        same_galileo_value(f64::from(eph.week), week);
        same_galileo_value(0.0, spare_1);
        same_galileo_value(convbin::sisa_value(eph.sva), sisa);
        same_galileo_value(f64::from(eph.svh), svh);
        same_galileo_value(e1_e5a, bgd_e5a);
        same_galileo_value(e1_e5b, bgd_e5b);
        same_galileo_value(convbin::ttr_value(eph.ttr, eph.week), ttr);
        same_galileo_value(0.0, spare_2);
    }
    Ok(())
}

/// The half of a week in seconds: the BDT time of week of the transmission time `ttr` is
/// checked against `toes` within this distance (premise B0D; C `src/rcvraw.c:615-616`,
/// `803-804`, KB1 of `rtklib2_formats::navmsg::beidou`).
const HALF_WEEK_S: f64 = 302_400.0;

/// Checks one value of a BeiDou record, as `same_galileo_value` does, with its own text.
#[track_caller]
fn same_beidou_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::NAV_DIGITS),
        "B2 a value of the record"
    );
}

/// Rules B0 to B2: the BeiDou ephemerides that the SFRBX decoder gives, against the `C` records
/// of the 3.04 navigation file of run 2 and against the record. The k-th BeiDou event of the
/// log pairs with the k-th `C` record (`src/convrnx.c:1100-1171`).
///
/// B0A the log has an epoch. B0B the log has no TRK-SFRBX frame (C decodes BeiDou from it, the
/// library does not). B0C the log has no GEO UTC page (subframe 5, page 102: C writes it past
/// its row, KB3 of `rtklib2_formats::navmsg::beidou`). B0D every event has its transmission time
/// of week within half a week of the toe: then the week rule of the library (KB1) and the one of
/// C give the same week (true for a time of week below 604800 s: the field has 20 bits and
/// `to_gps_week` wraps a larger value). B1A the file has a `C` record. B1B the parsed `C`
/// records equal the record. B1C the events equal the parsed `C` records. B2 the PRN, the time
/// of clock and the 29 values of template (h) (`src/rinex.c:2815-2893`).
#[test]
#[ignore = "local data"]
fn local_beidou_records() {
    run_sets(&common::local_testdata_dir(), check_beidou_records);
}

/// The check of `local_beidou_records` on one data set.
fn check_beidou_records(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&rinex3_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "B0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let log = convbin::decode_ubx_log(&log_bytes);
    let premises = convbin::sfrbx_premises(&log_bytes);
    let nav = convbin::read_nav_304(&nav_file);
    let events = log.ephemerides_of(System::BeiDou);

    // B0 premises.
    premise(!log.epochs.is_empty(), "B0A the log has no epoch")?;
    premise(
        premises.trk_sfrbx_frames == 0,
        "B0B the log has a TRK-SFRBX frame",
    )?;
    premise(
        premises.beidou_geo_utc_pages == 0,
        "B0C the log has a BeiDou GEO UTC page",
    )?;
    for eph in &events {
        let (_, tow) = eph.ttr.gps_to_bdt().to_gps_week();
        premise(
            (tow - eph.toes).abs() <= HALF_WEEK_S,
            "B0D the transmission time is not within half a week of the toe",
        )?;
    }

    // B1: the file against the record, and the events against the file.
    let c_index = convbin::NAV_304_LETTERS
        .iter()
        .position(|letter| *letter == 'C');
    assert!(c_index.is_some(), "B1 the letter C is in the list");
    let c_index = c_index.unwrap_or_default();
    premise(
        record.count("N08")[c_index] > 0,
        "B1A the file has no C record",
    )?;
    assert!(
        as_record_count(nav.beidou.len()) == record.count("N08")[c_index],
        "B1B the number of C records"
    );
    assert!(
        nav.beidou.len() == events.len(),
        "B1C the number of ephemeris events"
    );

    for (eph, rec) in events.iter().zip(&nav.beidou) {
        // B2 the satellite and the time of clock (BDT in the file, `src/rinex.c:2797`).
        assert!(eph.satellite.prn() == rec.prn, "B2 the PRN of the record");
        let toc = Time::from_calendar(CalendarFields::from_raw(rec.toc));
        assert!(toc.is_ok(), "B2 the toc of the record is not a time");
        let toc_difference = eph.toc.gps_to_bdt() - toc.unwrap_or(eph.toc);
        assert!(
            toc_difference.abs() <= convbin::print_bound(convbin::NAV_304_SECOND_DECIMALS),
            "B2 the toc"
        );

        // B2 the 29 values in the order of template (h) for BeiDou.
        let [
            f0,
            f1,
            f2,
            iode,
            crs,
            deln,
            m0,
            cuc,
            e,
            cus,
            sqrt_a,
            toes,
            cic,
            omg0,
            cis,
            i0,
            crc,
            omg,
            omgd,
            idot,
            code,
            week,
            spare,
            ura,
            svh,
            tgd1,
            tgd2,
            ttr,
            iodc,
        ] = rec.values.as_slice()
        else {
            panic!("B2 the record has 29 values");
        };
        let GroupDelay::BeiDou {
            tgd1: eph_tgd1,
            tgd2: eph_tgd2,
        } = eph.group_delay
        else {
            panic!("B2 the group delay is a BeiDou one");
        };
        same_beidou_value(eph.f0, f0);
        same_beidou_value(eph.f1, f1);
        same_beidou_value(eph.f2, f2);
        same_beidou_value(f64::from(eph.iode), iode);
        same_beidou_value(eph.crs, crs);
        same_beidou_value(eph.deln, deln);
        same_beidou_value(eph.m0, m0);
        same_beidou_value(eph.cuc, cuc);
        same_beidou_value(eph.e, e);
        same_beidou_value(eph.cus, cus);
        same_beidou_value(eph.a.sqrt(), sqrt_a);
        same_beidou_value(eph.toes, toes);
        same_beidou_value(eph.cic, cic);
        same_beidou_value(eph.omg0, omg0);
        same_beidou_value(eph.cis, cis);
        same_beidou_value(eph.i0, i0);
        same_beidou_value(eph.crc, crc);
        same_beidou_value(eph.omg, omg);
        same_beidou_value(eph.omgd, omgd);
        same_beidou_value(eph.idot, idot);
        same_beidou_value(f64::from(eph.code), code);
        same_beidou_value(f64::from(eph.week), week);
        same_beidou_value(0.0, spare);
        assert!(ura_index(ura.value) == eph.sva, "B2 the URA index");
        same_beidou_value(f64::from(eph.svh), svh);
        same_beidou_value(eph_tgd1, tgd1);
        same_beidou_value(eph_tgd2, tgd2);
        same_beidou_value(convbin::bdt_ttr_value(eph.ttr, eph.week), ttr);
        same_beidou_value(f64::from(eph.iodc), iodc);
    }
    Ok(())
}

/// Rules J0 to J2: the QZSS ephemerides that the SFRBX decoder gives, against the `J` records
/// of the 3.04 navigation file of run 2 and against the record. The k-th QZSS event pairs
/// with the k-th `J` record.
///
/// J0A the log has an epoch. J0B the log has no TRK-SFRBX frame. The week of QZSS comes from the
/// receiver time here, C uses the computer clock (KQ3 of `rtklib2_formats::navmsg::gps_lnav`;
/// the premise of the week of `local_navigation`). J1B the parsed `J` records equal the record.
/// J1C the events equal the parsed `J` records; the record may hold none. J2 the PRN, the time
/// of clock and the 29 values of template (h).
#[test]
#[ignore = "local data"]
fn local_qzss_records() {
    run_sets(&common::local_testdata_dir(), check_qzss_records);
}

/// The check of `local_qzss_records` on one data set.
fn check_qzss_records(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&rinex3_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "J0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let log = convbin::decode_ubx_log(&log_bytes);
    let premises = convbin::sfrbx_premises(&log_bytes);
    let nav = convbin::read_nav_304(&nav_file);
    let events = log.ephemerides_of(System::Qzss);

    // J0 premises.
    premise(!log.epochs.is_empty(), "J0A the log has no epoch")?;
    premise(
        premises.trk_sfrbx_frames == 0,
        "J0B the log has a TRK-SFRBX frame",
    )?;

    // J1: the file against the record, and the events against the file.
    let j_index = convbin::NAV_304_LETTERS
        .iter()
        .position(|letter| *letter == 'J');
    assert!(j_index.is_some(), "J1 the letter J is in the list");
    let j_index = j_index.unwrap_or_default();
    assert!(
        as_record_count(nav.qzss.len()) == record.count("N08")[j_index],
        "J1B the number of J records"
    );
    assert!(
        nav.qzss.len() == events.len(),
        "J1C the number of ephemeris events"
    );

    for (eph, rec) in events.iter().zip(&nav.qzss) {
        // J2 the satellite and the time of clock (GPS time in the file).
        assert!(
            u16::from(rec.prn) + u16::from(convbin::QZSS_RINEX_PRN_OFFSET)
                == u16::from(eph.satellite.prn()),
            "J2 the PRN of the record"
        );
        let toc = Time::from_calendar(CalendarFields::from_raw(rec.toc));
        assert!(toc.is_ok(), "J2 the toc of the record is not a time");
        let toc_difference = eph.toc - toc.unwrap_or(eph.toc);
        assert!(
            toc_difference.abs() <= convbin::print_bound(convbin::NAV_304_SECOND_DECIMALS),
            "J2 the toc"
        );

        convbin::assert_gps_record(eph, &rec.values, convbin::qzss_fit_value(eph.fit), "J2");
    }
    Ok(())
}

/// Rules SB0 to SB2: the SBAS messages that the SFRBX decoder gives, through `SbasNav`,
/// against the `S` records of the 3.04 navigation file of run 2 and against the record.
/// New type 9 record k pairs with `S` record k of the file: C writes a record for each
/// new type 9 message, in log order (`src/convrnx.c:1229-1235`).
///
/// SB0 are the premises of the pairing: SB0A the log has an epoch; SB0B no SBAS event is
/// among the events before the first epoch (C takes `raw->time` for them,
/// `src/rcv/ublox.c:1177`; KD-UD1 of `ubx::decoder`); SB0C no TRK-SFRBX frame (C decodes
/// SBAS from it too, `src/rcv/ublox.c:1272`). SB1A and SB1B check the parser and the
/// file against the record script; SB1C the records of `SbasNav` equal the parsed `S`
/// records in number. SB2 each record (`convbin::assert_sbas_record`).
#[test]
#[ignore = "local data"]
fn local_sbas_records() {
    run_sets(&common::local_testdata_dir(), check_sbas_records);
}

/// The check of `local_sbas_records` on one data set.
fn check_sbas_records(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&rinex3_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "SB0 the log can be read");
    let log_bytes = log_bytes.unwrap_or_default();
    let log = convbin::decode_ubx_log(&log_bytes);
    let premises = convbin::sfrbx_premises(&log_bytes);
    let nav = convbin::read_nav_304(&nav_file);

    // SB0 premises.
    premise(!log.epochs.is_empty(), "SB0A the log has no epoch")?;
    let early = &log.nav[..log.nav_before_first_epoch];
    premise(
        !early
            .iter()
            .any(|event| matches!(event, NavEvent::SbasMessage(_))),
        "SB0B an SBAS message comes before the first epoch",
    )?;
    premise(
        premises.trk_sfrbx_frames == 0,
        "SB0C the log has a TRK-SFRBX frame",
    )?;

    // SB1: the file against the record, and the records against the file.
    let s_index = convbin::NAV_304_LETTERS
        .iter()
        .position(|letter| *letter == 'S');
    assert!(s_index.is_some(), "SB1 the letter S is in the list");
    let s_index = s_index.unwrap_or_default();
    premise(
        record.count("N08")[s_index] > 0,
        "SB1A the file has no S record",
    )?;
    assert!(
        as_record_count(nav.sbas.len()) == record.count("N08")[s_index],
        "SB1B the number of S records"
    );
    let mut store = SbasNav::new();
    let records: Vec<SbasEphemeris> = log
        .sbas_messages()
        .into_iter()
        .filter_map(|message| store.push(message))
        .collect();
    assert!(
        records.len() == nav.sbas.len(),
        "SB1C the number of type 9 records"
    );

    for (found, text) in records.iter().zip(&nav.sbas) {
        convbin::assert_sbas_record(found, text, "SB2");
    }
    Ok(())
}

/// What differs between the runs 3, 4, 5, 7 and 8 of the local data set in the record and in the
/// files: the place of the run in the counts N01 (the 2.11 file is the first value, the 3.04
/// file the second), N11 and N12 (one value for each run, in the order of the runs), the id of
/// the count of the solutions of each Q (N13 to N15, N17, N18), and the name of the solution
/// file.
struct SppRunRecord {
    /// The place in N01 of the observation file that the run reads.
    epochs_at: usize,
    /// The place in N11 and N12.
    run_at: usize,
    /// The id of the count of the solutions of each Q.
    per_q_id: &'static str,
    /// The solution file of the run, relative to the local folder.
    pos_relative: fn(&str) -> String,
}

/// Run 3: `-sys G` on the 2.11 files.
const RUN_3: SppRunRecord = SppRunRecord {
    epochs_at: 0,
    run_at: 0,
    per_q_id: "N13",
    pos_relative: spp_gps_pos_relative,
};

/// Run 4: `-sys G,R,E` on the 3.04 files.
const RUN_4: SppRunRecord = SppRunRecord {
    epochs_at: 1,
    run_at: 1,
    per_q_id: "N14",
    pos_relative: spp_gre_pos_relative,
};

/// Run 5: `-sys G,R,E,J,C` on the 3.04 files.
const RUN_5: SppRunRecord = SppRunRecord {
    epochs_at: 1,
    run_at: 2,
    per_q_id: "N15",
    pos_relative: spp_all_pos_relative,
};

/// The counts of a run from the record: N01 (epochs of the file), N11 (solutions), N12
/// (epochs without a solution) and the count of the solutions of each Q (N13 to N15, N17 or N18);
/// each id has the length of its entry in `DATA_SET_COUNTS`.
fn spp_counts(record: &LocalRecord, run: &SppRunRecord) -> SppCounts {
    let per_q = record.count(run.per_q_id);
    assert!(
        per_q.len() == Q_VALUES,
        "S3 the count of the solutions of each Q does not have 7 values"
    );
    let mut counts_per_q = [0; Q_VALUES];
    counts_per_q.copy_from_slice(per_q);
    SppCounts {
        epochs: record.count("N01")[run.epochs_at],
        solutions: record.count("N11")[run.run_at],
        without_solution: record.count("N12")[run.run_at],
        per_q: counts_per_q,
    }
}

/// The solution lines of the `.pos` file of a run: the one parser of `tests/common/mod.rs`.
/// A read error and a missing file have a line of their own.
fn local_pos_lines(set: &LocalSet, run: &SppRunRecord) -> Vec<PosLine> {
    let file = set.file(&(run.pos_relative)(set.name()));
    let text = std::fs::read_to_string(file);
    assert!(text.is_ok(), "S1 the solution file cannot be read");
    common::parse_pos_lines(&text.unwrap_or_default())
}

/// The rules S1 to S3 of `compare_spp_run`: one `panic!` line for each rule, so the
/// location of a failure names the rule. The texts hold no value.
fn check_spp_rules(
    results: &[Result<Solution, Error>],
    lines: &[PosLine],
    counts: &SppCounts,
) -> Checked {
    match convbin::compare_spp_run(results, lines, counts) {
        Ok(()) => Ok(()),
        Err(SppRule::Epochs) => panic!("S1 Epochs: the number of epochs"),
        Err(SppRule::Lines) => panic!("S1 Lines: the number of solution lines"),
        Err(SppRule::Solutions) => panic!("S1 Solutions: the number of solutions"),
        Err(SppRule::WithoutSolution) => panic!("S1 WithoutSolution: epochs without solution"),
        Err(SppRule::Empty) => premise(false, "S1 Empty: no solution"),
        Err(SppRule::Time) => panic!("S2 Time: the time of a solution"),
        Err(SppRule::Position) => panic!("S2 Position: the position of a solution"),
        Err(SppRule::Q) => panic!("S2 Q: the Q of a solution"),
        Err(SppRule::Ns) => panic!("S2 Ns: the number of satellites"),
        Err(SppRule::Deviation) => panic!("S2 Deviation: a deviation"),
        Err(SppRule::AgeRatio) => panic!("S2 AgeRatio: the age or the ratio"),
        Err(SppRule::Raim) => panic!("S2 Raim: a satellite was excluded by RAIM"),
        Err(SppRule::PerQ) => panic!("S3 PerQ: the solutions of a Q"),
    }
}

/// Runs one `Spp` over the epochs in order, with the options of run 3 of the local data set
/// (`rnx2rtkp -p 0 -sys G`, no `-k` file), which are `convbin::gps_options`. A changed default
/// fails the rule on the counts or the rule `Raim`.
fn run_gps_spp(epochs: &[ObsEpoch], nav: &Navigation) -> Vec<Result<Solution, Error>> {
    convbin::run_spp(convbin::gps_options(), epochs, nav)
}

/// Rules S0 to S3: the GPS single point positioning of `rtklib2-core` on the epochs and
/// the ephemerides that the decoders give from the log, after the rounding of the 2.11
/// files, against the `.pos` file of run 3 (`rnx2rtkp -p 0 -sys G`) and the counts of the
/// record.
///
/// S0 premises: P-S1 (the only GPS signal of index 0 is `L1C`), P-S2 (the epochs are
/// more than `DTTOL` apart), P-S3 (no two GPS records with the same `toe`), P-S4
/// (`rnx2rtkp` reads every epoch after a time mark record), and the store holds every
/// record. The pairing of the results with the lines is by order.
#[test]
#[ignore = "local data"]
fn local_spp() {
    run_sets(&common::local_testdata_dir(), check_spp);
}

/// Premise P-S4 on the C observation files of run 1 (2.11) and run 2 (3.04), from which
/// `rnx2rtkp` made the `.pos` files: it reads every epoch of both
/// (`convbin::reads_every_epoch`). The decoders and the reader of this library keep every
/// epoch, so the pairing of the results with the `.pos` lines by order, and the count
/// N11, hold only then.
fn rnx2rtkp_reads_every_epoch(set: &LocalSet) -> bool {
    let run_1 = convbin::read_obs_211(&set.file(&rinex2_obs_relative(set.name())));
    let run_2 = convbin::read_obs_304(&set.file(&rinex3_obs_relative(set.name())));
    convbin::reads_every_epoch(&run_1.epochs, &run_1.marks)
        && convbin::reads_every_epoch(&run_2.epochs, &run_2.marks)
}

/// The check of `local_spp` on one data set.
fn check_spp(set: &LocalSet) -> Checked {
    premise(
        rnx2rtkp_reads_every_epoch(set),
        "S0 P-S4 rnx2rtkp drops an epoch after a time mark record",
    )?;
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let obs_file = set.file(&rinex2_obs_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "S0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let obs = convbin::read_obs_211(&obs_file);
    let (written, _shared) = convbin::written_epochs(&log.epochs, &obs.types);

    // The epochs that `rnx2rtkp` reads.
    let mut epochs: Vec<ObsEpoch> = Vec::new();
    for written_epoch in &written {
        let epoch = convbin::spp_epoch(written_epoch, &obs.types);
        assert!(epoch.is_some(), "S0 the time of an epoch does not convert");
        if let Some(epoch) = epoch {
            epochs.push(epoch);
        }
    }
    premise(
        epochs.iter().all(convbin::gps_index0_is_l1c),
        "S0 P-S1 a GPS satellite has another signal of index 0",
    )?;
    premise(
        convbin::epochs_apart(&epochs),
        "S0 P-S2 two epochs are not more than DTTOL apart",
    )?;

    // The ephemerides and the Klobuchar values that the 2.11 file holds.
    let mut records = Vec::new();
    for eph in log.gps_ephemerides() {
        let rounded = convbin::round_ephemeris(eph);
        assert!(rounded.is_some(), "S0 an ephemeris does not round");
        if let Some(rounded) = rounded {
            records.push(rounded);
        }
    }
    premise(
        convbin::unique_gps_toe(&records),
        "S0 P-S3 two records have the same satellite and the same toe",
    )?;
    let nav = Navigation::new(records, log.last_klobuchar().map(convbin::round_klobuchar));
    assert!(
        as_record_count(nav.ephemerides().len()) == record.count("N06")[0],
        "S0 the store does not hold every record"
    );

    let results = run_gps_spp(&epochs, &nav);
    let lines = local_pos_lines(set, &RUN_3);
    check_spp_rules(&results, &lines, &spp_counts(&record, &RUN_3))?;
    Ok(())
}

/// Rule S4: the same run, but the inputs are the 2.11 files of run 1 read by the library
/// (`read_obs_file`, `read_nav_file`), with the same options, the premise P-S2 and the
/// same comparison. A failure of `local_spp` with a pass of this test points to the chain
/// from the log to the inputs; a failure of both at the same rule points to the SPP
/// engine or to the RINEX reader.
#[test]
#[ignore = "local data"]
fn local_spp_rinex() {
    run_sets(&common::local_testdata_dir(), check_spp_rinex);
}

/// The check of `local_spp_rinex` on one data set.
fn check_spp_rinex(set: &LocalSet) -> Checked {
    premise(
        rnx2rtkp_reads_every_epoch(set),
        "S4 P-S4 rnx2rtkp drops an epoch after a time mark record",
    )?;
    let record = set.record();
    let obs_file = set.file(&rinex2_obs_relative(set.name()));
    let nav_file = set.file(&rinex2_nav_relative(set.name()));
    let obs = read_obs_file(obs_file);
    let Ok(obs) = obs else {
        panic!("S4 the observation file cannot be read");
    };
    let nav = read_nav_file(nav_file);
    let Ok(nav) = nav else {
        panic!("S4 the navigation file cannot be read");
    };
    premise(
        convbin::epochs_apart(&obs.epochs),
        "S4 P-S2 two epochs are not more than DTTOL apart",
    )?;

    let results = run_gps_spp(&obs.epochs, &nav);
    let lines = local_pos_lines(set, &RUN_3);
    check_spp_rules(&results, &lines, &spp_counts(&record, &RUN_3))?;
    Ok(())
}

/// Rules H0 to H5: the observations that the RAWX decoder gives for every system, after
/// the rules that convbin applies (`convbin::written_epochs_304`), against the 3.04
/// observation file of run 2 and against the record. The counts come from the record
/// (`count`), never from this test.
///
/// A pass shows, for each system that has records in the file, that the codes, the type
/// list, the satellites, the values and the LLI digits of the decoder equal the file.
/// It shows this for BeiDou, QZSS and NavIC only as far as the log holds their records.
/// The order of the types of a list is not compared. The rules H2 to H5 are the asserts of
/// `convbin::compare_observations_304`.
#[test]
#[ignore = "local data"]
fn local_observations_304() {
    run_sets(&common::local_testdata_dir(), check_observations_304);
}

/// The check of `local_observations_304` on one data set.
fn check_observations_304(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let obs_file = set.file(&rinex3_obs_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "H0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let obs = convbin::read_obs_304(&obs_file);
    let (written, shared) = convbin::written_epochs_304(&log.epochs, &obs.types);
    let scanned = convbin::scanned_types_304(&log.epochs);

    // H0 premises. A: K2 (`src/rcv/ublox.c:443`, `src/rcv/ublox.c:532`): an epoch with `MAXOBS`
    // satellites already loses later signals. B: K1 of `rtklib2_formats::ubx::rawx`, no slot has
    // two signals. C: every body line that is not an epoch line is a record line of a system.
    premise(
        log.epochs
            .iter()
            .all(|epoch| epoch.satellites.len() < convbin::MAXOBS),
        "H0A an epoch has MAXOBS satellites or more (K2)",
    )?;
    premise(shared == 0, "H0B a slot has two signals (K1)")?;
    assert!(
        record.count("N16")[1] == record.count("N03").iter().sum::<u64>(),
        "H0C the record lines of the file are the sum of the systems"
    );

    // H1 counts. The set must have epochs, so the comparisons cannot pass on an empty set.
    premise(record.count("N01")[1] > 0, "H1A the file has epochs")?;
    assert!(
        as_record_count(obs.epochs.len()) == record.count("N01")[1],
        "H1B the number of epochs of the file"
    );
    assert!(
        as_record_count(written.len()) == record.count("N01")[1],
        "H1C the number of written epochs"
    );
    let by_system = record.count("N03");
    let in_file = counts_per_system(
        obs.epochs
            .iter()
            .flat_map(|epoch| epoch.satellites.iter().copied()),
    );
    let in_written = counts_per_system(
        written
            .iter()
            .flat_map(|epoch| epoch.satellites.iter().map(|sat| sat.satellite)),
    );
    assert!(
        in_file[..] == by_system[..],
        "H1D the satellites per system in the file"
    );
    assert!(
        in_written[..] == by_system[..],
        "H1E the satellites per system in the written epochs"
    );
    let same_type_counts = RECORD_SYSTEM_ORDER
        .iter()
        .zip(record.count("N05"))
        .all(|(system, n)| as_record_count(obs.types_of(*system).len()) == *n);
    assert!(same_type_counts, "H1F the number of types per system");

    convbin::compare_observations_304(&written, &obs, &scanned);
    Ok(())
}

/// Rules M0, S1 to S3, M4 and M5: the SPP engine with `systems`, on the 3.04 observation file of
/// run 2 and the navigation file `nav_run` (run 2, 3.04, or run 6, 3.05), against the `.pos` file
/// and the counts of `run` (4, 5, 7 or 8). The pattern is `local_spp_rinex`. `shown` lists the
/// systems that M4 needs. M5A and M5 run for the 3.05 file only. The reader sets the code
/// selection and sorts the satellites, so the engine reads the files as `rnx2rtkp` does.
fn check_spp_304(
    set: &LocalSet,
    run: &SppRunRecord,
    nav_run: &NavRun,
    systems: &[System],
    shown: &[System],
) -> Checked {
    premise(
        rnx2rtkp_reads_every_epoch(set),
        "M0A P-S4 rnx2rtkp drops an epoch after a time mark record",
    )?;
    let record = set.record();
    let obs_file = set.file(&rinex3_obs_relative(set.name()));
    let nav_file = set.file(&(nav_run.relative)(set.name()));
    let obs = read_obs_file(obs_file);
    let Ok(obs) = obs else {
        panic!("M0 the observation file cannot be read");
    };
    let nav = read_nav_file(nav_file);
    let Ok(nav) = nav else {
        panic!("M0 the navigation file cannot be read");
    };
    premise(
        convbin::epochs_apart(&obs.epochs),
        "M0A P-S2 two epochs are not more than DTTOL apart",
    )?;

    // The records of the file per system, in the order of the record (N08 or N19).
    let in_record = |system: System| {
        let place = RECORD_SYSTEM_ORDER
            .iter()
            .position(|listed| *listed == system);
        place.map_or(0, |place| record.count(nav_run.records_id)[place])
    };
    let kepler_records: u64 = RECORD_SYSTEM_ORDER
        .iter()
        .filter(|system| !matches!(system, System::Glonass | System::Sbas))
        .map(|system| in_record(*system))
        .sum();
    assert!(
        as_record_count(nav.ephemerides().len()) == kepler_records,
        "M0B the reader does not keep every record of the Kepler systems"
    );
    assert!(
        as_record_count(nav.glonass_ephemerides().len()) == in_record(System::Glonass),
        "M0C the reader does not keep every GLONASS record"
    );
    assert!(
        as_record_count(nav.sbas_ephemerides().len()) == in_record(System::Sbas),
        "M0H the reader does not keep every SBAS record"
    );
    premise(
        convbin::unique_gps_toe(nav.ephemerides()),
        "M0D P-S3 two records have the same satellite and the same toe",
    )?;
    premise(
        convbin::unique_glonass_toe(nav.glonass_ephemerides()),
        "M0E two GLONASS records have the same satellite and the same toe",
    )?;
    assert!(
        obs.epochs
            .iter()
            .all(|epoch| epoch.code_selection.is_some()),
        "M0F an epoch of the reader has no code selection"
    );
    assert!(
        nav.glonass_ephemerides()
            .iter()
            .all(|eph| eph.dtaun.is_some() == nav_run.glonass_dtaun),
        "M0G a GLONASS record has dtaun against the version of the file"
    );

    // The rules S1 to S3 of `compare_spp_run` on the results of the engine.
    let results = convbin::run_spp(convbin::options_of(systems), &obs.epochs, &nav);
    let lines = local_pos_lines(set, run);
    let counts = spp_counts(&record, run);
    check_spp_rules(&results, &lines, &counts)?;

    // M4: a system counts as shown when a solution uses one of its satellites.
    let is_shown = |system: System| {
        results
            .iter()
            .filter_map(|result| result.as_ref().ok())
            .any(|solution| {
                solution
                    .time_offsets
                    .iter()
                    .any(|offset| offset.system == system)
            })
    };
    let wants = |system: System| shown.contains(&system);
    premise(
        !wants(System::Glonass) || is_shown(System::Glonass),
        "M4A no solution uses a GLONASS satellite",
    )?;
    premise(
        !wants(System::Galileo) || is_shown(System::Galileo),
        "M4B no solution uses a Galileo satellite",
    )?;
    premise(
        !wants(System::BeiDou) || is_shown(System::BeiDou),
        "M4C no solution uses a BeiDou satellite",
    )?;

    // M5A and M5, 3.05 file only: the rules S1 to S3 must fail for an engine that drops
    // the GLONASS `dtaun`, so the data shows the `dtaun` path.
    if nav_run.glonass_dtaun {
        assert!(
            rebuilt_store(&nav, true) == nav,
            "M5A the rebuilt store is not the store of the reader"
        );
        let without = convbin::run_spp(
            convbin::options_of(systems),
            &obs.epochs,
            &rebuilt_store(&nav, false),
        );
        premise(
            convbin::compare_spp_run(&without, &lines, &counts).is_err(),
            "M5 the rules S1 to S3 pass without the GLONASS dtaun",
        )?;
    }
    Ok(())
}

/// Rules M0, S1 to S3 and M4 for run 4 (`rnx2rtkp -p 0 -sys G,R,E` on the 3.04 files): the shown
/// systems are GLONASS and Galileo. Source of the run: `testdata-local/reference/data-sets.txt`;
/// the digit rule is the number rule of `convbin/mod.rs`.
#[test]
#[ignore = "local data"]
fn local_spp_304_gre() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_spp_304(
            set,
            &RUN_4,
            &NAV_RUN_2,
            &convbin::RUN_4_SYSTEMS,
            &[System::Glonass, System::Galileo],
        )
    });
}

/// Rules M0, S1 to S3 and M4 for run 5 (`rnx2rtkp -p 0 -sys G,R,E,J,C` on the 3.04
/// files): the shown systems are GLONASS, Galileo and BeiDou.
#[test]
#[ignore = "local data"]
fn local_spp_304_all() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_spp_304(
            set,
            &RUN_5,
            &NAV_RUN_2,
            &convbin::RUN_5_SYSTEMS,
            &[System::Glonass, System::Galileo, System::BeiDou],
        )
    });
}

/// The bridge premises B0 to B3: what the live path uses (the decoder data of the log) and what
/// the 3.04 files hold agree where the session and `rnx2rtkp` could differ. B1: the live code
/// choice equals the code selection of the 3.04 reader on every epoch (KC3 of
/// `tests/convbin/mod.rs`). B2: the GLONASS health of the log survives the file (KC2 of
/// `tests/convbin/mod.rs`). B3: the log has records of GLONASS, Galileo and BeiDou.
#[test]
#[ignore = "local data"]
fn local_live_inputs_304() {
    run_sets(&common::local_testdata_dir(), check_live_inputs_304);
}

/// The check of `local_live_inputs_304` on one data set.
fn check_live_inputs_304(set: &LocalSet) -> Checked {
    let log_file = set.file(&ubx_log_relative(set.name()));
    let obs_file = set.file(&rinex3_obs_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "B0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let obs = read_obs_file(obs_file);
    let Ok(obs) = obs else {
        panic!("B0 the observation file cannot be read");
    };

    let Some(first) = obs.epochs.first() else {
        return premise(false, "B0A the reader gives no epoch");
    };
    let Some(selection) = first.code_selection else {
        panic!("B0A the first epoch has no code selection");
    };
    premise(
        obs.epochs
            .iter()
            .all(|epoch| epoch.code_selection == Some(selection)),
        "B0B an epoch has another code selection",
    )?;
    premise(!log.epochs.is_empty(), "B0E the decoder gives no epoch")?;
    premise(
        log.epochs
            .iter()
            .all(|epoch| convbin::same_code_choice(epoch, &selection, &convbin::RUN_5_SYSTEMS)),
        "B1 the live code choice differs from the selection of the reader",
    )?;
    premise(
        convbin::glonass_health_kept(&log.glonass_ephemerides()),
        "B2 a GLONASS record has the extended health bit that the file loses",
    )?;
    premise(
        !log.glonass_ephemerides().is_empty(),
        "B3A the log has no GLONASS record",
    )?;
    premise(
        !log.ephemerides_of(System::Galileo).is_empty(),
        "B3B the log has no Galileo record",
    )?;
    premise(
        !log.ephemerides_of(System::BeiDou).is_empty(),
        "B3C the log has no BeiDou record",
    )?;
    Ok(())
}

/// What differs between the navigation files that the tests read (runs 2 and 6 of the local
/// data set): the file, the id of the count of its records per system, and whether the
/// GLONASS records of the file have `dtaun`.
struct NavRun {
    /// The navigation file, relative to the local folder.
    relative: fn(&str) -> String,
    /// The id of the count of the records per system (N08 or N19).
    records_id: &'static str,
    /// Whether the file has line 5 of the GLONASS record and so `dtaun`: version 3.05 and
    /// later (`src/rinex.c:1352`, `:2989`).
    glonass_dtaun: bool,
}

/// Run 2: the 3.04 navigation file, no `dtaun`.
const NAV_RUN_2: NavRun = NavRun {
    relative: rinex3_nav_relative,
    records_id: "N08",
    glonass_dtaun: false,
};

/// Run 6: the 3.05 navigation file, with `dtaun`.
const NAV_RUN_6: NavRun = NavRun {
    relative: local_record::rinex305_nav_relative,
    records_id: "N19",
    glonass_dtaun: true,
};

/// Run 7: `-sys G,R,E` on the 3.04 observation file and the 3.05 navigation file (the
/// places in N11 and N12 follow the order of the runs 3, 4, 5, 7, 8).
const RUN_7: SppRunRecord = SppRunRecord {
    epochs_at: 1,
    run_at: 3,
    per_q_id: "N17",
    pos_relative: local_record::spp_gre_305nav_pos_relative,
};

/// Run 8: `-sys G,R,E,J,C` on the 3.04 observation file and the 3.05 navigation file.
const RUN_8: SppRunRecord = SppRunRecord {
    epochs_at: 1,
    run_at: 4,
    per_q_id: "N18",
    pos_relative: local_record::spp_all_305nav_pos_relative,
};

/// A copy of the store of the reader, made with `Navigation::new`, `insert_glonass` and
/// `insert_sbas`; with `keep_dtaun` false every GLONASS record has `dtaun` `None`, as in a
/// file below 3.05 (C then takes 0 as the group delay, `src/pntpos.c:86`).
fn rebuilt_store(nav: &Navigation, keep_dtaun: bool) -> Navigation {
    let mut rebuilt = Navigation::new(nav.ephemerides().to_vec(), nav.klobuchar().copied());
    for record in nav.glonass_ephemerides() {
        let mut record = record.clone();
        if !keep_dtaun {
            record.dtaun = None;
        }
        rebuilt.insert_glonass(record);
    }
    for record in nav.sbas_ephemerides() {
        rebuilt.insert_sbas(record.clone());
    }
    rebuilt
}

/// Rules M0, S1 to S3, M4 and M5 for run 7 (`rnx2rtkp -p 0 -sys G,R,E` on the 3.04 observation
/// file and the 3.05 navigation file of run 6): the shown systems are GLONASS and Galileo. The
/// run differs from run 4 only in the GLONASS `dtaun` and health
/// (`testdata-local/reference/data-sets.txt`, "Runs 6 to 8").
#[test]
#[ignore = "local data"]
fn local_spp_305nav_gre() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_spp_304(
            set,
            &RUN_7,
            &NAV_RUN_6,
            &convbin::RUN_4_SYSTEMS,
            &[System::Glonass, System::Galileo],
        )
    });
}

/// Rules M0, S1 to S3, M4 and M5 for run 8 (`rnx2rtkp -p 0 -sys G,R,E,J,C` on the 3.04
/// observation file and the 3.05 navigation file): the shown systems are GLONASS, Galileo
/// and BeiDou.
#[test]
#[ignore = "local data"]
fn local_spp_305nav_all() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_spp_304(
            set,
            &RUN_8,
            &NAV_RUN_6,
            &convbin::RUN_5_SYSTEMS,
            &[System::Glonass, System::Galileo, System::BeiDou],
        )
    });
}

/// Rules GF0 to GF4B: the GLONASS events of the log against the GLONASS records of the 3.05
/// navigation file of run 6, read by `read_nav_file`. Each event pairs with the record of
/// the same satellite and the same whole seconds of `toe` (GF1A to GF1E: the file has one
/// record for each event, `src/convrnx.c:1132-1136`; the decoder `toe` is a multiple of
/// 900 s in UTC, `src/rcvraw.c:967-969`, then `utc2gpst` at `:970`). Then `dtaun` equals the
/// value that C reads back from its own print (GF2B, exact), the health is the one that the
/// 3.05 writer keeps (GF3A, `glonass_file_svh`) and the decoder sets no bit above 3 (GF3B),
/// and `sva` and `flags` are equal (GF4A, GF4B; `src/rinex.c:2991-2993`, `:1353`, `:1355`).
#[test]
#[ignore = "local data"]
fn local_glonass_305() {
    run_sets(&common::local_testdata_dir(), check_glonass_305);
}

/// The check of `local_glonass_305` on one data set.
fn check_glonass_305(set: &LocalSet) -> Checked {
    let record = set.record();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let nav_file = set.file(&local_record::rinex305_nav_relative(set.name()));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "GF0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    let nav = read_nav_file(nav_file);
    let Ok(nav) = nav else {
        panic!("GF0 the navigation file cannot be read");
    };
    assert!(
        record.count("N19") == record.count("N08"),
        "GF0A the 3.05 file has other record counts than the 3.04 file"
    );

    let events = log.glonass_ephemerides();
    premise(!events.is_empty(), "GF1 the log has no GLONASS event")?;
    let place = RECORD_SYSTEM_ORDER
        .iter()
        .position(|listed| *listed == System::Glonass);
    let in_file = place.map_or(0, |place| record.count("N19")[place]);
    assert!(
        as_record_count(events.len()) == in_file,
        "GF1A the number of GLONASS events is not the number of R records of the file"
    );
    assert!(
        nav.glonass_ephemerides().len() == events.len(),
        "GF1B the reader does not keep every GLONASS record"
    );
    let owned: Vec<GlonassEphemeris> = events.iter().map(|eph| (*eph).clone()).collect();
    premise(
        convbin::unique_glonass_toe(&owned),
        "GF1C two GLONASS events have the same satellite and the same toe",
    )?;
    premise(
        convbin::unique_glonass_toe(nav.glonass_ephemerides()),
        "GF1D two GLONASS records of the file have the same satellite and the same toe",
    )?;

    for eph in &events {
        let found = nav
            .glonass_ephemerides()
            .iter()
            .find(|rec| rec.satellite == eph.satellite && rec.toe.secs() == eph.toe.secs());
        let Some(rec) = found else {
            panic!("GF1E a GLONASS event has no record with its satellite and toe");
        };
        let Some(dtaun) = eph.dtaun else {
            panic!("GF2A a GLONASS event has no dtaun");
        };
        assert!(
            rec.dtaun == Some(convbin::c_round_nav(dtaun, convbin::NAV_DIGITS)),
            "GF2B the dtaun of the file is not the printed dtaun of the event"
        );
        let kept = glonass_file_svh(eph.svh, convbin::RINEX_VERSION_305);
        assert!(
            rec.svh == kept,
            "GF3A the health of the file is not the health that the 3.05 writer keeps"
        );
        assert!(
            kept == eph.svh,
            "GF3B the 3.05 file loses a health bit of the event"
        );
        assert!(rec.sva == eph.sva, "GF4A the accuracy index sva");
        assert!(rec.flags == eph.flags, "GF4B the status flags");
    }
    Ok(())
}

// The site point check; the module is declared here so that no older line of this file
// moves.
mod site;

/// The options of run 8 (`rnx2rtkp -p 0 -sys G,R,E,J,C`), which are also the options of the
/// live SPP of the GUI.
fn run_all_spp(epochs: &[ObsEpoch], nav: &Navigation) -> Vec<Result<Solution, Error>> {
    convbin::run_spp(convbin::options_of(&convbin::RUN_5_SYSTEMS), epochs, nav)
}

/// Reads the site point of the data set from the local folder. Rules ST0 (the file cannot
/// be read as text) and ST0A to ST0G (one per `SiteFormat`); a missing file is reported
/// by `local_file`. No text holds a value of the file.
fn read_site_point(set: &LocalSet) -> site::SitePoint {
    let file = set.file(&site::site_point_relative(set.name()));
    let Ok(text) = std::fs::read_to_string(file) else {
        panic!("ST0 the site file cannot be read as text");
    };
    match site::parse_site_point(&text) {
        Ok(point) => point,
        Err(site::SiteFormat::Fields) => {
            panic!("ST0A Fields: a line of the site file does not have 2 fields")
        }
        Err(site::SiteFormat::UnknownKey) => {
            panic!("ST0B UnknownKey: a key of the site file is not known")
        }
        Err(site::SiteFormat::Twice) => {
            panic!("ST0C Twice: a key of the site file is there two times")
        }
        Err(site::SiteFormat::Missing) => {
            panic!("ST0D Missing: a key of the site file is missing")
        }
        Err(site::SiteFormat::Number) => {
            panic!("ST0E Number: a value of the site file is not a number")
        }
        Err(site::SiteFormat::NotFinite) => {
            panic!("ST0F NotFinite: a value of the site file is not finite")
        }
        Err(site::SiteFormat::Range) => {
            panic!("ST0G Range: a value of the site file is outside its range")
        }
    }
}

/// The SPP function of a site run: the epochs and the navigation data in, one result for
/// each epoch out.
type SppFunction = fn(&[ObsEpoch], &Navigation) -> Vec<Result<Solution, Error>>;

/// Rules ST0 to ST6: the SPP solutions of a run, on the files that the existing tests
/// compare with C, against the site point (the horizontal and the vertical distance in the
/// local frame of the site point, `site::position_error`). The one print of this file
/// writes the line of band counts (`site::site_line`) before the rules, so a failing run
/// also shows the counts. Rule ST2A: the number of solved epochs is N11 of the run in the
/// record. Rules ST2B to ST6 are `site::check_site_bands` (the constants
/// `HORIZONTAL_BOUND_M`, `VERTICAL_BOUND_M`, `MAX_ERROR_M`, `SHARE_PERCENT`). Premise P-S4
/// first.
fn check_site(
    set: &LocalSet,
    name: &str,
    run: &SppRunRecord,
    obs_relative: fn(&str) -> String,
    nav_relative: fn(&str) -> String,
    spp: SppFunction,
) -> Checked {
    premise(
        rnx2rtkp_reads_every_epoch(set),
        "ST1 P-S4 rnx2rtkp drops an epoch after a time mark record",
    )?;
    let record = set.record();
    let point = read_site_point(set);
    let obs_file = set.file(&obs_relative(set.name()));
    let nav_file = set.file(&nav_relative(set.name()));
    let obs = read_obs_file(obs_file);
    let Ok(obs) = obs else {
        panic!("ST1A the observation file cannot be read");
    };
    let nav = read_nav_file(nav_file);
    let Ok(nav) = nav else {
        panic!("ST1B the navigation file cannot be read");
    };

    let results = spp(&obs.epochs, &nav);
    let errors: Vec<site::PositionError> = results
        .iter()
        .filter_map(|result| result.as_ref().ok())
        .map(|solution| site::position_error(&point, solution.position.as_array()))
        .collect();
    let horizontal: Vec<f64> = errors.iter().map(|error| error.horizontal_m).collect();
    let vertical: Vec<f64> = errors.iter().map(|error| error.vertical_m).collect();
    let horizontal = site::band_counts(&horizontal);
    let vertical = site::band_counts(&vertical);
    println!(
        "{}",
        site::site_line(&format!("{}:{name}", set.name()), &horizontal, &vertical)
    );

    assert!(
        as_record_count(errors.len()) == record.count("N11")[run.run_at],
        "ST2A the number of solved epochs is not N11 of the run"
    );
    match site::check_site_bands(&horizontal, &vertical) {
        Ok(()) => Ok(()),
        Err(site::SiteRule::Empty) => premise(false, "ST2B Empty: no solved epoch"),
        Err(site::SiteRule::Counts) => panic!("ST2C Counts: the two axes count other epochs"),
        Err(site::SiteRule::Horizontal95) => {
            panic!("ST3 Horizontal95: too few solved epochs within the horizontal bound")
        }
        Err(site::SiteRule::Vertical95) => {
            panic!("ST4 Vertical95: too few solved epochs within the vertical bound")
        }
        Err(site::SiteRule::HorizontalMax) => {
            panic!("ST5 HorizontalMax: a solved epoch is above the largest horizontal error")
        }
        Err(site::SiteRule::VerticalMax) => {
            panic!("ST6 VerticalMax: a solved epoch is above the largest vertical error")
        }
    }
}

/// Rules ST0 to ST6 for the GPS run (run 3: the 2.11 files of run 1, `-sys G`, as
/// `local_spp_rinex`). It measures the distance of each solved epoch from the site point
/// (horizontal and vertical, in the local frame of the site point) against a truth from
/// outside: a map point and a terrain height. It finds only gross errors and gives no
/// accuracy figure. The bounds are the constants of `site/mod.rs`.
#[test]
#[ignore = "local data"]
fn local_site_gps() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_site(
            set,
            "gps",
            &RUN_3,
            rinex2_obs_relative,
            rinex2_nav_relative,
            run_gps_spp,
        )
    });
}

/// Rules ST0 to ST6 for the run of five systems (run 8: the 3.04 observation file and the
/// 3.05 navigation file of run 6, `-sys G,R,E,J,C`, the options of the GUI, as
/// `local_spp_305nav_all`). It measures the distance of each solved epoch from the site
/// point against a truth from outside: a map point and a terrain height. It finds only
/// gross errors and gives no accuracy figure. The bounds are the constants of
/// `site/mod.rs`.
#[test]
#[ignore = "local data"]
fn local_site_all() {
    run_sets(&common::local_testdata_dir(), |set| {
        check_site(
            set,
            "all",
            &RUN_8,
            rinex3_obs_relative,
            NAV_RUN_6.relative,
            run_all_spp,
        )
    });
}
