use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::{NavPvt, UtcDate, UtcTime};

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

/// A NAV-PVT of 2026-01-01 12:00:00 UTC (GPST second 388818 of week 2399: UTC is 18 s
/// behind), with or without a valid date.
fn pvt(itow_ms: u32, dated: bool) -> Decoded {
    let mut pvt = NavPvt::from_payload(&[0u8; 92]).unwrap();
    pvt.itow_ms = itow_ms;
    pvt.utc_date = dated.then_some(UtcDate {
        year: 2026,
        month: 1,
        day: 1,
    });
    pvt.utc_time = Some(UtcTime {
        hour: 12,
        minute: 0,
        second: 0,
        fraction_s: 0.0,
    });
    Decoded::NavPvt(Box::new(pvt))
}

/// A frame that the clock does not read for a decoded NAV message.
fn any_frame() -> Frame {
    Frame::new(0x01, 0x00, Vec::new()).unwrap()
}

#[test]
fn c1_without_a_valid_date_there_is_no_time_yet() {
    let frame = any_frame();
    let mut clock = RecordingClock::default();
    let base = Instant::now();
    for second in 0..20 {
        let tick = RecordingClock::tick(&frame, &pvt(388_798_000 + second * 1000, false));
        assert_eq!(tick, Tick::OfWeek(388_798_000 + second * 1000));
        assert_eq!(clock.on(tick), Step::Same);
        assert_eq!((clock.time(), clock.at(base)), (None, base));
    }
    let tick = RecordingClock::tick(&frame, &pvt(388_818_000, true));
    assert_eq!(tick, Tick::Position(week(388_818.0)));
    assert_eq!(clock.on(tick), Step::Same);
    assert_eq!(clock.start(), Some(week(388_818.0)));
    assert_eq!(clock.at(base), base);
}

/// A RAWX message with no measurement: `rcvTow` at 0, `week` at 8 (UBX-22008968 R01,
/// 3.17.6).
fn rawx(week: u16, tow_s: f64) -> Frame {
    let mut payload = vec![0u8; 16];
    payload[..8].copy_from_slice(&tow_s.to_le_bytes());
    payload[8..10].copy_from_slice(&week.to_le_bytes());
    Frame::new(Rawx::CLASS, Rawx::ID, payload).unwrap()
}

/// An RXM-RAW message with no record: `iTOW` at 0, `week` at 4.
fn rxm_raw(week: u16, itow_ms: u32) -> Frame {
    let mut payload = vec![0u8; 8];
    payload[..4].copy_from_slice(&itow_ms.to_le_bytes());
    payload[4..6].copy_from_slice(&week.to_le_bytes());
    Frame::new(RxmRaw::CLASS, RxmRaw::ID, payload).unwrap()
}

#[test]
fn c1_raw_measurements_give_a_time_when_it_is_in_range() {
    for (frame, tick) in [
        (rawx(2399, 100.5), Tick::Raw(week(100.5))),
        (rxm_raw(2399, 100_500), Tick::Raw(week(100.5))),
        (rawx(0, 100.5), Tick::None),
        (rawx(2399, f64::NAN), Tick::None),
        (rawx(2399, 2e9), Tick::None),
        (rxm_raw(0, 100_500), Tick::None),
        (any_frame(), Tick::None),
    ] {
        let decoded = Decoded::from_frame(&frame);
        assert_eq!(RecordingClock::tick(&frame, &decoded), tick, "{frame:?}");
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
