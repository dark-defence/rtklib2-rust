use super::*;

/// The time of this second of the GPS week 2399.
fn week(tow_s: f64) -> Time {
    Time::from_gps_week(2399, tow_s).unwrap()
}

/// The clock after these ticks, all of one stretch.
fn after(ticks: &[Tick]) -> RecordingClock {
    let mut clock = RecordingClock::default();
    for &tick in ticks {
        assert_eq!(clock.on(tick), Step::Same, "{tick:?}");
    }
    clock
}

// Week 2400 begins 604800 s after week 2399.
#[test]
fn c1_a_time_of_week_after_saturday_night_is_in_the_next_week() {
    let clock = after(&[Tick::Position(week(604_799.0)), Tick::OfWeek(0)]);
    let next = Time::from_gps_week(2400, 0.0).unwrap();
    assert_eq!(clock.time(), Some(next));
    let base = Instant::now();
    assert_eq!(clock.at(base), base + Duration::from_secs(1));
}

#[test]
fn c1_a_small_step_back_keeps_the_time() {
    for back in [
        [Tick::Raw(week(100.003)), Tick::OfWeek(100_000)],
        [Tick::Raw(week(100.003)), Tick::Position(week(100.0))],
        [Tick::Position(week(100.003)), Tick::OfWeek(99_103)],
    ] {
        let clock = after(&back);
        assert_eq!(clock.time(), Some(week(100.003)), "{back:?}");
    }
    let clock = after(&[Tick::Position(week(100.0)), Tick::Raw(week(100.003))]);
    assert_eq!(clock.time(), Some(week(100.003)));
}

#[test]
fn c1_a_jump_begins_a_new_stretch_and_keeps_the_old_one() {
    for (tick, step) in [
        (Tick::OfWeek(998_900), Step::NewStretch),
        (Tick::Position(week(998.9)), Step::NewStretch),
        (Tick::Position(week(1000.0 + 23.0 * 3600.0)), Step::Same),
        (
            Tick::Position(week(1000.0 + 25.0 * 3600.0)),
            Step::NewStretch,
        ),
        (Tick::Raw(week(1000.0 + 25.0 * 3600.0)), Step::NewStretch),
    ] {
        let mut clock = after(&[Tick::Position(week(1000.0))]);
        assert_eq!(clock.on(tick), step, "{tick:?}");
        if step == Step::NewStretch {
            assert_eq!(clock.time(), Some(week(1000.0)), "{tick:?}");
            assert_eq!(clock.start(), Some(week(1000.0)), "{tick:?}");
            assert_eq!(clock.epochs(), [week(1000.0)], "{tick:?}");
        }
    }
}

#[test]
fn c4_the_epochs_are_those_of_nav_pvt_and_without_one_those_of_the_raw_data() {
    let raw_only = after(&[
        Tick::Raw(week(1.0)),
        Tick::Raw(week(1.0)),
        Tick::OfWeek(1500),
        Tick::Raw(week(2.0)),
    ]);
    assert_eq!(raw_only.epochs(), [week(1.0), week(2.0)]);
    let both = after(&[
        Tick::Raw(week(1.003)),
        Tick::Position(week(1.0)),
        Tick::Position(week(1.0)),
        Tick::Raw(week(2.003)),
        Tick::Position(week(2.0)),
        Tick::Raw(week(3.003)),
    ]);
    assert_eq!(both.epochs(), [week(1.0), week(2.0)]);
}
