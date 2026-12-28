use super::*;

/// Explicit raw transfer keeps bits, including invalid dates and special values.
#[test]
fn calendar_fields_raw_bits_and_getters() {
    let bits = [
        0x8000_0000_0000_0000,
        0x7ff8_1234_5678_9abc,
        0xfff0_0000_0000_0000,
        0x7ff0_0000_0000_0000,
        (-0.25_f64).to_bits(),
        60.0_f64.to_bits(),
    ];
    let raw = CalendarFields::from_raw(bits.map(f64::from_bits));
    assert_eq!(raw.as_array().map(f64::to_bits), bits);
    assert_eq!(raw.into_array().map(f64::to_bits), bits);
    assert_eq!(
        [
            raw.year(),
            raw.month(),
            raw.day(),
            raw.hour(),
            raw.minute(),
            raw.second(),
        ]
        .map(f64::to_bits),
        bits
    );
    assert_eq!(
        core::mem::size_of::<CalendarFields>(),
        core::mem::size_of::<[f64; 6]>()
    );
    assert_eq!(
        core::mem::align_of::<CalendarFields>(),
        core::mem::align_of::<[f64; 6]>()
    );
}

/// Time of a valid calendar date and time.
fn cal(ep: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(ep)).unwrap()
}

/// Checked API bounds, with month ends worked out from Gregorian calendar rules.
#[test]
fn calendar_fields_checked_dates_and_clocks() {
    for (year, month, day) in [
        (1970, 1, 1),
        (2099, 12, 31),
        (2000, 2, 29),
        (2001, 2, 28),
        (2001, 4, 30),
        (2001, 1, 31),
    ] {
        for (hour, minute, second) in [(0, 0, -0.0), (23, 59, 60.0_f64.next_down())] {
            let fields = CalendarFields::try_new(year, month, day, hour, minute, second).unwrap();
            assert_eq!(
                fields.into_array().map(f64::to_bits),
                [
                    f64::from(year),
                    f64::from(month),
                    f64::from(day),
                    f64::from(hour),
                    f64::from(minute),
                    second,
                ]
                .map(f64::to_bits)
            );
        }
    }
    for (year, month, day, hour, minute, second) in [
        (1969, 1, 1, 0, 0, 0.0),
        (2100, 2, 28, 0, 0, 0.0),
        (i32::MIN, 1, 1, 0, 0, 0.0),
        (i32::MAX, 1, 1, 0, 0, 0.0),
        (2000, 0, 1, 0, 0, 0.0),
        (2000, 13, 1, 0, 0, 0.0),
        (2000, u8::MAX, 1, 0, 0, 0.0),
        (2000, 1, 0, 0, 0, 0.0),
        (2000, 2, 30, 0, 0, 0.0),
        (2001, 2, 29, 0, 0, 0.0),
        (2001, 4, 31, 0, 0, 0.0),
        (2001, 1, 32, 0, 0, 0.0),
        (2000, 1, u8::MAX, 0, 0, 0.0),
        (2000, 1, 1, 24, 0, 0.0),
        (2000, 1, 1, u8::MAX, 0, 0.0),
        (2000, 1, 1, 0, 60, 0.0),
        (2000, 1, 1, 0, u8::MAX, 0.0),
        (2000, 1, 1, 0, 0, -0.25),
        (2000, 1, 1, 0, 0, 0.0_f64.next_down()),
        (2000, 1, 1, 0, 0, 60.0),
        (2000, 1, 1, 0, 0, f64::NAN),
        (2000, 1, 1, 0, 0, f64::INFINITY),
        (2000, 1, 1, 0, 0, f64::NEG_INFINITY),
    ] {
        assert_eq!(
            CalendarFields::try_new(year, month, day, hour, minute, second),
            Err(Error::InvalidTime)
        );
    }
}

/// Array fields must be integral and in bounds before casts; accepted bits stay exact.
#[test]
fn calendar_fields_checked_array() {
    let zero = [2000.0, 2.0, 29.0, -0.0, -0.0, -0.0];
    assert_eq!(
        CalendarFields::try_from(zero)
            .unwrap()
            .into_array()
            .map(f64::to_bits),
        zero.map(f64::to_bits)
    );
    let first = [1970.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let last = [2099.0, 12.0, 31.0, 23.0, 59.0, 60.0_f64.next_down()];
    for valid in [first, last] {
        assert_eq!(CalendarFields::try_from(valid).unwrap().into_array(), valid);
    }
    for index in 0..6 {
        for value in [
            first[index] - 1.0,
            first[index].next_down(),
            if index < 5 { last[index] + 1.0 } else { 60.0 },
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            -f64::MAX,
        ] {
            let mut fields = first;
            fields[index] = value;
            assert_eq!(CalendarFields::try_from(fields), Err(Error::InvalidTime));
        }
        if index < 5 {
            let mut fields = first;
            fields[index] += 0.5;
            assert_eq!(CalendarFields::try_from(fields), Err(Error::InvalidTime));
        }
    }
    let invalid_date = [2001.0, 2.0, 29.0, 0.0, 0.0, 0.0];
    assert_eq!(
        CalendarFields::try_from(invalid_date),
        Err(Error::InvalidTime)
    );
    assert_eq!(
        CalendarFields::from_raw(invalid_date).into_array(),
        invalid_date
    );
}

// Source of the expected values of the `utest` tests: RTKLIB-EX unit test `t_time.c`.
// Every other test names its own source, or the rule of this crate that it checks.

/// `utest3` of `t_time.c`.
#[test]
fn utest3_calendar_round_trip() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-14;
    // First case
    let ep = cal([1980.0, 1.0, 6.0, 0.0, 0.0, 0.0])
        .to_calendar()
        .into_array();
    assert_eq!(ep, [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]);
    // Second case, tolerance 1E-14
    let ep = cal([2004.0, 2.0, 28.0, 2.0, 0.0, 59.999999])
        .to_calendar()
        .into_array();
    assert_eq!(ep[..5], [2004.0, 2.0, 28.0, 2.0, 0.0]);
    assert!(near(ep[5], 59.999999));
    // Third case
    let ep = cal([2004.0, 2.0, 29.0, 2.0, 0.0, 30.0])
        .to_calendar()
        .into_array();
    assert_eq!(ep, [2004.0, 2.0, 29.0, 2.0, 0.0, 30.0]);
    // Fourth case
    let ep = cal([2004.0, 12.0, 31.0, 23.0, 59.0, 59.999999])
        .to_calendar()
        .into_array();
    assert_eq!(ep[..5], [2004.0, 12.0, 31.0, 23.0, 59.0]);
    assert!(near(ep[5], 59.999999));
    // Fifth case
    let ep = cal([2037.0, 10.0, 1.0, 0.0, 0.0, 0.0])
        .to_calendar()
        .into_array();
    assert_eq!(ep, [2037.0, 10.0, 1.0, 0.0, 0.0, 0.0]);
    // Sixth case
    let ep = cal([2049.0, 2.0, 3.0, 4.0, 5.0, 6.0])
        .to_calendar()
        .into_array();
    assert_eq!(ep, [2049.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    // Seventh case
    let ep = cal([2099.0, 12.0, 31.0, 23.0, 59.0, 59.999999])
        .to_calendar()
        .into_array();
    assert_eq!(ep[..5], [2099.0, 12.0, 31.0, 23.0, 59.0]);
    assert!(near(ep[5], 59.999999));
}

/// `utest3` of `t_time.c`: loop over every day of 1970..=2099.
#[test]
fn utest3_every_day() {
    let mut mday = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    for year in 1970..=2099 {
        mday[1] = if year % 4 == 0 { 29 } else { 28 };
        for month in 1..=12 {
            for day in 1..=mday[month - 1] {
                if year == 1970 && month == 1 && day == 1 {
                    continue;
                }
                let ep0 = [year as f64, month as f64, day as f64, 0.0, 0.0, 0.0];
                assert_eq!(cal(ep0).to_calendar().into_array(), ep0);
                assert_eq!(CalendarFields::try_from(ep0).unwrap().into_array(), ep0);
            }
        }
    }
}

/// `utest4` of `t_time.c`, explicit values.
#[test]
fn utest4_gps_week_to_calendar() {
    let t = Time::from_gps_week(0, 0.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]
    );
    let t = Time::from_gps_week(1400, 86400.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2006.0, 11.0, 6.0, 0.0, 0.0, 0.0]
    );
    let t = Time::from_gps_week(1400, 86400.0 * 7.0 - 1.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2006.0, 11.0, 11.0, 23.0, 59.0, 59.0]
    );
    let t = Time::from_gps_week(1400, 86400.0 * 7.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2006.0, 11.0, 12.0, 0.0, 0.0, 0.0]
    );
    let t = Time::from_gps_week(1401, 0.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2006.0, 11.0, 12.0, 0.0, 0.0, 0.0]
    );
    let t = Time::from_gps_week(4000, 0.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2056.0, 9.0, 3.0, 0.0, 0.0, 0.0]
    );
    let t = Time::from_gps_week(6260, 345600.0).unwrap();
    assert_eq!(
        t.to_calendar().into_array(),
        [2099.0, 12.0, 31.0, 0.0, 0.0, 0.0]
    );
}

/// `utest4` of `t_time.c`: loop, weeks 1000..=6260, step 3600 s.
#[test]
fn utest4_gps_week_round_trip() {
    for w in 1000..=6260 {
        let mut tow = 0.0;
        while tow < 86400.0 * 7.0 {
            let t = Time::from_gps_week(w, tow).unwrap();
            assert_eq!(t.to_gps_week(), (w, tow));
            tow += 3600.0;
        }
    }
}

/// `utest5` of `t_time.c`.
#[test]
fn utest5_add() {
    let ep0 = [2003.0, 12.0, 31.0, 23.0, 59.0, 59.0];
    let ep1 = [2004.0, 1.0, 1.0, 0.0, 0.0, 1.0];
    let ep2 = [2004.0, 2.0, 28.0, 0.0, 0.0, 0.0];
    let ep3 = [2004.0, 2.0, 29.0, 0.0, 0.0, 0.0];
    assert_eq!(
        (cal(ep0) + 3.0).to_calendar().into_array(),
        [2004.0, 1.0, 1.0, 0.0, 0.0, 2.0]
    );
    assert_eq!(
        (cal(ep1) + -3.0).to_calendar().into_array(),
        [2003.0, 12.0, 31.0, 23.0, 59.0, 58.0]
    );
    assert_eq!(
        (cal(ep2) + 86400.0).to_calendar().into_array(),
        [2004.0, 2.0, 29.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        (cal(ep2) + 86400.0 * 2.0).to_calendar().into_array(),
        [2004.0, 3.0, 1.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        (cal(ep3) + 86400.0 * 2.0).to_calendar().into_array(),
        [2004.0, 3.0, 2.0, 0.0, 0.0, 0.0]
    );
    // Sub<f64> is the same as adding the negative value.
    assert_eq!(cal(ep1) - 3.0, cal(ep1) + -3.0);
    assert_eq!(
        (cal(ep1) - 3.0).to_calendar().into_array(),
        [2003.0, 12.0, 31.0, 23.0, 59.0, 58.0]
    );
}

/// `utest6` of `t_time.c`.
#[test]
fn utest6_diff() {
    let ep0 = [2003.0, 12.0, 31.0, 23.0, 59.0, 59.0];
    let ep1 = [2004.0, 1.0, 1.0, 0.0, 0.0, 1.0];
    let ep2 = [2004.0, 2.0, 28.0, 0.0, 0.0, 0.0];
    let ep3 = [2004.0, 2.0, 29.0, 0.0, 0.0, 0.0];
    let ep4 = [2004.0, 3.0, 1.0, 0.0, 0.0, 0.0];
    assert_eq!(cal(ep1) - cal(ep0), 2.0);
    assert_eq!(cal(ep0) - cal(ep1), -2.0);
    assert_eq!(cal(ep3) - cal(ep2), 86400.0);
    assert_eq!(cal(ep4) - cal(ep2), 86400.0 * 2.0);
    assert_eq!(cal(ep3) - cal(ep4), -86400.0);
}

/// `utest9` of `t_time.c`.
#[test]
fn utest9_format() {
    // The upstream test has 59.1234567890123456. This literal is the same f64 with 17
    // significant digits, because clippy rejects the longer text.
    let ep0 = [1970.0, 12.0, 31.0, 23.0, 59.0, 59.123_456_789_012_344];
    let ep1 = [2004.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let ep2 = [2006.0, 2.0, 28.0, 23.0, 59.0, 59.9999995];
    assert_eq!(cal(ep0).format(0), "1970/12/31 23:59:59");
    // The upstream test uses n = -1, clamped to 0. The argument is usize here, so this
    // case is covered by decimals 0.
    assert_eq!(cal(ep0).format(10), "1970/12/31 23:59:59.1234567890");
    assert_eq!(cal(ep1).format(0), "2004/01/01 00:00:00");
    // n = 16 is clamped to 12.
    assert_eq!(cal(ep1).format(16), "2004/01/01 00:00:00.000000000000");
    assert_eq!(cal(ep2).format(0), "2006/03/01 00:00:00");
    assert_eq!(cal(ep2).format(6), "2006/03/01 00:00:00.000000");
    assert_eq!(cal(ep2).format(7), "2006/02/28 23:59:59.9999995");
}

/// Known difference K18 of the module documentation of `rtklib2_core::time`: RTKLIB-EX
/// returns time 0 for these inputs; here they are an error. Expected values follow the
/// rule of rtklib2.
#[test]
fn calendar_out_of_range_is_error() {
    let bad =
        |y: f64, m: f64| Time::from_calendar(CalendarFields::from_raw([y, m, 1.0, 0.0, 0.0, 0.0]));
    assert_eq!(bad(1969.0, 1.0), Err(Error::InvalidTime));
    assert_eq!(bad(2100.0, 1.0), Err(Error::InvalidTime));
    assert_eq!(bad(2000.0, 0.0), Err(Error::InvalidTime));
    assert_eq!(bad(2000.0, 13.0), Err(Error::InvalidTime));
    assert!(bad(1970.0, 1.0).is_ok());
    assert!(bad(2099.0, 12.0).is_ok());
    assert_eq!(bad(f64::NAN, 1.0), Err(Error::InvalidTime));
    assert_eq!(
        Time::from_calendar(CalendarFields::from_raw([
            2000.0,
            1.0,
            1.0,
            0.0,
            0.0,
            f64::INFINITY
        ])),
        Err(Error::InvalidTime)
    );
}

/// Known difference K18 of the module documentation of `rtklib2_core::time`: a field
/// that does not fit `i32` gives an error, not a clamped time (RTKLIB-EX casts every
/// field to a 32-bit integer). Expected values follow the rule of rtklib2.
#[test]
fn calendar_field_beyond_int_is_error() {
    let two31 = 2_147_483_648.0;
    let with = |i: usize, v: f64| {
        let mut ep = [2000.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        ep[i] = v;
        Time::from_calendar(CalendarFields::from_raw(ep))
    };
    for i in 2..6 {
        assert_eq!(with(i, two31), Err(Error::InvalidTime), "field {i}");
        assert_eq!(with(i, -two31 - 1.0), Err(Error::InvalidTime), "field {i}");
        assert_eq!(with(i, 1e18), Err(Error::InvalidTime), "field {i}");
        assert_eq!(with(i, -9.2e18), Err(Error::InvalidTime), "field {i}");
        // The limits of `i32` are valid inputs.
        assert!(with(i, two31 - 1.0).is_ok(), "field {i}");
        assert!(with(i, -two31).is_ok(), "field {i}");
    }
    // Seconds near the limits of i64 and the whole part beyond i32.
    assert_eq!(with(5, 9.2e18), Err(Error::InvalidTime));
    assert_eq!(with(5, 9.223372036854775e18), Err(Error::InvalidTime));
    assert_eq!(with(5, 1e300), Err(Error::InvalidTime));
    // A year or a month beyond `i32` is outside the valid range as well.
    assert_eq!(with(0, two31), Err(Error::InvalidTime));
    assert_eq!(with(1, -two31 - 1.0), Err(Error::InvalidTime));
}

/// Raw rules of the calendar conversion of RTKLIB-EX, worked out by hand.
/// First five fields truncate; seconds floor; day and clock overflow normalize.
#[test]
fn calendar_raw_truncation_and_normalization() {
    let cases = [
        (
            [2000.9, 2.9, 28.9, 23.9, 59.9, 59.25],
            [2000.0, 2.0, 28.0, 23.0, 59.0, 59.25],
        ),
        (
            [2001.0, 2.0, 29.0, 0.0, 0.0, -0.25],
            [2001.0, 2.0, 28.0, 23.0, 59.0, 59.75],
        ),
        (
            [2000.0, 2.0, 30.0, 0.0, 0.0, 0.0],
            [2000.0, 3.0, 1.0, 0.0, 0.0, 0.0],
        ),
        (
            [2000.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            [1999.0, 12.0, 31.0, 0.0, 0.0, 0.0],
        ),
        (
            [2000.0, 1.0, 1.0, 24.0, 0.0, 0.0],
            [2000.0, 1.0, 2.0, 0.0, 0.0, 0.0],
        ),
        (
            [2000.0, 1.0, 1.0, 0.0, 60.0, 0.0],
            [2000.0, 1.0, 1.0, 1.0, 0.0, 0.0],
        ),
        (
            [2000.0, 1.0, 1.0, 0.0, 0.0, 60.0],
            [2000.0, 1.0, 1.0, 0.0, 1.0, 0.0],
        ),
        (
            [2000.0, 1.0, 1.0, -1.9, -1.9, -0.25],
            [1999.0, 12.0, 31.0, 22.0, 58.0, 59.75],
        ),
    ];
    for (raw, expected) in cases {
        assert_eq!(cal(raw).to_calendar().into_array(), expected);
    }
    for index in 0..6 {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut raw = [2000.0, 1.0, 1.0, 0.0, 0.0, 0.0];
            raw[index] = value;
            assert_eq!(
                Time::from_calendar(CalendarFields::from_raw(raw)),
                Err(Error::InvalidTime)
            );
        }
    }
}

/// Unchecked output includes K4 dates (known difference K4 of the documentation of
/// `Time::to_calendar`), second 60 and NaN; the conversion never validates.
#[test]
fn calendar_output_can_fail_checked_construction() {
    let epoch = Time::from_parts(0, 0.0).unwrap();
    let before = (epoch - 1.0).to_calendar();
    assert_eq!(before.into_array(), [1969.0, 12.0, 31.0, 23.0, 59.0, 59.0]);
    assert_eq!(
        CalendarFields::try_from(before.into_array()),
        Err(Error::InvalidTime)
    );
    let later = (cal([2099.0, 12.0, 31.0, 23.0, 59.0, 59.0]) + 1.0).to_calendar();
    assert_eq!(later.into_array(), [2100.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        CalendarFields::try_from(later.into_array()),
        Err(Error::InvalidTime)
    );
    let sixty = Time::from_parts(59, 1.0).unwrap().to_calendar();
    assert_eq!(sixty.second(), 60.0);
    assert_eq!(
        CalendarFields::try_from(sixty.into_array()),
        Err(Error::InvalidTime)
    );
    assert!((epoch + f64::NAN).to_calendar().second().is_nan());
}

/// Known difference K18 of the module documentation of `rtklib2_core::time`: RTKLIB-EX
/// sets the seconds to 0 for |tow| > 1E9; here it is an error. Expected values follow
/// the rule of rtklib2.
#[test]
fn gps_week_tow_out_of_range_is_error() {
    assert_eq!(Time::from_gps_week(0, 2e9), Err(Error::InvalidTime));
    assert_eq!(Time::from_gps_week(0, -2e9), Err(Error::InvalidTime));
    assert_eq!(Time::from_gps_week(0, f64::NAN), Err(Error::InvalidTime));
    assert!(Time::from_gps_week(0, 1e9).is_ok());
}

/// The start of GPS time is 1980-01-06.
/// Source: RTKLIB-EX source, read.
#[test]
fn gps_epoch_constant() {
    assert_eq!(
        GPS_EPOCH_SECS,
        cal([1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]).secs()
    );
}

/// Adding a time and then taking the difference.
/// Source: RTKLIB-EX source, read.
#[test]
fn add_half_second_then_diff() {
    let t = cal([2004.0, 2.0, 28.0, 2.0, 0.0, 59.25]);
    assert_eq!(t + 0.5 - t, 0.5);
}

/// The addition normalizes the fraction (`floor` of the sum): a negative fraction
/// borrows a second. Source: the addition rule of RTKLIB-EX (source, read).
#[test]
fn add_keeps_fraction_in_range() {
    let t = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 0.0]) + -0.25;
    assert_eq!(
        t.to_calendar().into_array(),
        [1999.0, 12.0, 31.0, 23.0, 59.0, 59.75]
    );
    assert_eq!(t.frac(), 0.75);
}

/// Two times in the same second: the fraction decides. Expected values: made-up
/// times, 0.5 s is before 0.75 s.
#[test]
fn ordering_within_one_second() {
    let a = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 0.5]);
    let b = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 0.75]);
    assert!(a < b);
    assert!(b > a);
    assert!(a == a);
    assert!(a != b);
    assert!(a <= a);
    assert!(b >= a);
}

/// A fraction of `1.0` against a tiny fraction of the next second: the sign of the
/// difference is not symmetric here (`a - b` is `-1e-17`, `b - a` is `0.0`), the
/// comparison is. Expected values: the true value `secs + frac` for the compares;
/// for the differences the rule of the time difference of RTKLIB-EX (source, read):
/// `(-1.0 + 1.0) - 1e-17` and `(1.0 + 1e-17) - 1.0` in `f64`.
#[test]
fn compare_is_symmetric_next_to_a_whole_second() {
    let a = Time::from_parts(1_700_000_000, 1.0).unwrap();
    let b = Time::from_parts(1_700_000_001, 1e-17).unwrap();
    assert!(a != b);
    assert!(b != a);
    assert!(a < b);
    assert!(b > a);
    assert_eq!(a.partial_cmp(&b), Some(Ordering::Less));
    assert_eq!(b.partial_cmp(&a), Some(Ordering::Greater));
    // The difference keeps the result of RTKLIB-EX, also where its sign differs.
    assert_eq!(a - b, -1e-17);
    assert_eq!(b - a, 0.0);
}

/// A fraction of `1.0` compares equal to the next whole second with fraction 0, and
/// the comparison keeps the stored fields. The addition gives such a fraction:
/// `0.0 + -1e-17` has the floor -1, and `-1e-17 + 1.0` rounds to `1.0`. Expected
/// values: the true value `secs + frac`; source of the addition rule: the RTKLIB-EX
/// source (read).
#[test]
fn compare_carries_a_fraction_of_one() {
    let one = Time::from_parts(7, 1.0).unwrap();
    let next = Time::from_parts(8, 0.0).unwrap();
    assert_eq!(
        [one == next, next == one, one <= next, one >= next],
        [true; 4]
    );
    assert_eq!(one.partial_cmp(&next), Some(Ordering::Equal));
    assert_eq!((one.secs(), one.frac().to_bits()), (7, 1.0_f64.to_bits()));
    let added = Time::from_parts(8, 0.0).unwrap() + -1e-17;
    assert_eq!((added.secs(), added.frac()), (7, 1.0));
    assert!(added == next);
    // The carry goes beyond the largest whole second.
    let top = Time::from_parts(i64::MAX, 1.0).unwrap();
    let below = Time::from_parts(i64::MAX, 0.5).unwrap();
    assert_eq!([top > below, below < top], [true; 2]);
}

/// A NaN fraction (the addition of a value that is not finite) is
/// unordered against every time, also against itself, as the NaN difference was.
/// Source: RTKLIB-EX source, read.
#[test]
fn compare_nan_fraction_is_unordered() {
    let t = Time::from_parts(7, 0.5).unwrap();
    let nan = t + f64::NAN;
    assert!(nan.frac().is_nan());
    for other in [t, nan, Time::from_parts(8, 0.0).unwrap()] {
        assert_eq!(nan.partial_cmp(&other), None);
        assert_eq!(other.partial_cmp(&nan), None);
        assert_eq!(
            [
                nan == other,
                other == nan,
                nan < other,
                nan > other,
                nan <= other,
                nan >= other
            ],
            [false; 6]
        );
    }
}

/// Made-up times (whole seconds, fraction) with their place in the true order: a
/// time with fraction `1.0` has the place of the next second with fraction 0, and
/// `-0.0` the place of `0.0`. Expected values: the true value `secs + frac` of each
/// pair, worked out by hand.
const ORDERED: [(i64, f64, u32); 20] = [
    (i64::MIN, 0.0, 0),
    (i64::MIN, 1e-17, 1),
    (0, 0.0, 2),
    (0, -0.0, 2),
    (0, 5e-324, 3),
    (0, 1e-17, 4),
    (0, 0.5, 5),
    (0, 1.0 - f64::EPSILON / 2.0, 6),
    (0, 1.0, 7),
    (1, 0.0, 7),
    (1, 1e-17, 8),
    (1, 1.0, 9),
    (2, 0.0, 9),
    (1_700_000_000, 1.0, 10),
    (1_700_000_001, 0.0, 10),
    (1_700_000_001, 1e-17, 11),
    (1_700_000_001, 0.5, 12),
    (i64::MAX, 0.0, 13),
    (i64::MAX, 0.5, 14),
    (i64::MAX, 1.0, 15),
];

/// The laws of `PartialEq` and `PartialOrd` (symmetric, dual, transitive, `==`
/// and `<` agree with `partial_cmp`) and the true order of `ORDERED`, over every
/// pair and every triple. Where both fractions are below `1.0`, the sign of the
/// difference gives the same order. Source: the laws (properties) and made-up times.
#[test]
fn compare_laws_on_made_up_times() {
    let times = ORDERED.map(|(secs, frac, place)| (Time::from_parts(secs, frac).unwrap(), place));
    for &(a, pa) in &times {
        for &(b, pb) in &times {
            let ord = a.partial_cmp(&b);
            assert_eq!(ord, Some(pa.cmp(&pb)), "{a:?} {b:?}");
            assert_eq!(ord, b.partial_cmp(&a).map(Ordering::reverse), "{a:?} {b:?}");
            assert_eq!(a == b, b == a, "{a:?} {b:?}");
            assert_eq!(a == b, ord == Some(Ordering::Equal), "{a:?} {b:?}");
            assert_ne!(a != b, a == b, "{a:?} {b:?}");
            assert_eq!(a < b, ord == Some(Ordering::Less), "{a:?} {b:?}");
            assert_eq!(a > b, ord == Some(Ordering::Greater), "{a:?} {b:?}");
            assert_eq!(a <= b, ord != Some(Ordering::Greater), "{a:?} {b:?}");
            assert_eq!(a >= b, ord != Some(Ordering::Less), "{a:?} {b:?}");
            if a.frac() < 1.0 && b.frac() < 1.0 {
                assert_eq!((a - b).partial_cmp(&0.0), ord, "{a:?} {b:?}");
            }
            for &(c, _) in &times {
                if a < b && b < c {
                    assert!(a < c, "{a:?} {b:?} {c:?}");
                }
                if a == b && b == c {
                    assert!(a == c, "{a:?} {b:?} {c:?}");
                }
                if a <= b && b <= c {
                    assert!(a <= c, "{a:?} {b:?} {c:?}");
                }
            }
        }
    }
}

/// The week adjustment. Source: RTKLIB-EX source, read.
#[test]
fn adjust_week_moves_by_one_week() {
    let r = cal([2020.0, 6.0, 15.0, 12.0, 0.0, 0.0]);
    // More than half a week later: moves one week back.
    assert_eq!((r + 302401.0).adjust_week(r), r + 302401.0 - 604800.0);
    // More than half a week earlier: moves one week forward.
    assert_eq!((r - 302401.0).adjust_week(r), r - 302401.0 + 604800.0);
    // Exactly half a week, and inside the window, stay.
    assert_eq!((r + 302400.0).adjust_week(r), r + 302400.0);
    assert_eq!((r - 302400.0).adjust_week(r), r - 302400.0);
    assert_eq!((r + 10.0).adjust_week(r), r + 10.0);
}

/// The text rolls the second when the fraction rounds to 1.
/// Source: RTKLIB-EX source, read.
#[test]
fn format_rounds_up_to_next_second() {
    let t = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 0.9999]);
    assert_eq!(t.format(3), "2000/01/01 00:00:01.000");
    // Next lower fraction does not roll: 1 - 0.9994 > 0.5E-3.
    let t = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 0.9994]);
    assert_eq!(t.format(3), "2000/01/01 00:00:00.999");
    // Roll over a minute.
    let t = cal([2000.0, 1.0, 1.0, 0.0, 0.0, 59.9999]);
    assert_eq!(t.format(3), "2000/01/01 00:01:00.000");
}

/// Times at the limits of the `i64` range give no panic and no wrap. The time of week
/// of a time before the GPS origin is in `0..604800` (plus the fraction) by known
/// difference K4 of the documentation of `Time::to_gps_week`. Source: the documented
/// behaviour of this crate.
#[test]
fn extreme_times_do_not_panic() {
    let base = cal([1975.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    for dt in [
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NAN,
        -1e19,
        1e19,
        -1e300,
        1e300,
        -9.2e18,
        9.2e18,
    ] {
        for t in [base + dt, base - dt, (base + dt) + dt] {
            let (week, tow) = t.to_gps_week();
            if !t.frac().is_nan() {
                assert!((0.0..=604_801.0).contains(&tow), "tow {tow} for dt {dt}");
            }
            let _ = week;
            let _ = t.to_calendar().into_array();
            let _ = t.format(3);
            let _ = t.format(0);
            let _ = t - base;
            let _ = t.partial_cmp(&base);
        }
    }
    assert_eq!(
        Time::from_calendar(CalendarFields::from_raw([
            2000.0, 1.0, 1.0, 0.0, 0.0, 1e300
        ])),
        Err(Error::InvalidTime)
    );
    let _ = Time::from_calendar(CalendarFields::from_raw([
        2000.0, 1.0, 1.0, 1e300, -1e300, 0.0,
    ]));
}

/// Known difference K4: `to_calendar` and `to_gps_week` use floor division. RTKLIB-EX
/// divides toward zero, which is wrong before 1970 and before the GPS origin. The
/// expected values for the times before 1970 come from the POSIX definition of the
/// time: 86400 s per day, proleptic Gregorian calendar, second 0 is 1970-01-01
/// 00:00:00; the rule of RTKLIB-EX below comes from its source (read).
#[test]
fn k4_times_before_1970_and_before_gps_origin() {
    let epoch = cal([1970.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    // Rule of RTKLIB-EX, 1970 or later: the second 951868800 is 2000-03-01 00:00:00
    // (10957 days to 2000-01-01, 31 + 29 days more, times 86400).
    let t = epoch + 951_868_800.0;
    assert_eq!(t.secs(), 951_868_800);
    assert_eq!(
        t.to_calendar().into_array(),
        [2000.0, 3.0, 1.0, 0.0, 0.0, 0.0]
    );
    // Rule of RTKLIB-EX: week = sec / 604800, tow = sec - week * 604800.
    // 1980-01-13 00:00:00.5 is one week and 0.5 s after the GPS origin.
    let t = cal([1980.0, 1.0, 13.0, 0.0, 0.0, 0.5]);
    assert_eq!(t.to_gps_week(), (1, 0.5));
    // POSIX: -1 s is 1969-12-31 23:59:59.
    let t = epoch + -1.0;
    assert_eq!(t.secs(), -1);
    assert_eq!(
        t.to_calendar().into_array(),
        [1969.0, 12.0, 31.0, 23.0, 59.0, 59.0]
    );
    assert_eq!(t.format(3), "1969/12/31 23:59:59.000");
    // POSIX: -1.25 s is 1969-12-31 23:59:58.75.
    let t = epoch + -1.25;
    assert_eq!(
        t.to_calendar().into_array(),
        [1969.0, 12.0, 31.0, 23.0, 59.0, 58.75]
    );
    assert_eq!(t.format(3), "1969/12/31 23:59:58.750");
    // POSIX: 1968 is a leap year, 1968-01-01 is day -731, so 1968-02-29 is day
    // -672. Add 1 h 1 min 1 s.
    let t = epoch + (-672.0 * 86400.0 + 3661.0);
    assert_eq!(
        t.to_calendar().into_array(),
        [1968.0, 2.0, 29.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(t.format(0), "1968/02/29 01:01:01");
    // The second before the GPS origin is week -1, tow 604799.
    let origin = Time::from_gps_week(0, 0.0).unwrap();
    let t = origin + -1.0;
    assert_eq!(t.to_gps_week(), (-1, 604_799.0));
    assert_eq!(
        t.to_calendar().into_array(),
        [1980.0, 1.0, 5.0, 23.0, 59.0, 59.0]
    );
    // One week and half a second before the origin is week -2, tow 604799.5.
    let t = origin + -(604_800.0 + 0.5);
    assert_eq!(t.to_gps_week(), (-2, 604_799.5));
}

/// A fraction of exactly 1.0 rolls the second in `format` (`1.0 - frac` is 0, below
/// half a unit of the last decimal). Source: RTKLIB-EX source, read.
#[test]
fn format_fraction_one_rolls_over() {
    let t = cal([2000.0, 1.0, 1.0, 0.0, 0.0, -1e-20]);
    assert_eq!(t.frac(), 1.0);
    assert_eq!(t.secs(), 946_684_799);
    assert_eq!(t.format(3), "2000/01/01 00:00:00.000");
    assert_eq!(t.format(0), "2000/01/01 00:00:00");
    assert_eq!(t.format(12), "2000/01/01 00:00:00.000000000000");
}

/// Known difference KD-TX1 of the documentation of `Time::to_calendar_for_text`: a
/// second that prints as 60 goes to the next minute in `format`. By hand; no result of
/// RTKLIB-EX; expected values follow the rule of rtklib2. RTKLIB-EX carries only when
/// `1.0 - frac` is below half a unit of the last decimal, so it prints 60 for the first
/// four cases. Cases below the edge keep the text of RTKLIB-EX.
#[test]
fn format_carries_a_second_that_prints_as_60() {
    let s59 = cal([2026.0, 12.0, 31.0, 23.0, 59.0, 59.0]).secs();
    let at = |frac: f64| Time::from_parts(s59, frac).unwrap();
    assert_eq!(at(0.5).format(0), "2027/01/01 00:00:00");
    assert_eq!(at(0.95).format(1), "2027/01/01 00:00:00.0");
    assert_eq!(at(0.999_999_95).format(7), "2027/01/01 00:00:00.0000000");
    assert_eq!(
        at(0.999_999_999_999_5).format(12),
        "2027/01/01 00:00:00.000000000000"
    );
    assert_eq!(at(0.499_999_999_99).format(0), "2026/12/31 23:59:59");
    assert_eq!(at(0.94).format(1), "2026/12/31 23:59:59.9");
}

/// Known difference KD-TX1 of the documentation of `Time::to_calendar_for_text`: it
/// differs from `to_calendar` only when the second prints as second 60. Expected values
/// follow the rule of rtklib2. By hand; no result of RTKLIB-EX: its calendar conversion
/// gives second 60.0 for a fraction of 1.0. 13 decimals still print the largest `f64`
/// below 60 as 60; 14 do not.
#[test]
fn to_calendar_for_text_carries_only_a_second_that_prints_as_60() {
    let s59 = cal([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]).secs();
    let s30 = cal([2010.0, 12.0, 31.0, 23.0, 59.0, 30.0]).secs();
    let next = [2011.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let at = |secs: i64, frac: f64| Time::from_parts(secs, frac).unwrap();
    assert_eq!(at(s59, 1.0).to_calendar().into_array()[5], 60.0);
    assert_eq!(at(s59, 1.0).to_calendar_for_text(0).into_array(), next);
    assert_eq!(at(s59, 1.0).to_calendar_for_text(12).into_array(), next);
    assert_eq!(
        at(s59, 0.999_999_96).to_calendar_for_text(7).into_array(),
        next
    );
    assert_eq!(
        at(s59, 0.999_999_96).to_calendar_for_text(8).into_array()[5],
        59.0 + 0.999_999_96
    );
    assert_eq!(
        at(s30, 0.999_999_96).to_calendar_for_text(7).into_array()[5],
        30.0 + 0.999_999_96
    );
    let top = 60.0_f64.next_down() - 59.0;
    assert_eq!(at(s59, top).to_calendar_for_text(13).into_array(), next);
    assert_eq!(
        at(s59, top).to_calendar_for_text(14).into_array()[5],
        60.0_f64.next_down()
    );
    assert_eq!(
        at(s59, top).to_calendar_for_text(100).into_array()[5],
        60.0_f64.next_down()
    );
    let nan = cal([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]) + f64::NAN;
    assert!(nan.to_calendar_for_text(0).into_array()[5].is_nan());
}

/// The text function of RTKLIB-EX written apart from `format`: carry when
/// `1.0 - frac` is below half a unit of the last decimal, then print the fields. Rust
/// and RTKLIB-EX both print the exact value of the `f64` rounded to the decimals.
fn c_time_text(t: Time, n: usize) -> String {
    let mut scale = 1.0_f64;
    for _ in 0..n {
        scale *= 10.0;
    }
    let t = if 1.0 - t.frac() < 0.5 / scale {
        Time::from_parts(t.secs() + 1, 0.0).unwrap()
    } else {
        t
    };
    let ep = t.to_calendar().into_array();
    let width = if n == 0 { 2 } else { n + 3 };
    format!(
        "{:04.0}/{:02.0}/{:02.0} {:02.0}:{:02.0}:{:0width$.n$}",
        ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
    )
}

/// Known difference KD-TX1 of the documentation of `Time::to_calendar_for_text`:
/// `format` never prints second 60, for fractions around the edges of the rounding.
/// Expected values follow the rule of rtklib2. By hand; no result of RTKLIB-EX for the
/// carried texts. A text whose second in RTKLIB-EX is below 60 equals its text. Others
/// equal its text of the next whole second. The time of the text is at most half a unit
/// of the last decimal from the time (two `f64` roundings near 60 add 1e-14).
#[test]
fn format_sweep_never_prints_60() {
    let year_end = cal([2026.0, 12.0, 31.0, 23.0, 59.0, 59.0]).secs();
    let half_minute = cal([2026.0, 12.0, 31.0, 23.0, 59.0, 30.0]).secs();
    for n in 0..=12_usize {
        let mut scale = 1.0_f64;
        for _ in 0..n {
            scale *= 10.0;
        }
        let mut carries = 0;
        for anchor in [1.0 - 0.5 / scale, 0.5, 0.0, 1.0] {
            let mut fracs = alloc::vec::Vec::new();
            let mut low = anchor;
            fracs.push(low);
            for _ in 0..128 {
                low = low.next_down();
                fracs.push(low);
            }
            let mut up = low;
            for _ in 0..257 {
                up = up.next_up();
                fracs.push(up);
            }
            for frac in fracs {
                for secs in [year_end, half_minute] {
                    let Ok(t) = Time::from_parts(secs, frac) else {
                        continue;
                    };
                    let text = t.format(n);
                    let fields: alloc::vec::Vec<f64> = text
                        .split(['/', ' ', ':'])
                        .map(|field| field.parse().unwrap())
                        .collect();
                    assert_eq!(fields.len(), 6, "{text}");
                    assert!((1.0..=12.0).contains(&fields[1]), "{text}");
                    assert!((1.0..=31.0).contains(&fields[2]), "{text}");
                    assert!(fields[3] < 24.0 && fields[4] < 60.0, "{text}");
                    assert!(fields[5] < 60.0, "{text}");
                    let c_text = c_time_text(t, n);
                    let c_second: f64 = c_text.rsplit(':').next().unwrap().parse().unwrap();
                    if c_second < 60.0 {
                        assert_eq!(text, c_text, "n {n} secs {secs} frac {frac}");
                    } else {
                        let next = Time::from_parts(t.secs() + 1, 0.0).unwrap();
                        assert_eq!(text, c_time_text(next, n), "n {n} frac {frac}");
                        carries += 1;
                    }
                    let back = cal([
                        fields[0], fields[1], fields[2], fields[3], fields[4], fields[5],
                    ]);
                    assert!(
                        (back - t).abs() <= 0.5 / scale + 1e-14,
                        "{text} frac {frac}"
                    );
                }
            }
        }
        if [0, 1, 6, 7, 8, 12].contains(&n) {
            assert!(carries > 0, "n {n}: no carry seen");
        }
    }
}

/// A negative time of week with a fraction: the time minus the time of the same week
/// with tow 0 equals the tow, within the tolerance of `utest3` (1E-14). Source:
/// RTKLIB-EX source, read; the fraction in `0.0..=1.0` follows the documentation of
/// `Time::from_gps_week` (RTKLIB-EX keeps a negative fraction).
#[test]
fn gps_week_negative_tow_with_fraction() {
    for (week, tow) in [(1000, -0.25), (1000, -1.5), (2000, -86400.75), (0, -0.1)] {
        let t = Time::from_gps_week(week, tow).unwrap();
        let t0 = Time::from_gps_week(week, 0.0).unwrap();
        assert!(((t - t0) - tow).abs() < 1e-14, "week {week} tow {tow}");
        assert!((0.0..=1.0).contains(&t.frac()));
    }
}

/// The text of the errors. Source: the documented behaviour of this crate.
#[test]
fn error_display() {
    assert_eq!(Error::InvalidTime.to_string(), "invalid time");
}

// Source of the next tests: RTKLIB-EX source, read (the leap second table and the time
// scale conversions), and `utest7` and `utest8` of `t_time.c`.

/// The leap second table of RTKLIB-EX (values of IERS Bulletin C): (year, month, day,
/// GPST - UTC (s) from that day on, the same value of the next older row; 0 for the
/// oldest row).
const LEAP_ROWS: [(f64, f64, f64, f64, f64); 18] = [
    (2017.0, 1.0, 1.0, 18.0, 17.0),
    (2015.0, 7.0, 1.0, 17.0, 16.0),
    (2012.0, 7.0, 1.0, 16.0, 15.0),
    (2009.0, 1.0, 1.0, 15.0, 14.0),
    (2006.0, 1.0, 1.0, 14.0, 13.0),
    (1999.0, 1.0, 1.0, 13.0, 12.0),
    (1997.0, 7.0, 1.0, 12.0, 11.0),
    (1996.0, 1.0, 1.0, 11.0, 10.0),
    (1994.0, 7.0, 1.0, 10.0, 9.0),
    (1993.0, 7.0, 1.0, 9.0, 8.0),
    (1992.0, 7.0, 1.0, 8.0, 7.0),
    (1991.0, 1.0, 1.0, 7.0, 6.0),
    (1990.0, 1.0, 1.0, 6.0, 5.0),
    (1988.0, 1.0, 1.0, 5.0, 4.0),
    (1985.0, 7.0, 1.0, 4.0, 3.0),
    (1983.0, 7.0, 1.0, 3.0, 2.0),
    (1982.0, 7.0, 1.0, 2.0, 1.0),
    (1981.0, 7.0, 1.0, 1.0, 0.0),
];

/// One row of `LEAP_ROWS` at a time: at the start of the row the conversion to GPS time
/// adds the row value, one second before it adds the value of the older row. Source:
/// RTKLIB-EX source, read (the leap second table).
#[test]
fn utc_to_gps_at_every_leap_row() {
    for (y, m, d, leap, older) in LEAP_ROWS {
        let start = cal([y, m, d, 0.0, 0.0, 0.0]);
        assert_eq!((start.utc_to_gps() - start), leap, "at {y}-{m}-{d}");
        let before = start - 1.0;
        assert_eq!((before.utc_to_gps() - before), older, "before {y}-{m}-{d}");
    }
    // Before the oldest row the time does not change.
    let early = cal([1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]);
    assert_eq!(early.utc_to_gps(), early);
}

/// The same rows for the conversion to UTC: at GPST = start + leap the UTC is the
/// start; two seconds before that the older offset applies (the second before the
/// start). Source: RTKLIB-EX source, read (the leap second table above).
#[test]
fn gps_to_utc_at_every_leap_row() {
    for (y, m, d, leap, _older) in LEAP_ROWS {
        let start = cal([y, m, d, 0.0, 0.0, 0.0]);
        let at = start + leap;
        assert_eq!(at.gps_to_utc(), start, "at {y}-{m}-{d}");
        let before = start + (leap - 2.0);
        assert_eq!(before.gps_to_utc(), start - 1.0, "before {y}-{m}-{d}");
    }
}

/// `utest7` of `t_time.c`: the conversion to UTC on seven times.
#[test]
fn utest7_gps_to_utc() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-14;
    // First case.
    let t = cal([1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]).gps_to_utc();
    assert_eq!(
        t.to_calendar().into_array(),
        [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]
    );
    // Second case.
    let ep = cal([1992.0, 7.0, 1.0, 0.0, 0.0, 6.999999])
        .gps_to_utc()
        .to_calendar()
        .into_array();
    assert!(ep[..5] == [1992.0, 6.0, 30.0, 23.0, 59.0] && near(ep[5], 59.999999));
    // Third case.
    let t = cal([1992.0, 7.0, 1.0, 0.0, 0.0, 7.0]).gps_to_utc();
    assert_eq!(
        t.to_calendar().into_array(),
        [1992.0, 7.0, 1.0, 0.0, 0.0, 0.0]
    );
    // Fourth case.
    let t = cal([1992.0, 7.0, 1.0, 0.0, 0.0, 8.0]).gps_to_utc();
    assert_eq!(
        t.to_calendar().into_array(),
        [1992.0, 7.0, 1.0, 0.0, 0.0, 0.0]
    );
    // Fifth case.
    let ep = cal([2004.0, 12.0, 31.0, 23.0, 59.0, 59.999999])
        .gps_to_utc()
        .to_calendar()
        .into_array();
    assert!(ep[..5] == [2004.0, 12.0, 31.0, 23.0, 59.0] && near(ep[5], 46.999999));
    // Sixth case.
    let t = cal([2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]).gps_to_utc();
    assert_eq!(
        t.to_calendar().into_array(),
        [2005.0, 12.0, 31.0, 23.0, 59.0, 47.0]
    );
    // Seventh case.
    let t = cal([2038.0, 1.0, 1.0, 0.0, 0.0, 0.0]).gps_to_utc();
    assert_eq!(
        t.to_calendar().into_array(),
        [2037.0, 12.0, 31.0, 23.0, 59.0, 42.0]
    );
}

/// `utest8` of `t_time.c`: the conversion to GPS time and back gives the input, every
/// day from 1980-01-06 up to 2010-12-31.
#[test]
fn utest8_round_trip() {
    let mut t0 = cal([1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]);
    let t1 = cal([2010.0, 12.0, 31.0, 23.0, 59.0, 59.999999]);
    let mut days = 0;
    while t0.secs() < t1.secs() {
        let t3 = t0.utc_to_gps().gps_to_utc();
        assert_eq!((t3.secs(), t3.frac()), (t0.secs(), t0.frac()), "day {days}");
        t0 = t0 + SECS_PER_DAY as f64;
        days += 1;
    }
    assert!(days > 11_000);
}

/// Two GPS times map to one UTC second around a leap second: the second 60 of UTC has
/// no value, as in RTKLIB-EX. Source: RTKLIB-EX source, read.
#[test]
fn gps_to_utc_leap_second_has_no_second_60() {
    let a = cal([2017.0, 1.0, 1.0, 0.0, 0.0, 17.0]).gps_to_utc();
    let b = cal([2017.0, 1.0, 1.0, 0.0, 0.0, 18.0]).gps_to_utc();
    assert_eq!(
        a.to_calendar().into_array(),
        [2017.0, 1.0, 1.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        b.to_calendar().into_array(),
        [2017.0, 1.0, 1.0, 0.0, 0.0, 0.0]
    );
    let c = cal([2017.0, 1.0, 1.0, 0.0, 0.0, 16.0]).gps_to_utc();
    assert_eq!(
        c.to_calendar().into_array(),
        [2016.0, 12.0, 31.0, 23.0, 59.0, 59.0]
    );
}

/// The BeiDou time origin is 2006-01-01 00:00:00. Source: RTKLIB-EX source, read.
#[test]
fn bdt_week_zero_is_the_bdt_origin() {
    let t = Time::from_bdt_week(0, 0.0).unwrap();
    assert_eq!(t, cal([2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]));
    assert_eq!(t.secs(), BDT_EPOCH_SECS);
    // One week and 1.5 s later; 604800 = 86400*7.
    let u = Time::from_bdt_week(1, 1.5).unwrap();
    assert_eq!(u - t, 604801.5);
    // Week 100 differs from week 1 by 99 weeks: a week is not a day.
    let v = Time::from_bdt_week(100, 0.0).unwrap();
    assert_eq!(v - t, 100.0 * 604800.0);
}

/// 2006-01-01 00:00 BDT = 2006-01-01 00:00 UTC: `bdt_to_gps` of it is `utc_to_gps` of
/// the same calendar time, 14 s. Source: RTKLIB-EX source, read.
#[test]
fn bdt_to_gps_agrees_with_leap_table() {
    let bdt = Time::from_bdt_week(0, 0.0).unwrap();
    let utc = cal([2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    assert_eq!(bdt.bdt_to_gps(), utc.utc_to_gps());
    assert_eq!(bdt.bdt_to_gps() - bdt, 14.0);
    // The other direction; round trip of both.
    assert_eq!(bdt.gps_to_bdt() - bdt, -14.0);
    assert_eq!(bdt.bdt_to_gps().gps_to_bdt(), bdt);
    assert_eq!(bdt.gps_to_bdt().bdt_to_gps(), bdt);
}

/// Known difference K18 of the module documentation of `rtklib2_core::time`: RTKLIB-EX
/// sets the seconds to 0 for |sow| > 1E9; here it is an error. Expected values follow
/// the rule of rtklib2.
#[test]
fn bdt_week_sow_out_of_range_is_error() {
    assert_eq!(Time::from_bdt_week(0, 2e9), Err(Error::InvalidTime));
    assert_eq!(Time::from_bdt_week(0, -2e9), Err(Error::InvalidTime));
    assert_eq!(Time::from_bdt_week(0, 1e9 + 1.0), Err(Error::InvalidTime));
    assert_eq!(Time::from_bdt_week(0, f64::NAN), Err(Error::InvalidTime));
    assert_eq!(
        Time::from_bdt_week(0, f64::INFINITY),
        Err(Error::InvalidTime)
    );
    // The limits themselves are accepted.
    assert!(Time::from_bdt_week(0, 1e9).is_ok());
    assert!(Time::from_bdt_week(0, -1e9).is_ok());
    assert!(Time::from_bdt_week(i32::MAX, 0.0).is_ok());
}

/// The day adjustment: the window is exactly half a day; both directions. Source:
/// RTKLIB-EX source, read.
#[test]
fn adjust_day_window_and_directions() {
    let r = cal([2020.0, 6.0, 15.0, 12.0, 0.0, 0.0]);
    // t - t0 = -43200: not below the limit, no change.
    assert_eq!((r - 43200.0).adjust_day(r), r - 43200.0);
    // t - t0 = -43201: one day forward.
    assert_eq!((r - 43201.0).adjust_day(r), r - 43201.0 + 86400.0);
    // t - t0 = +43200: no change.
    assert_eq!((r + 43200.0).adjust_day(r), r + 43200.0);
    // t - t0 = +43201: one day back.
    assert_eq!((r + 43201.0).adjust_day(r), r + 43201.0 - 86400.0);
    assert_eq!(r.adjust_day(r), r);
    // It moves by one day only, as RTKLIB-EX does (not to the nearest day).
    assert_eq!((r + 200000.0).adjust_day(r), r + 200000.0 - 86400.0);
}

/// Negative time of week with a fraction, as `gps_week_negative_tow_with_fraction`.
/// The rule of RTKLIB-EX gives for week 1 and sec -0.25 the moment BDT origin +
/// 604800 s - 0.25 s. Source: RTKLIB-EX source, read; the fraction in `0.0..=1.0`
/// follows the documentation of `Time::from_bdt_week`.
#[test]
fn bdt_week_negative_sow_with_fraction() {
    let origin = Time::from_bdt_week(0, 0.0).unwrap();
    for (week, sow, expected) in [
        (1, -0.25, 604800.0 - 0.25),
        (1, -1.5, 604800.0 - 1.5),
        (2, -86400.75, 2.0 * 604800.0 - 86400.75),
        (0, -0.1, -0.1),
    ] {
        let t = Time::from_bdt_week(week, sow).unwrap();
        assert!(
            ((t - origin) - expected).abs() < 1e-9,
            "week {week} sow {sow}"
        );
        assert!((0.0..=1.0).contains(&t.frac()));
    }
    // The exact case: 0.25 is exact in f64.
    let t = Time::from_bdt_week(1, -0.25).unwrap();
    assert_eq!(t - origin, 604799.75);
}

/// The BeiDou origin as a calendar time. Source: RTKLIB-EX source, read.
#[test]
fn bdt_epoch_constant() {
    assert_eq!(
        BDT_EPOCH_SECS,
        cal([2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]).secs()
    );
}

/// `utest11` of `t_time.c`: day of the year, tolerance 1E-6.
#[test]
fn day_of_year_matches_utest11() {
    let cases = [
        ([2004.0, 1.0, 1.0, 0.0, 0.0, 0.0], 1.0),
        ([2004.0, 12.0, 31.0, 0.0, 0.0, 0.0], 366.0),
        ([2005.0, 12.0, 31.0, 12.0, 0.0, 0.0], 365.5),
    ];
    for (ep, expected) in cases {
        assert!((cal(ep).day_of_year() - expected).abs() < 1e-6, "{ep:?}");
    }
}

/// `Time::from_parts` keeps the two fields. Expected values: the GPS time origin and
/// `utest3` of `t_time.c`, its first five dates.
#[test]
fn from_parts_matches_gtime_fields() {
    // 1980-01-06 is 3657 days after 1970-01-01 (10 years with 2 leap days = 3652
    // days, plus 5 days).
    assert_eq!(3657 * 86_400, GPS_EPOCH_SECS);
    let gps0 = Time::from_parts(GPS_EPOCH_SECS, 0.0).unwrap();
    assert_eq!(
        gps0.to_calendar().into_array(),
        [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(gps0.to_gps_week(), (0, 0.0));
    // Fields kept; calendar meets the asserts of `utest3`.
    let eps = [
        [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0],
        [2004.0, 2.0, 28.0, 2.0, 0.0, 59.999999],
        [2004.0, 2.0, 29.0, 2.0, 0.0, 30.0],
        [2004.0, 12.0, 31.0, 23.0, 59.0, 59.999999],
        [2037.0, 10.0, 1.0, 0.0, 0.0, 0.0],
    ];
    for ep in eps {
        let t = cal(ep);
        let u = Time::from_parts(t.secs(), t.frac()).unwrap();
        assert_eq!(u.secs(), t.secs());
        assert_eq!(u.frac().to_bits(), t.frac().to_bits());
        let back = u.to_calendar().into_array();
        assert_eq!(back[..5], ep[..5]);
        assert!((back[5] - ep[5]).abs() < 1e-14);
    }
    assert_eq!(Time::from_parts(7, 1.0).unwrap().frac(), 1.0);
    assert_eq!(Time::from_parts(7, 0.0).unwrap().frac(), 0.0);
    // Range rule of the function; no RTKLIB-EX source.
    for bad in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -1e-9,
        1.0 + f64::EPSILON,
    ] {
        assert!(matches!(Time::from_parts(7, bad), Err(Error::InvalidTime)));
    }
}

// The BeiDou time origin is 2006-01-01; the week of BDT starts there. Source: RTKLIB-EX
// source, read; known difference K4 for times before the origin.
#[test]
fn bdt_week_counts_from_2006() {
    let time = |calendar| Time::from_calendar(CalendarFields::from_raw(calendar)).unwrap();
    // 2008-05-26 05:59:46 as BDT: GPS week 1481, BDT week 1481 - 1356 = 125, time of
    // week 1 day and 6 hours minus 14 s = 107986 s.
    assert_eq!(
        time([2008.0, 5.0, 26.0, 5.0, 59.0, 46.0]).to_bdt_week(),
        (125, 107_986.0)
    );
    // The origin: week 0, time 0.
    assert_eq!(
        time([2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]).to_bdt_week(),
        (0, 0.0)
    );
    // K4: before the origin the week floors (-1, time of week 604790); RTKLIB-EX
    // truncates to week 0 and gives -10.
    assert_eq!(
        time([2005.0, 12.0, 31.0, 23.0, 59.0, 50.0]).to_bdt_week(),
        (-1, 604_790.0)
    );
}

// Source of the expected values: the Modified Julian Date is the Julian Date minus
// 2400000.5 (IAU 1997, resolution B1), and 2000-01-01 12:00 is the Julian Date 2451545.0.
#[test]
fn modified_julian_date() {
    let at = |fields| Time::from_calendar(CalendarFields::from_raw(fields)).unwrap();
    for (mjd, fields) in [
        (51544.5, [2000.0, 1.0, 1.0, 12.0, 0.0, 0.0]),
        (44244.0, [1980.0, 1.0, 6.0, 0.0, 0.0, 0.0]),
        (57754.0, [2017.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
        (40587.25, [1970.0, 1.0, 1.0, 6.0, 0.0, 0.0]),
    ] {
        assert_eq!(Time::from_mjd(mjd).unwrap(), at(fields));
        assert_eq!(at(fields).to_mjd(), mjd);
    }
    // Before 1970 and a fraction of a second.
    let early = Time::from_mjd(40586.999999).unwrap();
    assert_eq!(early.secs(), -1);
    assert!((0.0..1.0).contains(&early.frac()));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
        assert_eq!(Time::from_mjd(bad), Err(Error::InvalidTime));
    }
}
