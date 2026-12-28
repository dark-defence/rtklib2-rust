// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! GPS time with the precision of the time type of RTKLIB-EX.
//!
//! The limits of the time of week and of the years, the BeiDou offset and the table of
//! leap seconds are RTKLIB-EX values.
//!
//! Known difference K18: [`Time::from_calendar`], [`Time::from_gps_week`] and
//! [`Time::from_bdt_week`] refuse input that RTKLIB-EX does not refuse. RTKLIB-EX gives
//! time 0 for a year outside 1970..=2099 or a month outside 1..=12, and sets the time of
//! week to 0 when it is below -1E9 or above 1E9. It also casts each calendar field and the
//! whole seconds of the time of week to a 32-bit integer; a value that does not fit, or a
//! NaN, has no defined result there. These functions return [`Error::InvalidTime`] in all
//! these cases and never clamp. For a negative time of week with a fraction, RTKLIB-EX
//! truncates the whole seconds and keeps a negative fraction; these functions round the
//! whole seconds down. The time is the same up to the rounding of the fraction.

use crate::Error;
use crate::math;
use alloc::format;
use alloc::string::String;
use core::cmp::Ordering;
use core::ops::{Add, RangeInclusive, Sub};

/// Seconds from 1970-01-01 00:00:00 to the GPS time origin 1980-01-06 00:00:00.
const GPS_EPOCH_SECS: i64 = 315_964_800;

/// Seconds of a day.
pub(crate) const SECS_PER_DAY: i64 = 86_400;

/// Seconds of an hour.
const SECS_PER_HOUR: i64 = 3_600;

/// Seconds of a minute.
pub(crate) const SECS_PER_MIN: i64 = 60;

/// Days of a GPS week.
const DAYS_PER_WEEK: i64 = 7;

/// Seconds of a GPS week.
const SECS_PER_WEEK: i64 = DAYS_PER_WEEK * SECS_PER_DAY;

/// Half a GPS week (s).
const HALF_WEEK: f64 = (SECS_PER_WEEK / 2) as f64;

/// Largest absolute time of week that `from_gps_week` accepts (s).
const MAX_TOW: f64 = 1e9;

/// Largest absolute time of week that `from_bdt_week` accepts (s).
const MAX_BDT_SOW: f64 = 1e9;

/// Seconds from 1970-01-01 00:00:00 to the BeiDou time origin 2006-01-01 00:00:00.
const BDT_EPOCH_SECS: i64 = 1_136_073_600;

/// Weeks from the GPS time origin (1980-01-06) to the BeiDou time origin (2006-01-01),
/// 1356 in all. Both origins are a Sunday 00:00, so the time of week is the same.
const BDT_WEEK_OFFSET: i32 = ((BDT_EPOCH_SECS - GPS_EPOCH_SECS) / SECS_PER_WEEK) as i32;

/// BeiDou time is behind GPS time by this many seconds (s).
const GPST_MINUS_BDT: f64 = 14.0;

/// Half a day (s).
const HALF_DAY: f64 = (SECS_PER_DAY / 2) as f64;

/// Seconds from 1970-01-01 00:00:00 to 2000-01-01 12:00:00, the epoch J2000.
const J2000_SECS: i64 = 946_728_000;

/// Modified Julian Date of 2000-01-01 12:00:00 (days).
const J2000_MJD: f64 = 51544.5;

/// One row of the leap second table: the first day of the row as year, month and day
/// (hour, minute and second are 0), and `UTC - GPST` (s) from that day on.
struct LeapRow {
    date: [f64; 3],
    utc_minus_gpst: f64,
}

/// Leap seconds, newest first: 18 rows from 2017-01-01 (-18 s) down to 1981-07-01
/// (-1 s). The table of RTKLIB-EX; values of IERS Bulletin C.
const LEAPS: [LeapRow; 18] = [
    LeapRow {
        date: [2017.0, 1.0, 1.0],
        utc_minus_gpst: -18.0,
    },
    LeapRow {
        date: [2015.0, 7.0, 1.0],
        utc_minus_gpst: -17.0,
    },
    LeapRow {
        date: [2012.0, 7.0, 1.0],
        utc_minus_gpst: -16.0,
    },
    LeapRow {
        date: [2009.0, 1.0, 1.0],
        utc_minus_gpst: -15.0,
    },
    LeapRow {
        date: [2006.0, 1.0, 1.0],
        utc_minus_gpst: -14.0,
    },
    LeapRow {
        date: [1999.0, 1.0, 1.0],
        utc_minus_gpst: -13.0,
    },
    LeapRow {
        date: [1997.0, 7.0, 1.0],
        utc_minus_gpst: -12.0,
    },
    LeapRow {
        date: [1996.0, 1.0, 1.0],
        utc_minus_gpst: -11.0,
    },
    LeapRow {
        date: [1994.0, 7.0, 1.0],
        utc_minus_gpst: -10.0,
    },
    LeapRow {
        date: [1993.0, 7.0, 1.0],
        utc_minus_gpst: -9.0,
    },
    LeapRow {
        date: [1992.0, 7.0, 1.0],
        utc_minus_gpst: -8.0,
    },
    LeapRow {
        date: [1991.0, 1.0, 1.0],
        utc_minus_gpst: -7.0,
    },
    LeapRow {
        date: [1990.0, 1.0, 1.0],
        utc_minus_gpst: -6.0,
    },
    LeapRow {
        date: [1988.0, 1.0, 1.0],
        utc_minus_gpst: -5.0,
    },
    LeapRow {
        date: [1985.0, 7.0, 1.0],
        utc_minus_gpst: -4.0,
    },
    LeapRow {
        date: [1983.0, 7.0, 1.0],
        utc_minus_gpst: -3.0,
    },
    LeapRow {
        date: [1982.0, 7.0, 1.0],
        utc_minus_gpst: -2.0,
    },
    LeapRow {
        date: [1981.0, 7.0, 1.0],
        utc_minus_gpst: -1.0,
    },
];

impl LeapRow {
    /// The first moment of the row as a time. `None` only if the date is not valid,
    /// which no row of the table is.
    fn start(&self) -> Option<Time> {
        let [year, month, day] = self.date;
        Time::from_calendar(CalendarFields::from_raw([year, month, day, 0.0, 0.0, 0.0])).ok()
    }
}

/// First year of the calendar tables of `from_calendar` and `to_calendar`.
const BASE_YEAR: i32 = 1970;

/// Last year that `from_calendar` accepts.
const LAST_YEAR: i32 = 2099;

/// Years that `from_calendar` accepts.
const YEAR_RANGE: RangeInclusive<i32> = BASE_YEAR..=LAST_YEAR;

/// Months of a year.
const MONTHS_PER_YEAR: i32 = 12;

/// First month and first day of a month have the number 1.
const FIRST_NUMBER: i32 = 1;

/// Days of a common year.
const DAYS_PER_YEAR: i64 = 365;

/// Years between two leap days.
const YEARS_PER_LEAP_CYCLE: i32 = 4;

/// The year before `BASE_YEAR`, base of the leap days count.
const LEAP_COUNT_BASE_YEAR: i32 = BASE_YEAR - 1;

/// First month after the leap day (March).
const MARCH: i32 = 3;

/// Correction of the day count: `DOY` and the day of the month both start at 1.
const DAY_COUNT_CORRECTION: i64 = 2;

/// Days of four years including one leap year.
const DAYS_PER_4_YEARS: i64 = DAYS_PER_YEAR * YEARS_PER_LEAP_CYCLE as i64 + 1;

/// Largest number of decimals of `format`. RTKLIB-EX value.
const MAX_DECIMALS: usize = 12;

/// Base of the decimals.
const DECIMAL_BASE: f64 = 10.0;

/// Half of the last printed decimal unit.
const HALF_UNIT: f64 = 0.5;

/// Digits of the whole seconds in the text.
const SEC_INT_DIGITS: usize = 2;

/// Width of the decimal point in the text.
const POINT_WIDTH: usize = 1;

/// Largest number of decimals that the check of `to_calendar_for_text` uses. With 14 or
/// more decimals no `f64` below 60 prints as 60: the step of `f64` below 60 is 2^-47
/// (about 7.1e-15), more than half a unit of the 14th decimal (5e-15). More decimals give
/// the same answer.
const MAX_SECOND_CHECK_DECIMALS: usize = 14;

/// Day of year of the first day of each month in a common year.
const DOY: [i32; 12] = [1, 32, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];

/// Days of each month over four years, starting with a common year after 1970.
const MDAY: [i64; 48] = [
    31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31,
    31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31,
];

/// Converts a whole number of a calendar field to `i32`.
/// An error when the value is not finite or does not fit.
fn int_field(v: f64) -> Result<i32, Error> {
    if v.is_finite() && (i32::MIN as f64..=i32::MAX as f64).contains(&v) {
        Ok(v as i32)
    } else {
        Err(Error::InvalidTime)
    }
}

/// Days from 1970-01-01 to the given day. `year` is in 1970..=2099 and `mon` in
/// 1..=12.
fn days_since_base(year: i32, mon: i32, day: i32) -> Option<i64> {
    i64::from(year - BASE_YEAR)
        .checked_mul(DAYS_PER_YEAR)?
        .checked_add(i64::from(
            (year - LEAP_COUNT_BASE_YEAR) / YEARS_PER_LEAP_CYCLE,
        ))?
        .checked_add(i64::from(*DOY.get((mon - FIRST_NUMBER) as usize)?))?
        .checked_add(i64::from(day))?
        .checked_sub(DAY_COUNT_CORRECTION)?
        .checked_add(i64::from(year % YEARS_PER_LEAP_CYCLE == 0 && mon >= MARCH))
}

/// Calendar fields: year, month, day, hour, minute and second with its fraction.
///
/// Carries no time scale. Keep GPS, UTC or BDT explicit at each conversion. Checked
/// construction accepts real dates in 1970..=2099 and no leap-second field. Raw
/// construction and algorithm output may contain invalid dates or special values.
///
/// ```
/// use rtklib2_core::time::{CalendarFields, Time};
/// let utc = CalendarFields::try_new(2000, 2, 29, 12, 0, 0.5)?;
/// let time = Time::from_calendar(utc)?;
/// assert_eq!(time.format(1), "2000/02/29 12:00:00.5");
/// assert_eq!(time.to_calendar().day(), 29.0);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalendarFields([f64; 6]);

impl CalendarFields {
    /// Checks year 1970..=2099, month 1..=12 and day through actual month length.
    /// Hour is 0..24, minute 0..60 and second finite in `[0, 60)`. Invalid input gives
    /// [`Error::InvalidTime`]. Keeps signed zero seconds.
    pub fn try_new(
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: f64,
    ) -> Result<Self, Error> {
        Self::try_from([
            f64::from(year),
            f64::from(month),
            f64::from(day),
            f64::from(hour),
            f64::from(minute),
            second,
        ])
    }

    /// Keeps raw fields bit for bit, without checks, scaling or normalization.
    /// Use checked construction when valid dates and clock fields are required.
    pub const fn from_raw(fields: [f64; 6]) -> Self {
        Self(fields)
    }

    /// Borrows exact fields in year, month, day, hour, minute, second order.
    pub const fn as_array(&self) -> &[f64; 6] {
        &self.0
    }

    /// Returns exact fields in year, month, day, hour, minute, second order.
    pub const fn into_array(self) -> [f64; 6] {
        self.0
    }

    /// Raw year, without truncation.
    pub const fn year(&self) -> f64 {
        self.0[0]
    }

    /// Raw month, without truncation.
    pub const fn month(&self) -> f64 {
        self.0[1]
    }

    /// Raw day of month, without truncation.
    pub const fn day(&self) -> f64 {
        self.0[2]
    }

    /// Raw hour, without truncation.
    pub const fn hour(&self) -> f64 {
        self.0[3]
    }

    /// Raw minute, without truncation.
    pub const fn minute(&self) -> f64 {
        self.0[4]
    }

    /// Raw second with its fraction, without normalization.
    pub const fn second(&self) -> f64 {
        self.0[5]
    }
}

impl TryFrom<[f64; 6]> for CalendarFields {
    type Error = Error;

    /// Checks finite integral first five fields and all date and clock bounds.
    /// Keeps every accepted input bit, including negative zero.
    fn try_from(fields: [f64; 6]) -> Result<Self, Error> {
        let [year, month, day, hour, minute, second] = fields;
        if fields[..5]
            .iter()
            .any(|value| !value.is_finite() || math::trunc(*value) != *value)
            || !(f64::from(BASE_YEAR)..=f64::from(LAST_YEAR)).contains(&year)
            || !(1.0..=f64::from(MONTHS_PER_YEAR)).contains(&month)
            || !(0.0..(SECS_PER_DAY / SECS_PER_HOUR) as f64).contains(&hour)
            || !(0.0..(SECS_PER_HOUR / SECS_PER_MIN) as f64).contains(&minute)
            || !second.is_finite()
            || !(0.0..SECS_PER_MIN as f64).contains(&second)
        {
            return Err(Error::InvalidTime);
        }
        // Find table indexes without casting input before the actual day bound.
        let cycle = (year - f64::from(BASE_YEAR)) % f64::from(YEARS_PER_LEAP_CYCLE);
        let cycle_year = (0..YEARS_PER_LEAP_CYCLE)
            .position(|number| f64::from(number) == cycle)
            .ok_or(Error::InvalidTime)?;
        let month_index = (1..=MONTHS_PER_YEAR)
            .position(|number| f64::from(number) == month)
            .ok_or(Error::InvalidTime)?;
        let index = cycle_year * DOY.len() + month_index;
        if !(1.0..=MDAY[index] as f64).contains(&day) {
            return Err(Error::InvalidTime);
        }
        Ok(Self(fields))
    }
}

/// A point in GPS time: whole seconds since 1970-01-01 00:00:00 and a fraction.
///
/// This is the time type of RTKLIB-EX. The fraction is in `0.0..=1.0`, or NaN after
/// adding a value that is not finite; as in RTKLIB-EX, rounding can give exactly
/// `1.0`. The valid calendar range is the years 1970 to 2099.
///
/// Comparison (`==`, `<`, ...) is exact: it compares the whole seconds, then the
/// fraction. A fraction of exactly `1.0` counts as the next whole second with
/// fraction 0. So `a == b` gives the same answer as `b == a`, `a < b` the same as
/// `b > a`, and the order is transitive. A comparison does not change the stored
/// fields. A time with a NaN fraction (after adding a value that is not finite) is
/// unordered: it is not equal to any time, also not to itself. For this reason
/// `Time` has no `Eq`, `Ord` or `Hash`.
///
/// The difference `a - b` is the time difference of RTKLIB-EX with its rounding. Next
/// to a whole second its sign can differ from the comparison: a time at second `s` with
/// fraction `1.0` is less than a time at second `s + 1` with fraction `1e-17`, but the
/// second time minus the first is `0.0`. Code that follows a test of the time
/// difference against 0 or a tolerance uses the difference, not the comparison.
///
/// Representation stores no time-scale tag. Calendar and parts constructors retain the
/// caller's scale. Convert UTC or BDT explicitly before a positioning call.
///
/// There is no "no time" value: use `Option<Time>`.
///
/// ```
/// use rtklib2_core::time::{CalendarFields, Time};
///
/// let t = Time::from_calendar(CalendarFields::from_raw([2004.0, 2.0, 28.0, 23.0, 59.0, 59.0]))?;
/// let later = t + 2.0;
/// assert_eq!(later.to_calendar().into_array(), [2004.0, 2.0, 29.0, 0.0, 0.0, 1.0]);
/// assert_eq!(later - t, 2.0);
/// assert_eq!(later.format(3), "2004/02/29 00:00:01.000");
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Time {
    secs: i64,
    frac: f64,
}

impl Time {
    /// Converts calendar fields to a time in the same time scale.
    ///
    /// Raw input keeps the truncation of year through minute, the floor of seconds and
    /// the normalization of day and clock overflow of RTKLIB-EX. Use
    /// [`CalendarFields::try_new`] for strict date and clock checks. No implicit array
    /// conversion.
    ///
    /// Known difference K18 of the module documentation: RTKLIB-EX returns time 0 for a
    /// year outside 1970..=2099 or a month outside 1..=12; this function returns
    /// [`Error::InvalidTime`] for these. It also returns the error for a value that is not
    /// finite, for a field (the whole second counted) that does not fit `i32`, and for a
    /// result that does not fit in `i64`; it never clamps.
    ///
    /// Arrays need explicit checked or raw construction:
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::time::Time;
    /// Time::from_calendar([2000.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    /// ```
    ///
    /// Positions cannot stand in for calendar fields:
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::{coord::Geodetic, time::Time};
    /// Time::from_calendar(Geodetic::from_raw([0.0; 3]));
    /// ```
    pub fn from_calendar(fields: CalendarFields) -> Result<Time, Error> {
        let ep = fields.into_array();
        let year = int_field(math::trunc(ep[0]))?;
        let mon = int_field(math::trunc(ep[1]))?;
        let day = int_field(math::trunc(ep[2]))?;
        let hour = int_field(math::trunc(ep[3]))?;
        let min = int_field(math::trunc(ep[4]))?;
        let sec = math::floor(ep[5]);
        let whole = int_field(sec)?;
        if !YEAR_RANGE.contains(&year) || !(FIRST_NUMBER..=MONTHS_PER_YEAR).contains(&mon) {
            return Err(Error::InvalidTime);
        }
        // leap year if year%4==0 in 1901-2099
        let secs = days_since_base(year, mon, day)
            .and_then(|days| days.checked_mul(SECS_PER_DAY))
            .and_then(|s| s.checked_add(i64::from(hour).checked_mul(SECS_PER_HOUR)?))
            .and_then(|s| s.checked_add(i64::from(min).checked_mul(SECS_PER_MIN)?))
            .and_then(|s| s.checked_add(i64::from(whole)))
            .ok_or(Error::InvalidTime)?;
        Ok(Time {
            secs,
            frac: ep[5] - sec,
        })
    }

    /// Converts time to calendar fields in the same time scale, without validation.
    /// Output may lie outside checked ranges or have a second of 60 or NaN.
    ///
    /// Correct for 1970 to 2099.
    ///
    /// Known difference K4: RTKLIB-EX divides toward zero, so a time before 1970 gives
    /// a wrong date there. This function uses floor division and gives the true date of
    /// the proleptic Gregorian calendar (the year is right while the leap rule of
    /// 1901-2099 holds).
    ///
    /// Array transfer is explicit, through [`CalendarFields::into_array`]:
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::time::Time;
    /// let time = Time::from_parts(0, 0.0).unwrap();
    /// let fields: [f64; 6] = time.to_calendar();
    /// ```
    pub fn to_calendar(self) -> CalendarFields {
        // leap year if year%4==0 in 1901-2099
        let days = self.secs.div_euclid(SECS_PER_DAY);
        let sec = self.secs.rem_euclid(SECS_PER_DAY);
        let mut day = days.rem_euclid(DAYS_PER_4_YEARS);
        let mut mon = 0;
        while mon < MDAY.len() {
            if day >= MDAY[mon] {
                day -= MDAY[mon];
            } else {
                break;
            }
            mon += 1;
        }
        let mon = mon as i64;
        let months = i64::from(MONTHS_PER_YEAR);
        let first = i64::from(FIRST_NUMBER);
        CalendarFields::from_raw([
            (i64::from(BASE_YEAR)
                + days.div_euclid(DAYS_PER_4_YEARS) * i64::from(YEARS_PER_LEAP_CYCLE)
                + mon / months) as f64,
            (mon % months + first) as f64,
            (day + first) as f64,
            (sec / SECS_PER_HOUR) as f64,
            (sec % SECS_PER_HOUR / SECS_PER_MIN) as f64,
            (sec % SECS_PER_MIN) as f64 + self.frac,
        ])
    }

    /// Converts a GPS week number and the time of week (s) to a time.
    ///
    /// Known difference K18 of the module documentation: RTKLIB-EX sets the time of week
    /// to 0 when it is below -1E9 or above 1E9; this function returns
    /// [`Error::InvalidTime`] for that, and for a value that is not finite. For a negative
    /// time of week with a fraction the whole seconds are rounded down (RTKLIB-EX
    /// truncates and keeps a negative fraction); the result is the same time up to the
    /// rounding of the fraction.
    pub fn from_gps_week(week: i32, tow: f64) -> Result<Time, Error> {
        Time::from_week(GPS_EPOCH_SECS, MAX_TOW, week, tow)
    }

    /// The time of a week number and a time of week counted from `origin_secs`.
    /// An error when the time of week is not finite or its size is above `max_tow`.
    fn from_week(origin_secs: i64, max_tow: f64, week: i32, tow: f64) -> Result<Time, Error> {
        if !tow.is_finite() || !(-max_tow..=max_tow).contains(&tow) {
            return Err(Error::InvalidTime);
        }
        let whole = math::floor(tow);
        Ok(Time {
            secs: origin_secs + SECS_PER_WEEK * i64::from(week) + whole as i64,
            frac: tow - whole,
        })
    }

    /// Converts a BeiDou week number and the time of week (s) to a time.
    ///
    /// Time scale: the input is in BeiDou time (BDT), and so is the result. The week
    /// count starts at 2006-01-01 00:00:00 BDT.
    ///
    /// Known difference K18 of the module documentation: RTKLIB-EX sets the time of week
    /// to 0 when it is below -1E9 or above 1E9; this function returns
    /// [`Error::InvalidTime`] for that, and for a value that is not finite, as
    /// [`Time::from_gps_week`] does. For a negative time of week with a fraction the whole
    /// seconds are rounded down (RTKLIB-EX truncates and keeps a negative fraction); the
    /// result is the same time up to the rounding.
    ///
    /// Use [`Time::bdt_to_gps`] to get GPS time.
    ///
    /// ```
    /// use rtklib2_core::time::Time;
    ///
    /// let t = Time::from_bdt_week(0, 0.0)?;
    /// assert_eq!(t.to_calendar().into_array(), [2006.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn from_bdt_week(week: i32, sow: f64) -> Result<Time, Error> {
        Time::from_week(BDT_EPOCH_SECS, MAX_BDT_SOW, week, sow)
    }

    /// Returns the GPS week number and the time of week (s).
    ///
    /// Known difference K4: RTKLIB-EX divides toward zero. Before the GPS origin, except
    /// at the start of a week, RTKLIB-EX gives a week one higher and a time of week
    /// 604800 s lower, which is negative: the week 0 in the week before the origin, a
    /// negative week before that. This function uses floor division: the week is negative
    /// and the time of week is in `0..604800` (plus the fraction). The week saturates at
    /// the `i32` limits.
    pub fn to_gps_week(self) -> (i32, f64) {
        let sec = self.secs.saturating_sub(GPS_EPOCH_SECS);
        let w = sec.div_euclid(SECS_PER_WEEK);
        let week = i32::try_from(w).unwrap_or(if w < 0 { i32::MIN } else { i32::MAX });
        (week, sec.rem_euclid(SECS_PER_WEEK) as f64 + self.frac)
    }

    /// Returns the BeiDou week number and the time of week (s) of a time in BeiDou time
    /// (BDT). The week 0 starts at 2006-01-01 00:00:00 BDT. A GPS time goes through
    /// [`Time::gps_to_bdt`] first, as RTKLIB-EX does.
    ///
    /// Known difference K4, as in [`Time::to_gps_week`]: RTKLIB-EX divides toward zero.
    /// Before 2006-01-01, except at the start of a week, RTKLIB-EX gives a week one
    /// higher and a time of week 604800 s lower, which is negative: the week 0 in
    /// the week before 2006-01-01, a negative week before that. This function uses floor
    /// division: the week is negative and the time of week is in `0..604800` (plus the
    /// fraction). The week saturates at the `i32` limits.
    pub fn to_bdt_week(self) -> (i32, f64) {
        let (week, tow) = self.to_gps_week();
        (week.saturating_sub(BDT_WEEK_OFFSET), tow)
    }

    /// Whole seconds since 1970-01-01 00:00:00.
    pub fn secs(self) -> i64 {
        self.secs
    }

    /// Fraction of a second, in `0.0..=1.0`, or NaN after adding a value that is not
    /// finite.
    pub fn frac(self) -> f64 {
        self.frac
    }

    /// Builds a time from its two fields: whole seconds since 1970-01-01 00:00:00 and
    /// fraction.
    ///
    /// Inverse of [`Time::secs`] and [`Time::frac`]. Both values are kept bit for bit,
    /// no normalization. No time scale: the caller knows it (GPST, UTC, ...).
    ///
    /// RTKLIB-EX has no such function and no check. This function returns
    /// [`Error::InvalidTime`] when `frac` is not finite or not in `0.0..=1.0`. A
    /// fraction of `1.0` compares equal to the next whole second with fraction 0.
    pub fn from_parts(secs: i64, frac: f64) -> Result<Time, Error> {
        if !(0.0..=1.0).contains(&frac) {
            return Err(Error::InvalidTime);
        }
        Ok(Time { secs, frac })
    }

    /// Time of a Modified Julian Date (days), in the time scale of that date. A day has
    /// 86,400 s here: the date of a UTC time has no leap second.
    ///
    /// Returns [`Error::InvalidTime`] when `mjd` is not finite or the time does not fit
    /// [`Time`].
    ///
    /// ```
    /// use rtklib2_core::time::Time;
    ///
    /// let j2000 = Time::from_mjd(51544.5)?;
    /// assert_eq!(j2000.format(0), "2000/01/01 12:00:00");
    /// assert_eq!(j2000.to_mjd(), 51544.5);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn from_mjd(mjd: f64) -> Result<Time, Error> {
        let dt = (mjd - J2000_MJD) * SECS_PER_DAY as f64;
        // Both limits of `i64` as `f64`; the upper one is outside.
        if !(i64::MIN as f64..i64::MAX as f64).contains(&dt) {
            return Err(Error::InvalidTime);
        }
        let whole = math::floor(dt);
        let secs = J2000_SECS
            .checked_add(whole as i64)
            .ok_or(Error::InvalidTime)?;
        Ok(Time {
            secs,
            frac: dt - whole,
        })
    }

    /// Modified Julian Date (days) of the time, in the time scale of the time.
    pub fn to_mjd(self) -> f64 {
        J2000_MJD + (self - Time::J2000) / SECS_PER_DAY as f64
    }

    /// 2000-01-01 12:00:00, in the time scale of the caller.
    pub(crate) const J2000: Time = Time {
        secs: J2000_SECS,
        frac: 0.0,
    };

    /// Moves the time by one week so that it is at most half a week from `reference`.
    ///
    /// It moves by one week only, as RTKLIB-EX does.
    pub fn adjust_week(self, reference: Time) -> Time {
        let tt = self - reference;
        if tt < -HALF_WEEK {
            return self + SECS_PER_WEEK as f64;
        }
        if tt > HALF_WEEK {
            return self - SECS_PER_WEEK as f64;
        }
        self
    }

    /// Converts UTC to GPS time, with the leap seconds of 1981-07-01 and later.
    ///
    /// Time scale: the input is in UTC, the result is in GPS time. The first row of the
    /// leap second table (newest first) whose start is not after the input gives the
    /// offset; before 1981-07-01 the time does not change.
    ///
    /// ```
    /// use rtklib2_core::time::{CalendarFields, Time};
    ///
    /// let utc = Time::from_calendar(CalendarFields::from_raw([2017.0, 1.0, 1.0, 0.0, 0.0, 0.0]))?;
    /// let gps = utc.utc_to_gps();
    /// assert_eq!(gps - utc, 18.0);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn utc_to_gps(self) -> Time {
        match self.leap_row() {
            Some(row) => self + -row.utc_minus_gpst,
            None => self,
        }
    }

    /// The row of the leap second table of the time in UTC: the first one (newest first)
    /// whose start is not after it.
    fn leap_row(self) -> Option<&'static LeapRow> {
        LEAPS
            .iter()
            .find(|row| row.start().is_some_and(|start| self - start >= 0.0))
    }

    /// GPS time minus UTC (s) at the time, which is in UTC: the offset of
    /// [`Time::utc_to_gps`].
    pub(crate) fn gps_minus_utc(self) -> f64 {
        self.leap_row().map_or(0.0, |row| -row.utc_minus_gpst)
    }

    /// Converts GPS time to UTC, with the leap seconds of 1981-07-01 and later.
    ///
    /// Time scale: the input is in GPS time, the result is in UTC. The first row of the
    /// table (newest first) whose start is not after the shifted time gives the result;
    /// before 1981-07-01 the time does not change. UTC has no second 60: the GPS time of
    /// a leap second and the second before it give the same UTC, as in RTKLIB-EX.
    ///
    /// ```
    /// use rtklib2_core::time::{CalendarFields, Time};
    ///
    /// let gps = Time::from_calendar(CalendarFields::from_raw([2017.0, 1.0, 1.0, 0.0, 0.0, 18.0]))?;
    /// assert_eq!(gps.gps_to_utc().to_calendar().into_array(), [2017.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn gps_to_utc(self) -> Time {
        for row in &LEAPS {
            let shifted = self + row.utc_minus_gpst;
            if row.start().is_some_and(|start| shifted - start >= 0.0) {
                return shifted;
            }
        }
        self
    }

    /// Converts BeiDou time to GPS time: adds 14 s.
    ///
    /// Time scale: the input is in BDT, the result is in GPS time.
    pub fn bdt_to_gps(self) -> Time {
        self + GPST_MINUS_BDT
    }

    /// Converts GPS time to BeiDou time: subtracts 14 s.
    ///
    /// Time scale: the input is in GPS time, the result is in BDT.
    pub fn gps_to_bdt(self) -> Time {
        self - GPST_MINUS_BDT
    }

    /// Moves the time by one day so that it is at most half a day from `reference`.
    ///
    /// It moves by one day only, as RTKLIB-EX does: a time more than half a day before
    /// `reference` gets one day more, a time more than half a day after gets one day
    /// less. A GLONASS record has a time of the day; this function puts it on the right
    /// day. Both times must be in the same time scale; the result is in that scale.
    ///
    /// ```
    /// use rtklib2_core::time::{CalendarFields, Time};
    ///
    /// let reference = Time::from_calendar(CalendarFields::from_raw([2020.0, 6.0, 15.0, 0.0, 10.0, 0.0]))?;
    /// let record = Time::from_calendar(CalendarFields::from_raw([2020.0, 6.0, 14.0, 23.0, 50.0, 0.0]))?;
    /// assert_eq!(record.adjust_day(reference), record);
    /// let late = Time::from_calendar(CalendarFields::from_raw([2020.0, 6.0, 15.0, 23.0, 50.0, 0.0]))?;
    /// assert_eq!(late.adjust_day(reference), record);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn adjust_day(self, reference: Time) -> Time {
        let tt = self - reference;
        if tt < -HALF_DAY {
            return self + SECS_PER_DAY as f64;
        }
        if tt > HALF_DAY {
            return self - SECS_PER_DAY as f64;
        }
        self
    }

    /// Day of the year as a number: 1.0 at the start of 1 January, with the fraction of
    /// the day.
    ///
    /// The result is the time since the start of the calendar year divided by one day,
    /// plus 1.0. For a time outside the valid calendar range (1970 to 2099), the start
    /// of the year is time 0, as in RTKLIB-EX.
    ///
    /// ```
    /// use rtklib2_core::time::{CalendarFields, Time};
    ///
    /// let time = Time::from_calendar(CalendarFields::from_raw([2005.0, 12.0, 31.0, 12.0, 0.0, 0.0]))?;
    /// assert_eq!(time.day_of_year(), 365.5);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn day_of_year(self) -> f64 {
        let ep = self.to_calendar();
        let start = Time::from_calendar(CalendarFields::from_raw([
            ep.year(),
            1.0,
            1.0,
            0.0,
            0.0,
            0.0,
        ]))
        .unwrap_or(Time { secs: 0, frac: 0.0 });
        (self - start) / SECS_PER_DAY as f64 + 1.0
    }

    /// Converts the time to a calendar time for a text that prints the second with
    /// `decimals` decimals: [`Time::to_calendar`], but when that second prints as 60,
    /// the calendar time of the next whole second (second 0 of the next minute).
    ///
    /// Known difference KD-TX1: RTKLIB-EX prints the second rounded to the decimals, so a
    /// second of 59.5 or more can print as `60` or `60.0...`. Its time text function
    /// carries first, but only when the fraction is within half a unit of the last
    /// printed decimal below 1; that test misses a fraction that the printing rounds
    /// up, for example 0.5 with 0 decimals. The time lines of the RINEX observation
    /// header and the record time of the RINEX navigation file have no carry; the time
    /// mark line of the RINEX observation file has none either. This function rounds
    /// first and carries then, so a printed second is always below 60. A second that
    /// does not print as 60 gives the calendar time of RTKLIB-EX. Its time has no leap
    /// second: a day has 86400 s, so second 60 is never a leap second.
    ///
    /// A NaN fraction gives a NaN second and no carry.
    ///
    /// Text fields retain their type until explicit array transfer:
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::time::Time;
    /// let time = Time::from_parts(0, 0.0).unwrap();
    /// let fields: [f64; 6] = time.to_calendar_for_text(2);
    /// ```
    ///
    /// ```
    /// use rtklib2_core::time::{CalendarFields, Time};
    ///
    /// let time = Time::from_calendar(CalendarFields::from_raw([2026.0, 12.0, 31.0, 23.0, 59.0, 59.5]))?;
    /// assert_eq!(time.to_calendar().second(), 59.5);
    /// assert_eq!(time.to_calendar_for_text(0).into_array(), [2027.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    /// assert_eq!(time.to_calendar_for_text(1).second(), 59.5);
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn to_calendar_for_text(self, decimals: usize) -> CalendarFields {
        let ep = self.to_calendar();
        let n = decimals.min(MAX_SECOND_CHECK_DECIMALS);
        let printed = format!("{:.n$}", ep.second());
        if printed
            .parse::<f64>()
            .is_ok_and(|second| second >= SECS_PER_MIN as f64)
        {
            Time {
                secs: self.secs.saturating_add(1),
                frac: 0.0,
            }
            .to_calendar()
        } else {
            ep
        }
    }

    /// Formats the time as `yyyy/mm/dd hh:mm:ss.sss` with `decimals` decimals (at most 12).
    ///
    /// When the fraction rounds up to the next second, the second is increased first, as
    /// in RTKLIB-EX. A second that still prints as 60 goes to the next minute
    /// ([`Time::to_calendar_for_text`], known difference KD-TX1).
    pub fn format(self, decimals: usize) -> String {
        let n = decimals.min(MAX_DECIMALS);
        let mut t = self;
        if 1.0 - t.frac < HALF_UNIT / math::powi(DECIMAL_BASE, n as i32) {
            t.secs = t.secs.saturating_add(1);
            t.frac = 0.0;
        }
        let ep = t.to_calendar_for_text(n).into_array();
        let width = if n == 0 {
            SEC_INT_DIGITS
        } else {
            n + SEC_INT_DIGITS + POINT_WIDTH
        };
        format!(
            "{:04.0}/{:02.0}/{:02.0} {:02.0}:{:02.0}:{:0width$.n$}",
            ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
        )
    }

    /// The key of the comparison: the whole seconds and a fraction in `[0, 1)`. A
    /// fraction of `1.0`, the largest one that a time can hold, counts as the next whole
    /// second with fraction 0; `i128` keeps that second also above `i64::MAX`. `None`
    /// for a NaN fraction.
    fn compare_key(self) -> Option<(i128, f64)> {
        if self.frac.is_nan() {
            None
        } else if self.frac >= 1.0 {
            Some((i128::from(self.secs) + 1, 0.0))
        } else {
            Some((i128::from(self.secs), self.frac))
        }
    }
}

impl Add<f64> for Time {
    type Output = Time;

    /// Adds `dt` seconds.
    ///
    /// The whole seconds saturate at the `i64` limits. A `dt` that is not finite
    /// gives a time with a NaN fraction.
    fn add(self, dt: f64) -> Time {
        let mut t = self;
        t.frac += dt;
        let tt = math::floor(t.frac);
        t.secs = t.secs.saturating_add(tt as i64);
        t.frac -= tt;
        t
    }
}

impl Sub<f64> for Time {
    type Output = Time;

    /// Subtracts `dt` seconds: `self + (-dt)`. The whole seconds saturate, as in `Add<f64>`.
    fn sub(self, dt: f64) -> Time {
        self + (-dt)
    }
}

impl Sub<Time> for Time {
    type Output = f64;

    /// Difference in seconds.
    fn sub(self, other: Time) -> f64 {
        self.secs.saturating_sub(other.secs) as f64 + self.frac - other.frac
    }
}

impl PartialEq for Time {
    /// Equal when the whole seconds and the fraction are equal, after a fraction of
    /// `1.0` moved into the seconds. Not equal when a fraction is NaN.
    fn eq(&self, other: &Time) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

impl PartialOrd for Time {
    /// Order of the whole seconds, then of the fraction, after a fraction of `1.0`
    /// moved into the seconds. `None` when a fraction is NaN.
    fn partial_cmp(&self, other: &Time) -> Option<Ordering> {
        self.compare_key()?.partial_cmp(&other.compare_key()?)
    }
}

#[cfg(test)]
mod tests;
