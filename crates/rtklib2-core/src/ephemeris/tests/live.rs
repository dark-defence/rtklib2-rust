//! Made-up upload order and epoch tests. Full `Navigation` is the old store oracle.
//! Checks show equal selection and state bits, not independent signal accuracy.

use super::*;

// Selection windows of each system with their margins (s): RTKLIB-EX values.
const WINDOWS: [(&str, f64); 6] = [
    ("G01", 7201.0),
    ("E01", 14400.0),
    ("J01", 7201.0),
    ("C01", 21601.0),
    ("I01", 7201.0),
    ("R01", 1800.0),
];
// Fixed engineering limit stated by LiveNavigation.
const LIMIT: usize = 64;

fn kepler(satellite: Satellite, id: i32, toe: Time, ttr: Time) -> Ephemeris {
    let mut record = plain(1, id, toe, ttr);
    record.satellite = satellite;
    record.group_delay = match satellite.system() {
        System::Galileo => GroupDelay::Galileo {
            e1_e5a: f64::from(id),
            e1_e5b: -f64::from(id),
        },
        System::BeiDou => GroupDelay::BeiDou {
            tgd1: f64::from(id),
            tgd2: -f64::from(id),
        },
        _ => GroupDelay::Tgd(f64::from(id)),
    };
    record
}

fn glonass(satellite: Satellite, id: i32, toe: Time, tof: Time) -> GlonassEphemeris {
    let mut record = glonass_plain(satellite.prn(), id, toe, tof);
    record.svh = id as u32;
    record.channel = id % 7;
    record.dtaun = Some(f64::from(id));
    record
}

fn upload(
    live: &mut LiveNavigation,
    full: &mut Navigation,
    satellite: Satellite,
    id: i32,
    toe: Time,
    sent: Time,
) {
    if satellite.system() == System::Glonass {
        let record = glonass(satellite, id, toe, sent);
        live.insert_glonass(record.clone()).unwrap();
        full.insert_glonass(record);
    } else {
        let record = kepler(satellite, id, toe, sent);
        live.insert(record.clone()).unwrap();
        full.insert(record);
    }
}

fn state_bits(state: Option<SatState>) -> Option<Vec<u64>> {
    state.map(|state| {
        let mut bits = vec![
            state.transmit_time.secs() as u64,
            state.transmit_time.frac().to_bits(),
            u64::from(state.health),
        ];
        bits.extend(
            state
                .position
                .as_array()
                .iter()
                .chain(&state.velocity)
                .chain([&state.clock_bias, &state.clock_drift, &state.variance])
                .map(|value| value.to_bits()),
        );
        match state.group_delay {
            GroupDelay::Glonass { dtaun } => {
                bits.push(1);
                bits.extend(dtaun.map(f64::to_bits));
            }
            delay => {
                bits.push(0);
                bits.extend(delay.to_tgd().map(f64::to_bits));
            }
        }
        bits
    })
}

fn same_choices(live: &LiveNavigation, full: &Navigation, satellite: Satellite, time: Time) {
    let view = live.navigation();
    assert_eq!(view.select(satellite, time), full.select(satellite, time));
    assert_eq!(
        view.select_glonass(satellite, time),
        full.select_glonass(satellite, time)
    );
    assert_eq!(
        view.glonass_channel(satellite),
        full.glonass_channel(satellite)
    );
    assert_eq!(
        view.ephemerides()
            .iter()
            .find(|record| record.satellite == satellite),
        full.ephemerides()
            .iter()
            .find(|record| record.satellite == satellite)
    );
    assert_eq!(
        view.glonass_ephemerides()
            .iter()
            .find(|record| record.satellite == satellite),
        full.glonass_ephemerides()
            .iter()
            .find(|record| record.satellite == satellite)
    );
    assert_eq!(
        state_bits(view.satellite_state(satellite, time, 2.0e7)),
        state_bits(full.satellite_state(satellite, time, 2.0e7))
    );
}

#[test]
fn ordered_and_shuffled_uploads_keep_ties_and_sorted_first() {
    let base = week_time(0.0);
    for (name, _) in WINDOWS {
        let satellite = sat_of(name);
        for order in [[0, 1, 2, 3, 4], [4, 1, 3, 0, 2]] {
            let mut live = LiveNavigation::new();
            let mut full = Navigation::new(Vec::new(), None);
            let records = [
                (1, 0.0, 4.0),
                (2, 2.0, 2.0),
                (3, 0.0, 2.0),
                (2, 2.0, 1.0),
                (4, 2.0, 2.0),
            ];
            for i in order {
                let (id, toe, sent) = records[i];
                upload(&mut live, &mut full, satellite, id, base + toe, base + sent);
                for offset in [-1.0, 0.0, 1.0, 2.0, 3.0] {
                    same_choices(&live, &full, satellite, base + offset);
                }
            }
            assert_eq!(live.navigation(), &full);
            assert!(full.index.is_none());
        }
    }
}

#[test]
fn long_upload_run_matches_full_store_after_expiry() {
    let base = week_time(0.0);
    let satellites = WINDOWS.map(|(name, _)| sat_of(name));
    let mut live = LiveNavigation::new();
    let mut full = Navigation::new(Vec::new(), None);
    // Controlled uploads, 10 minutes apart; many distinct selection windows.
    const STEP: f64 = 10.0 * 60.0;
    const UPLOADS: i32 = 1 << 8;
    for id in 0..UPLOADS {
        let toe = base + f64::from(id) * STEP;
        for &satellite in satellites.iter().rev() {
            upload(&mut live, &mut full, satellite, id, toe, toe);
        }
        let time = toe + 0.5;
        live.set_epoch(time, satellites).unwrap();
        for &satellite in &satellites {
            same_choices(&live, &full, satellite, time);
            let count = if satellite.system() == System::Glonass {
                live.navigation().glonass_records(satellite).count()
            } else {
                live.navigation().kepler_records(satellite).count()
            };
            assert!(count <= LIMIT + 1);
        }
    }
    assert!(full.ephemerides().len() > live.navigation().ephemerides().len() * 2);
    assert!(full.glonass_ephemerides().len() > live.navigation().glonass_ephemerides().len() * 2);
    #[cfg(feature = "std")]
    {
        use core::hint::black_box;
        use std::time::Instant;
        let time = base + f64::from(UPLOADS - 1) * STEP + 0.5;
        let measure = |nav: &Navigation| {
            let start = Instant::now();
            for _ in 0..(1 << 10) {
                for &satellite in &satellites {
                    black_box(nav.select(black_box(satellite), black_box(time)));
                    black_box(nav.select_glonass(black_box(satellite), black_box(time)));
                }
            }
            start.elapsed()
        };
        println!(
            "live selection: full_records={} retained_records={} full_time={:?} live_time={:?}",
            full.ephemerides().len() + full.glonass_ephemerides().len(),
            live.navigation().ephemerides().len() + live.navigation().glonass_ephemerides().len(),
            measure(&full),
            measure(live.navigation())
        );
    }
}

fn after_loss(satellite: Satellite, limit: f64) -> (LiveNavigation, Navigation, Time) {
    let base = week_time(0.0);
    let mut live = LiveNavigation::new();
    let mut full = Navigation::new(Vec::new(), None);
    upload(&mut live, &mut full, satellite, 1, base - 1.0, base - 1.0);
    upload(&mut live, &mut full, satellite, 2, base, base);
    live.set_epoch(base + limit + 1.0, [satellite]).unwrap();
    assert_eq!(
        live.navigation().ephemerides().len() + live.navigation().glonass_ephemerides().len(),
        1
    );
    (live, full, base)
}

#[test]
fn rollback_guard_respects_each_window_and_galileo_strict_time() {
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        let (live, full, lost) = after_loss(satellite, limit);
        let unsafe_times = if satellite.system() == System::Galileo {
            vec![lost + 0.5, lost + limit]
        } else {
            vec![lost - limit, lost, lost + limit]
        };
        for time in unsafe_times {
            let mut copy = live.clone();
            assert_eq!(
                copy.set_epoch(time, [satellite]),
                Err(LiveNavigationError::MissingHistory { satellite })
            );
            assert_eq!(
                copy.stopped(),
                Some(LiveNavigationError::MissingHistory { satellite })
            );
        }
        let mut safe_times = vec![lost - limit - 1.0, lost + limit + 0.5];
        if satellite.system() == System::Galileo {
            safe_times.push(lost);
        }
        for time in safe_times {
            let mut copy = live.clone();
            copy.set_epoch(time, [satellite]).unwrap();
            same_choices(&copy, &full, satellite, time);
        }
        let mut unrelated = live.clone();
        unrelated.set_epoch(lost, [gps(2)]).unwrap();
        unrelated.set_epoch(lost, []).unwrap();
    }
}

#[test]
fn expiry_uses_selector_subtraction_at_fraction_rounding_edge() {
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        let base = week_time(0.0);
        let half_ulp = (f64::from_bits(limit.to_bits() + 1) - limit) / 2.0;
        let beyond = f64::from_bits(half_ulp.to_bits() + 1);
        let mut live = LiveNavigation::new();
        let mut full = Navigation::new(Vec::new(), None);
        upload(&mut live, &mut full, satellite, 1, base - 1.0, base - 1.0);
        upload(&mut live, &mut full, satellite, 2, base, base);
        let edge = Time::from_parts(base.secs() + limit as i64, half_ulp).unwrap();
        assert_eq!(base - edge, -limit);
        live.set_epoch(edge, [satellite]).unwrap();
        same_choices(&live, &full, satellite, edge);
        let outside = Time::from_parts(edge.secs(), beyond).unwrap();
        assert!(base - outside < -limit);
        live.set_epoch(outside, [satellite]).unwrap();
        let mut copy = live.clone();
        assert!(matches!(
            copy.set_epoch(edge, [satellite]),
            Err(LiveNavigationError::MissingHistory { .. })
        ));
        live.set_epoch(outside, [satellite]).unwrap();
        same_choices(&live, &full, satellite, outside);
    }
}

#[test]
fn late_expired_records_replace_first_and_track_actual_loss() {
    let base = week_time(0.0);
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        let mut live = LiveNavigation::new();
        let mut full = Navigation::new(Vec::new(), None);
        let now = base + limit + 10.0;
        upload(&mut live, &mut full, satellite, 1, base, base);
        upload(&mut live, &mut full, satellite, 2, now - 1.0, now - 1.0);
        live.set_epoch(now, [satellite]).unwrap();
        // A late class after the retained first is discarded on arrival.
        upload(&mut live, &mut full, satellite, 3, base + 1.0, base + 1.0);
        same_choices(&live, &full, satellite, now);
        let mut rollback = live.clone();
        assert!(rollback.set_epoch(base + 1.5, [satellite]).is_err());
        // A late, earlier class wins the sorted first; its duplicate replaces it too.
        upload(&mut live, &mut full, satellite, 4, base - 1.0, base - 1.0);
        upload(&mut live, &mut full, satellite, 4, base - 1.0, base - 2.0);
        same_choices(&live, &full, satellite, now);
        assert_eq!(
            live.navigation().ephemerides().len() + live.navigation().glonass_ephemerides().len(),
            2
        );
        let mut old_first = live.clone();
        assert!(old_first.set_epoch(base + 0.5, [satellite]).is_err());
    }
}

#[test]
fn duplicate_of_only_expired_first_creates_no_loss() {
    let base = week_time(0.0);
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        let mut live = LiveNavigation::new();
        let mut full = Navigation::new(Vec::new(), None);
        upload(&mut live, &mut full, satellite, 1, base, base);
        live.set_epoch(base + limit + 1.0, []).unwrap();
        upload(&mut live, &mut full, satellite, 1, base, base + 1.0);
        upload(&mut live, &mut full, satellite, 1, base, base - 1.0);
        live.set_epoch(base + 0.5, [satellite]).unwrap();
        same_choices(&live, &full, satellite, base + 0.5);
    }
}

#[test]
fn full_history_stops_before_epochs_and_on_future_uploads() {
    let base = week_time(0.0);
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        for observed in [false, true] {
            let mut live = LiveNavigation::new();
            let mut full = Navigation::new(Vec::new(), None);
            if observed {
                live.set_epoch(base, []).unwrap();
            }
            let future = base + limit * 2.0;
            for id in 0..LIMIT {
                upload(
                    &mut live,
                    &mut full,
                    satellite,
                    id as i32,
                    future,
                    future + id as f64,
                );
            }
            // An earlier representative of an active duplicate still fits at capacity.
            upload(
                &mut live,
                &mut full,
                satellite,
                (LIMIT - 1) as i32,
                future,
                base - 1.0,
            );
            same_choices(&live, &full, satellite, future + 0.5);
            if observed {
                // One expired first is allowed in addition to the 64 active records.
                upload(
                    &mut live,
                    &mut full,
                    satellite,
                    LIMIT as i32,
                    base - limit - 1.0,
                    base - 2.0,
                );
                upload(
                    &mut live,
                    &mut full,
                    satellite,
                    (LIMIT + 1) as i32,
                    base - limit - 2.0,
                    base - 3.0,
                );
                same_choices(&live, &full, satellite, future + 0.5);
                assert_eq!(
                    live.navigation().ephemerides().len()
                        + live.navigation().glonass_ephemerides().len(),
                    LIMIT + 1
                );
                assert!(live.navigation().ephemerides.capacity() <= LIMIT + 1);
                assert!(live.navigation().glonass.capacity() <= LIMIT + 1);
            }
            let before = live.navigation().clone();
            let error = LiveNavigationError::HistoryFull { satellite };
            let result = if satellite.system() == System::Glonass {
                live.insert_glonass(glonass(satellite, (LIMIT + 2) as i32, future, future))
            } else {
                live.insert(kepler(satellite, (LIMIT + 2) as i32, future, future))
            };
            assert_eq!(result, Err(error));
            assert_eq!(live.set_epoch(future, [satellite]), Err(error));
            assert_eq!(live.set_klobuchar(Klobuchar::DEFAULT), Err(error));
            assert_eq!(live.replace_sbas([]), Err(error));
            assert_eq!(live.insert(plain(2, 0, base, base)), Err(error));
            assert_eq!(
                live.insert_glonass(glonass_plain(2, 0, base, base)),
                Err(error)
            );
            assert_eq!(live.navigation(), &before);
            assert_eq!(live.stopped(), Some(error));
            let mut restarted = LiveNavigation::new();
            restarted.set_epoch(base, [satellite]).unwrap();
            assert_eq!(restarted.stopped(), None);
        }
    }
}

#[test]
fn indexes_follow_source_order_and_owned_clone_mutators() {
    let base = week_time(0.0);
    let mut live = LiveNavigation::new();
    let mut full = Navigation::new(Vec::new(), None);
    for id in 0..5 {
        for satellite in [gps(2), gps(1), glo(1)] {
            upload(
                &mut live,
                &mut full,
                satellite,
                id,
                base + f64::from(id),
                base + f64::from(id),
            );
        }
    }
    live.replace_sbas([
        sbas_plain(120, 1, base + 1.0, base),
        sbas_plain(120, 2, base - 1.0, base),
    ])
    .unwrap();
    full.replace_sbas(live.navigation().sbas_ephemerides().to_vec());
    let view = live.navigation();
    assert_eq!(view, &full);
    assert!(full.index.is_none());
    assert_eq!(view.kepler_records(gps(1)).count(), 5);
    assert!(
        view.kepler_records(gps(1))
            .all(|record| record.satellite == gps(1))
    );
    assert_eq!(view.glonass_records(glo(1)).count(), 5);
    assert_eq!(view.ephemerides.capacity(), view.ephemerides.len());
    assert_eq!(view.glonass.capacity(), view.glonass.len());
    let index = view.index.as_ref().unwrap();
    assert_eq!(index.ephemerides.capacity(), view.ephemerides.len());
    assert_eq!(index.glonass.capacity(), view.glonass.len());
    let pointer = index.ephemerides.as_ptr();
    live.set_epoch(base + 1.0, [gps(1)]).unwrap();
    live.set_epoch(base, [gps(1)]).unwrap();
    assert_eq!(
        live.navigation()
            .index
            .as_ref()
            .unwrap()
            .ephemerides
            .as_ptr(),
        pointer
    );
    let mutations: [fn(&mut Navigation); 7] = [
        |nav| nav.insert(plain(3, 0, week_time(0.0), week_time(0.0))),
        |nav| nav.insert_glonass(glonass_plain(2, 0, week_time(0.0), week_time(0.0))),
        |nav| nav.insert_sbas(sbas_plain(121, 3, week_time(0.0), week_time(0.0))),
        |nav| nav.replace_sbas(vec![sbas_plain(122, 4, week_time(0.0), week_time(0.0))]),
        |nav| {
            nav.replace_ephemerides(vec![
                plain(3, 2, week_time(2.0), week_time(0.0)),
                plain(3, 1, week_time(0.0), week_time(0.0)),
            ])
        },
        |nav| {
            nav.merge(Navigation::new(
                vec![plain(4, 0, week_time(0.0), week_time(0.0))],
                Some(Klobuchar::DEFAULT),
            ))
        },
        |nav| {
            let mut other = Navigation::new(Vec::new(), None);
            other.insert_sbas(sbas_plain(121, 0, week_time(0.0), week_time(0.0)));
            nav.merge(other);
        },
    ];
    for mutate in mutations {
        let mut got = live.navigation().clone();
        let mut want = full.clone();
        mutate(&mut got);
        mutate(&mut want);
        assert_eq!(got, want);
        assert!(got.index.is_none());
        for satellite in [
            gps(1),
            gps(3),
            gps(4),
            glo(1),
            glo(2),
            sat_of("S20"),
            sat_of("S21"),
            sat_of("S22"),
        ] {
            assert_eq!(
                state_bits(got.satellite_state(satellite, base + 1.0, 2.0e7)),
                state_bits(want.satellite_state(satellite, base + 1.0, 2.0e7))
            );
        }
        got.insert(plain(5, 0, base, base));
        want.insert(plain(5, 0, base, base));
        assert_eq!(got, want);
    }
}

#[test]
fn sbas_order_capacity_and_klobuchar_replacement_stay_bounded() {
    let base = week_time(0.0);
    let mut live = LiveNavigation::new();
    let mut input = Vec::with_capacity(1 << 10);
    input.push(sbas_plain(120, 1, base + 1.0, base));
    input.push(sbas_plain(120, 2, base - 1.0, base));
    live.replace_sbas(input).unwrap();
    assert_eq!(
        live.navigation()
            .select_sbas(sat_of("S20"), base)
            .unwrap()
            .af0,
        2.0
    );
    assert_eq!(live.navigation().sbas.capacity(), 2);
    let all: Vec<_> = (120..=158)
        .flat_map(|prn| {
            [
                sbas_plain(prn, 1, base, base),
                sbas_plain(prn, 2, base, base),
            ]
        })
        .collect();
    live.replace_sbas(all.clone()).unwrap();
    assert_eq!(live.navigation().sbas_ephemerides(), all);
    assert_eq!(live.navigation().sbas.capacity(), 78);
    let mut values = Klobuchar::DEFAULT;
    live.set_klobuchar(values).unwrap();
    values.alpha[0] = 0.0;
    live.set_klobuchar(values).unwrap();
    assert_eq!(live.navigation().klobuchar(), Some(&values));
    let before = live.navigation().clone();
    assert_eq!(
        live.replace_sbas((0..3).map(|id| sbas_plain(120, id, base, base))),
        Err(LiveNavigationError::HistoryFull {
            satellite: sat_of("S20")
        })
    );
    assert_eq!(live.navigation(), &before);
}

#[test]
fn live_rejects_bad_inputs_without_changing_ordinary_navigation() {
    let base = week_time(0.0);
    let mut fractional = plain(1, 0, base + 0.5, base);
    let ordinary = Navigation::new(vec![fractional.clone()], None);
    assert_eq!(ordinary.select(gps(1), base), Some(&fractional));
    for invalid in [
        fractional.clone(),
        {
            fractional.toe = Time::from_parts(base.secs(), 1.0).unwrap();
            fractional.clone()
        },
        {
            fractional.toe = base;
            fractional.ttr = base + f64::NAN;
            fractional.clone()
        },
        {
            fractional.ttr = base;
            fractional.a = f64::INFINITY;
            fractional.clone()
        },
        {
            fractional.a = 0.0;
            fractional.satellite = glo(1);
            fractional.clone()
        },
    ] {
        let satellite = invalid.satellite;
        let mut live = LiveNavigation::new();
        assert_eq!(
            live.insert(invalid),
            Err(LiveNavigationError::InvalidRecord { satellite })
        );
        assert!(live.navigation().ephemerides().is_empty());
    }
    let mut bad = glonass_plain(1, 0, base + 0.5, base);
    assert!(LiveNavigation::new().insert_glonass(bad.clone()).is_err());
    bad.toe = base;
    bad.satellite = gps(1);
    assert!(LiveNavigation::new().insert_glonass(bad).is_err());
    let mut bad_sbas = sbas_plain(120, 0, base, base);
    bad_sbas.tof = base + f64::NAN;
    assert!(LiveNavigation::new().replace_sbas([bad_sbas]).is_err());
    let mut live = LiveNavigation::new();
    assert_eq!(
        live.set_epoch(base + f64::INFINITY, []),
        Err(LiveNavigationError::InvalidTime)
    );
    assert_eq!(
        live.set_epoch(base, []),
        Err(LiveNavigationError::InvalidTime)
    );
    let mut values = Klobuchar::DEFAULT;
    values.beta[0] = f64::NAN;
    assert_eq!(
        LiveNavigation::new().set_klobuchar(values),
        Err(LiveNavigationError::InvalidKlobuchar)
    );
}

/// A value of QZSS that is not finite is refused as one of GPS: the store keeps the
/// old values and stops.
#[test]
fn a_qzss_value_that_is_not_finite_stops_the_store() {
    for bad in [f64::NAN, f64::INFINITY] {
        let mut live = LiveNavigation::new();
        live.set_qzss_klobuchar(Klobuchar::DEFAULT).unwrap();
        let mut values = Klobuchar::DEFAULT;
        values.alpha[3] = bad;
        let error = Err(LiveNavigationError::InvalidKlobuchar);
        assert_eq!(live.set_qzss_klobuchar(values), error);
        let kept = live.navigation().qzss_klobuchar();
        assert_eq!(kept, Some(&Klobuchar::DEFAULT));
        assert_eq!(live.navigation().klobuchar(), None);
        assert_eq!(live.set_qzss_klobuchar(Klobuchar::DEFAULT), error);
        assert_eq!(live.set_klobuchar(Klobuchar::DEFAULT), error);
    }
}

#[test]
fn satellite_identity_counts_match_documented_bound() {
    let systems = [
        System::Gps,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
        System::Navic,
    ];
    let kepler_count: usize = systems
        .iter()
        .map(|&system| {
            (u8::MIN..=u8::MAX)
                .filter(|&prn| Satellite::new(system, prn).is_ok())
                .count()
        })
        .sum();
    assert_eq!(kepler_count, 142);
    assert_eq!(
        (u8::MIN..=u8::MAX)
            .filter(|&prn| Satellite::new(System::Glonass, prn).is_ok())
            .count(),
        27
    );
    assert_eq!(
        (u8::MIN..=u8::MAX)
            .filter(|&prn| Satellite::new(System::Sbas, prn).is_ok())
            .count(),
        39
    );
}

#[test]
fn expiry_skip_uses_each_satellite_window() {
    let base = week_time(0.0);
    let mut live = LiveNavigation::new();
    let mut full = Navigation::new(Vec::new(), None);
    for (satellite, offset) in [(sat_of("C01"), 0.0), (gps(1), 1.0)] {
        upload(&mut live, &mut full, satellite, 1, base - 1.0, base - 1.0);
        upload(
            &mut live,
            &mut full,
            satellite,
            2,
            base + offset,
            base + offset,
        );
    }
    // BeiDou has the earliest nonfirst toe, but GPS expires first.
    let time = base + WINDOWS[0].1 + 2.0;
    live.set_epoch(time, [gps(1), sat_of("C01")]).unwrap();
    assert_eq!(live.navigation().kepler_records(gps(1)).count(), 1);
    assert_eq!(live.navigation().kepler_records(sat_of("C01")).count(), 2);
    same_choices(&live, &full, gps(1), time);
    same_choices(&live, &full, sat_of("C01"), time);
}

#[test]
fn extreme_epoch_seconds_keep_the_same_guard_direction() {
    let low = Time::from_parts(i64::MIN, 0.0).unwrap();
    let high = Time::from_parts(i64::MAX, 1.0).unwrap();
    let toe = Time::from_parts(0, 0.0).unwrap();
    for (name, _) in WINDOWS {
        let satellite = sat_of(name);
        let mut live = LiveNavigation::new();
        let mut full = Navigation::new(Vec::new(), None);
        upload(&mut live, &mut full, satellite, 1, toe - 1.0, low);
        upload(&mut live, &mut full, satellite, 2, toe, toe);
        live.set_epoch(high, [satellite]).unwrap();
        live.set_epoch(low, [satellite]).unwrap();
        same_choices(&live, &full, satellite, low);
        assert!(live.set_epoch(toe + 0.5, [satellite]).is_err());
    }
}

#[test]
fn earlier_active_duplicate_displaces_expired_first_at_capacity() {
    let base = week_time(0.0);
    for (name, limit) in WINDOWS {
        let satellite = sat_of(name);
        let now = base + limit + 2.0;
        let mut live = LiveNavigation::new();
        let mut full = Navigation::new(Vec::new(), None);
        live.set_epoch(now, []).unwrap();
        upload(
            &mut live,
            &mut full,
            satellite,
            LIMIT as i32,
            base,
            base - 1.0,
        );
        for id in 0..LIMIT {
            upload(
                &mut live,
                &mut full,
                satellite,
                id as i32,
                now - 1.0,
                base + id as f64,
            );
        }
        let count = |live: &LiveNavigation| {
            live.navigation().ephemerides().len() + live.navigation().glonass_ephemerides().len()
        };
        assert_eq!(count(&live), LIMIT + 1);
        // Same active key, earlier transmission: it sorts before the expired first.
        upload(
            &mut live,
            &mut full,
            satellite,
            (LIMIT - 1) as i32,
            now - 1.0,
            base - 2.0,
        );
        assert_eq!(count(&live), LIMIT);
        same_choices(&live, &full, satellite, now);
        let mut rollback = live.clone();
        assert!(rollback.set_epoch(base + 0.5, [satellite]).is_err());
        // No epoch in between: this new expired first must still fit within 65 slots.
        upload(
            &mut live,
            &mut full,
            satellite,
            (LIMIT + 1) as i32,
            base - 1.0,
            base - 3.0,
        );
        assert_eq!(count(&live), LIMIT + 1);
        assert!(live.navigation().ephemerides.capacity() <= LIMIT + 1);
        assert!(live.navigation().glonass.capacity() <= LIMIT + 1);
        same_choices(&live, &full, satellite, now);
        assert!(live.set_epoch(base + 0.5, [satellite]).is_err());
    }
}
