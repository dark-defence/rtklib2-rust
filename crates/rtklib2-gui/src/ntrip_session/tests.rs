use rtklib2_formats::nmea::gga;
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::{
    CarrierSolution, FixType, NavDop, NavPvt, Position, UtcDate, UtcTime,
};

use super::*;
use crate::live_spp::tests::{live, pvt};
use crate::message::Latest;

/// A NAV-PVT of 2026-10-27, a Tuesday, with a position. The UTC time is 12:00:00 less a
/// quarter of a second, so GPST is 18 s more: 12:00:17.75, which is 216,017.75 s of its
/// week.
fn noon_pvt() -> NavPvt {
    let mut pvt = pvt(216_017_750, true, None);
    pvt.utc_date = Some(UtcDate {
        year: 2026,
        month: 10,
        day: 27,
    });
    pvt.utc_time = Some(UtcTime {
        hour: 12,
        minute: 0,
        second: 0,
        fraction_s: -0.25,
    });
    pvt.fix_type = FixType::Fix3D;
    pvt.carrier_solution = CarrierSolution::Fixed;
    pvt.num_sv = 12;
    pvt.position = Some(Position {
        lon_deg: -120.25,
        lat_deg: 35.5,
        height_m: 560.5,
        hmsl_m: 514.0,
    });
    pvt
}

/// Live data of this NAV-PVT and of a NAV-DOP with HDOP 0.8, both arrived at `at`.
fn with_dop(pvt: NavPvt, at: Instant) -> LiveData {
    // UBX-22008968 R01, 3.15.3: a NAV-DOP payload has 18 bytes.
    let mut dop = NavDop::from_payload(&[0u8; 18]).expect("18 zero bytes decode");
    dop.hdop = 0.8;
    let mut data = live(pvt, at);
    data.dop = Some(Latest { value: dop, at });
    data
}

// The sentence and its check sum are worked by hand (NMEA 0183: the XOR of the
// characters between `$` and `*`). The height above the geoid is 514.000 m and the
// separation 560.5 - 514.0.
#[test]
fn the_sentence_takes_the_time_of_the_epoch_and_the_place_of_the_antenna() {
    let at = Instant::now();
    let fix = gga_fix(&with_dop(noon_pvt(), at), at).expect("a fix");
    assert_eq!(
        gga(&fix),
        "$GPGGA,115959.75,3530.0000000,N,12015.0000000,W,4,12,0.8,514.000,M,46.500,M,0.0,0000*59\r\n"
    );
}

// Quality of NMEA 0183: 4 fixed, 5 float, 2 differential, 1 single.
#[test]
fn the_quality_is_that_of_the_solution() {
    let at = Instant::now();
    for (carrier, diff, quality) in [
        (CarrierSolution::Fixed, true, 4),
        (CarrierSolution::Float, true, 5),
        (CarrierSolution::None, true, 2),
        (CarrierSolution::None, false, 1),
    ] {
        let mut pvt = noon_pvt();
        pvt.carrier_solution = carrier;
        pvt.diff_soln = diff;
        let fix = gga_fix(&live(pvt, at), at).expect("a fix");
        assert_eq!(fix.quality, quality, "{carrier:?} {diff}");
    }
}

#[test]
fn no_sentence_without_position_time_or_a_fix_of_the_antenna() {
    let at = Instant::now();
    let changes: [fn(&mut NavPvt); 5] = [
        |pvt| pvt.position = None,
        |pvt| pvt.utc_time = None,
        |pvt| pvt.utc_date = None,
        |pvt| pvt.gnss_fix_ok = false,
        |pvt| pvt.fix_type = FixType::TimeOnly,
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut pvt = noon_pvt();
        change(&mut pvt);
        assert_eq!(gga_fix(&live(pvt, at), at), None, "{i}");
    }
    assert_eq!(gga_fix(&LiveData::default(), at), None);
}

// A NAV-DOP older than 3 s is not used.
#[test]
fn a_stale_dop_gives_no_hdop() {
    let at = Instant::now();
    let data = with_dop(noon_pvt(), at);
    let late = at + Duration::from_millis(3_001);
    assert_eq!(gga_fix(&data, late).expect("a fix").hdop, None);
}

#[test]
fn the_timer_sends_each_ten_seconds_while_the_fix_is_fresh() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let fix = gga_fix(&live(noon_pvt(), start), start).expect("a fix");
    let mut timer = GgaTimer::default();
    timer.set_on(true);
    assert!(timer.take_due(at(0)).is_none(), "no fix yet");
    timer.set_fix(fix.clone(), at(0));
    assert_eq!(timer.take_due(at(0)), Some(&fix), "at once with a fix");
    timer.set_fix(fix.clone(), at(9_000));
    assert!(timer.take_due(at(9_900)).is_none());
    assert!(timer.take_due(at(10_000)).is_some());
    // The fix of 9 s is more than 3 s old at 20 s.
    assert!(timer.take_due(at(20_000)).is_none());
    timer.set_fix(fix.clone(), at(25_000));
    assert!(timer.take_due(at(25_000)).is_some(), "at once again");
    // A fix that is exactly 3 s old still goes.
    timer.set_fix(fix.clone(), at(32_000));
    assert!(timer.take_due(at(35_000)).is_some());
    timer.set_fix(fix.clone(), at(46_000));
    timer.set_on(false);
    assert!(timer.take_due(at(46_000)).is_none());
    timer.set_on(true);
    timer.set_fix(fix, at(47_000));
    assert!(timer.take_due(at(50_001)).is_none(), "older than 3 s");
}
