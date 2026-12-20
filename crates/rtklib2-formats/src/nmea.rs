//! NMEA 0183 text: the GGA sentence.
//!
//! Port of C `outnmea_gga` (`src/solution.c:1347`) and of the part of C `deg2dms`
//! (`src/rtkcmn.c:2088`) that it uses. Many NTRIP casters need a GGA sentence of the
//! rover position, for example for virtual reference stations.
//!
//! The module uses only `core` and `alloc` items and reads no clock.
//!
//! Known differences from C:
//!
//! - KD-R37-1, geoid. C gives the geoid separation from its geoid model (`geoidh`,
//!   `src/geoid.c:240`). This module has no geoid model: the caller gives the separation in
//!   [`GgaFix::geoid_separation`], and `None` means 0. The altitude of the sentence is
//!   `height - separation`, as in C, so with `None` it is the ellipsoidal height and the
//!   separation field is `0.000`.
//! - KD-R37-2, UTC. C converts GPS time to UTC inside the writer (`gpst2utc`). Here the
//!   caller gives UTC as [`CalendarFields`] ([`GgaFix::utc`]). With `rtklib2-core` use
//!   `Time::gps_to_utc` and `Time::to_calendar`.
//! - KD-R37-3, unit of the arc seconds. C takes the unit `pow(0.1, 7)` of the last digit
//!   (`src/rtkcmn.c:2091`); here it is the constant `1e-7`. The two values can differ in the
//!   last bits of the `f64`. This can change a printed digit only when a value lies on a
//!   rounding edge of the 7th decimal.
//! - KD-R37-4, `None` for hdop and age. C has a fixed HDOP of 1.0 (`dop=1.0`,
//!   `src/solution.c:1350`) and prints 0 for the age of a single solution. Here `hdop: None`
//!   prints 1.0 and `age: None` prints 0.0; a value in the field prints that value.
//! - KD-R37-5, carry of the second. C tests the fraction of its time type against 0.995
//!   (`time.sec>=0.995`, `src/solution.c:1365`). The calendar second of [`GgaFix::utc`] has
//!   lost low bits of that fraction, so the port tests the fraction of the calendar second
//!   against 0.995 minus 2^-47 s (about 7.1e-15 s). It carries a fraction in the 7.1e-15 s
//!   below 0.995 that C does not. Every carry of C is also a carry here.
//! - KD-R37-6, minute 60. C rounds the arc seconds to 7 decimals (1e-7 arc second) and
//!   carries only arc seconds that round to 60 (`deg2dms`, `src/rtkcmn.c:2094-2102`). The
//!   sum `dms[1]+dms[2]/60.0` can still print as `60.0000000` with `%010.7f`
//!   (`src/solution.c:1371-1374`): latitude 48.9999999999 deg gives `4860.0000000`. The
//!   port carries minutes that print as 60 into the degree and gives `4900.0000000`. A
//!   degree of 90 or 180 after the carry prints `9000.0000000` or `18000.0000000`.

use alloc::format;
use alloc::string::String;
use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::CalendarFields;

/// Talker id of the sentence. C: `NMEA_TID`, `src/solution.c:83`.
const TALKER: &str = "GP";

/// HDOP that C prints. C: `dop=1.0`, `src/solution.c:1350`.
const DEFAULT_HDOP: f64 = 1.0;

/// Seconds of a minute. Where the code counts minutes of an hour it is the same number.
const SECONDS_PER_MINUTE: u64 = 60;

/// Hours of a day.
const HOURS_PER_DAY: u64 = 24;

/// A second fraction of this size or more goes to the next whole second. C:
/// `time.sec>=0.995`, `src/solution.c:1365`. The time prints with 2 decimals, so a fraction
/// of 0.995 or more would print as 60.00 seconds.
const SECOND_CARRY: f64 = 0.995;

/// Margin of the carry test (s): 2^-47. C tests the fraction of `gtime_t`
/// (`src/solution.c:1365`); the port gets a calendar second. `Time::to_calendar` adds the
/// fraction to the whole seconds (C `time2epoch`, `src/rtkcmn.c:1657`), and that sum is
/// rounded to the nearest `f64`: for a second below 64 the step of `f64` is at most 2^-47, so the
/// fraction changes by at most 2^-48. A fraction of C that is 0.995 or more thus comes back as
/// 0.995 minus 2^-48 or more, and the margin of 2^-47 holds twice that. Known difference
/// KD-R37-5.
const SECOND_CARRY_MARGIN: f64 = 1.0 / 140_737_488_355_328.0;

/// Unit of the last digit of the arc seconds: the 7 decimals of the minutes. C:
/// `pow(0.1,ndec)` with `ndec` 7, `src/rtkcmn.c:2091`; call with 7 at
/// `src/solution.c:1369-1370`. Known difference KD-R37-3.
const ARC_SECOND_UNIT: f64 = 1e-7;

/// Arc minutes of one degree. Also arc seconds of one arc minute.
const ARC_STEP: f64 = 60.0;

/// Decimals of the arc minutes in the sentence. C: `%010.7f`, `src/solution.c:1371`.
const MINUTE_DECIMALS: usize = 7;

/// The fix that [`gga`] writes.
///
/// Build it with [`GgaFix::new`] and set the other fields by assignment; the struct is
/// `#[non_exhaustive]`, so a struct expression works only in this crate.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct GgaFix {
    /// UTC calendar fields: year, month, day, hour, minute, second (the second with its
    /// fraction). The sentence prints hour, minute and second. A second of 59.995 or more
    /// goes to the next minute, as in C (`src/solution.c:1365`).
    pub utc: CalendarFields,
    /// Geodetic latitude (deg), positive north.
    pub latitude: f64,
    /// Geodetic longitude (deg), positive east.
    pub longitude: f64,
    /// Height above the ellipsoid (m).
    pub height: f64,
    /// Geoid separation (m): height of the geoid above the ellipsoid. `None` means 0
    /// (known difference KD-R37-1).
    pub geoid_separation: Option<f64>,
    /// GPS quality indicator of the sentence, see [`gga_quality`].
    pub quality: u8,
    /// Number of satellites used.
    pub satellites: usize,
    /// HDOP. `None` prints 1.0, as C does (known difference KD-R37-4).
    pub hdop: Option<f64>,
    /// Age of the differential correction (s). `None` prints 0.0.
    pub age: Option<f64>,
    /// Id of the reference station, printed with 4 digits.
    pub station: u16,
}

impl GgaFix {
    /// Makes a fix with `geoid_separation`, `hdop` and `age` `None` and `station` 0. Set
    /// these fields by assignment.
    ///
    /// UTC fields keep their type in the constructor and in assignments:
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_formats::nmea::GgaFix;
    /// GgaFix::new([2000.0, 1.0, 1.0, 0.0, 0.0, 0.0], 0.0, 0.0, 0.0, 1, 0);
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use rtklib2_core::time::CalendarFields;
    /// use rtklib2_formats::nmea::GgaFix;
    /// let utc = CalendarFields::from_raw([2000.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    /// let mut fix = GgaFix::new(utc, 0.0, 0.0, 0.0, 1, 0);
    /// fix.utc = [2000.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    /// ```
    pub fn new(
        utc: CalendarFields,
        latitude: f64,
        longitude: f64,
        height: f64,
        quality: u8,
        satellites: usize,
    ) -> GgaFix {
        GgaFix {
            utc,
            latitude,
            longitude,
            height,
            geoid_separation: None,
            quality,
            satellites,
            hdop: None,
            age: None,
            station: 0,
        }
    }
}

/// The GPS quality indicator of the sentence for a solution status.
///
/// C: table `nmea_solq`, `src/solution.c:98-110`, searched at `src/solution.c:1362-1363`:
/// `Single` 1, `Dgps` 2, `Ppp` 3, `Fix` 4, `Float` 5. The table has no `SOLQ_SBAS`, so `Sbas`
/// gives 0, and so does a status that this version does not know.
pub fn gga_quality(status: SolutionStatus) -> u8 {
    match status {
        SolutionStatus::Single => 1,
        SolutionStatus::Dgps => 2,
        SolutionStatus::Ppp => 3,
        SolutionStatus::Fix => 4,
        SolutionStatus::Float => 5,
        SolutionStatus::Sbas => 0,
        // The enum is `non_exhaustive`: C gives 0 for a status that is not in `nmea_solq`.
        _ => 0,
    }
}

/// Splits a non-negative angle (deg) into whole degrees and arc minutes with 7 decimals.
///
/// C: `deg2dms`, `src/rtkcmn.c:2088-2102`, with `ndec` 7, and the sum `dms[1]+dms[2]/60.0`
/// of `src/solution.c:1373`. A rounding of the arc seconds to 60 goes to the minutes, and 60
/// minutes go to the degrees. The truncation to whole numbers is the C `floor` of a
/// non-negative value. Minutes that print as 60 with 7 decimals go to the degree (known
/// difference KD-R37-6).
fn degrees_minutes(angle: f64) -> (f64, f64) {
    let mut degrees = (angle as u64) as f64;
    let rest = (angle - degrees) * ARC_STEP;
    let mut minutes = (rest as u64) as f64;
    let rest = (rest - minutes) * ARC_STEP;
    let mut seconds = ((rest / ARC_SECOND_UNIT + 0.5) as u64) as f64 * ARC_SECOND_UNIT;
    if seconds >= ARC_STEP {
        seconds = 0.0;
        minutes += 1.0;
        if minutes >= ARC_STEP {
            minutes = 0.0;
            degrees += 1.0;
        }
    }
    let minutes = minutes + seconds / ARC_STEP;
    let printed = format!("{minutes:.MINUTE_DECIMALS$}");
    if printed.parse::<f64>().is_ok_and(|value| value >= ARC_STEP) {
        return (degrees + 1.0, 0.0);
    }
    (degrees, minutes)
}

/// Hour, minute and second of the sentence, with the carry rule of C.
///
/// C: `src/solution.c:1365-1366`. C adds the second to the integer `time` before
/// `time2epoch`, so a carry from 59 s goes through the minute and the hour. The day is not
/// printed, so a carry from 24 h gives hour 0. The carry test has a margin (known difference
/// KD-R37-5).
fn clock(utc: &CalendarFields) -> (u64, u64, f64) {
    let mut hour = utc.hour() as u64;
    let mut minute = utc.minute() as u64;
    let mut whole = utc.second() as u64;
    let mut fraction = utc.second() - whole as f64;
    if fraction >= SECOND_CARRY - SECOND_CARRY_MARGIN {
        whole += 1;
        fraction = 0.0;
    }
    if whole >= SECONDS_PER_MINUTE {
        whole -= SECONDS_PER_MINUTE;
        minute += 1;
        if minute >= SECONDS_PER_MINUTE {
            minute -= SECONDS_PER_MINUTE;
            hour = (hour + 1) % HOURS_PER_DAY;
        }
    }
    (hour, minute, whole as f64 + fraction)
}

/// Adds the check sum and the line end to the sentence body that starts after `$`.
///
/// C: `src/solution.c:1376-1377`: XOR of the bytes between `$` and `*`, `%02X`, CR LF.
fn finish(body: &str) -> String {
    let sum = body.bytes().fold(0u8, |sum, byte| sum ^ byte);
    format!("${body}*{sum:02X}\r\n")
}

/// Writes the GGA sentence of a fix, with check sum and CR LF.
///
/// C: `outnmea_gga`, `src/solution.c:1371-1377`. Fields: time of day of UTC `hhmmss.ss`;
/// latitude `ddmm.mmmmmmm` and its letter; longitude `dddmm.mmmmmmm` and its letter; quality;
/// satellites with 2 digits; HDOP; altitude above the geoid (m) and `M`; geoid separation (m)
/// and `M`; age (s); station id with 4 digits. The hemisphere letters come from the sign of
/// the angles, and the numbers are the absolute values.
///
/// Known differences KD-R37-1 to KD-R37-6: see the module text.
///
/// ```
/// use rtklib2_formats::nmea::{GgaFix, gga};
/// use rtklib2_core::time::CalendarFields;
///
/// let utc = CalendarFields::from_raw([2005.0, 4.0, 1.0, 23.0, 59.0, 47.0]);
/// let mut fix = GgaFix::new(utc, 35.1608, 139.6138, 34.0, 1, 7);
/// fix.age = Some(1.5);
/// let text = gga(&fix);
/// assert!(text.starts_with("$GPGGA,235947.00,"));
/// assert!(text.ends_with("\r\n"));
/// ```
pub fn gga(fix: &GgaFix) -> String {
    let (hour, minute, second) = clock(&fix.utc);
    let (lat_degrees, lat_minutes) = degrees_minutes(fix.latitude.abs());
    let (lon_degrees, lon_minutes) = degrees_minutes(fix.longitude.abs());
    let separation = fix.geoid_separation.unwrap_or(0.0);
    let north = if fix.latitude >= 0.0 { "N" } else { "S" };
    let east = if fix.longitude >= 0.0 { "E" } else { "W" };
    let body = format!(
        "{TALKER}GGA,{hour:02}{minute:02}{second:05.2},\
         {lat_degrees:02.0}{lat_minutes:010.MINUTE_DECIMALS$},{north},\
         {lon_degrees:03.0}{lon_minutes:010.MINUTE_DECIMALS$},{east},{quality},{satellites:02},{hdop:.1},\
         {altitude:.3},M,{separation:.3},M,{age:.1},{station:04}",
        quality = fix.quality,
        satellites = fix.satellites,
        hdop = fix.hdop.unwrap_or(DEFAULT_HDOP),
        altitude = fix.height - separation,
        age = fix.age.unwrap_or(0.0),
        station = fix.station,
    );
    finish(&body)
}

/// Writes the GGA sentence for an epoch without a solution: all 14 fields empty.
///
/// C: `outnmea_gga`, `src/solution.c:1356-1360`, for a solution status of none or below.
pub fn gga_empty() -> String {
    finish(&format!("{TALKER}GGA,,,,,,,,,,,,,,"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(utc_second: f64) -> GgaFix {
        GgaFix::new(
            CalendarFields::from_raw([2005.0, 4.0, 1.0, 12.0, 59.0, utc_second]),
            35.0,
            139.0,
            10.0,
            1,
            7,
        )
    }

    /// Time field of a sentence.
    fn time_field(text: &str) -> &str {
        text.split(',').nth(1).expect("time field")
    }

    /// By hand from `src/solution.c:1357-1359`. The text has the talker, 14 commas, and the check
    /// sum of the bytes between `$` and `*`. By hand: the XOR of `GPGGA` is 0x56, and the 14
    /// commas (0x2C) cancel each other. Information about the shape; the stored C run has no
    /// epoch without a solution.
    #[test]
    fn empty_sentence_has_c_text() {
        assert_eq!(gga_empty(), "$GPGGA,,,,,,,,,,,,,,*56\r\n");
    }

    /// By hand from `src/solution.c:1365` (carry before `time2epoch`) and `1371`
    /// (`%02.0f%02.0f%05.2f`).
    #[test]
    fn second_carry_rule() {
        let below = gga(&fix(59.994));
        assert_eq!(time_field(&below), "125959.99");
        // Far below the margin of KD-R37-5: no carry.
        let just_below = gga(&fix(59.994_999_99));
        assert_eq!(time_field(&just_below), "125959.99");
        // By hand: the fraction is about 1e-10 below 0.995. A margin of 1e-9 would give the
        // threshold 0.995 - 1e-9, which this fraction passes, so it would print 130000.00.
        // The margin 2^-47 (7.1e-15) gives a threshold that it stays below: no carry.
        let tiny_below = gga(&fix(59.994_999_999_9));
        assert_eq!(time_field(&tiny_below), "125959.99");
        let edge = gga(&fix(59.995));
        assert_eq!(time_field(&edge), "130000.00");
        // A carry goes through the day end: the hour is 0.
        let mut late = fix(59.996);
        let mut utc = late.utc.into_array();
        utc[3] = 23.0;
        late.utc = CalendarFields::from_raw(utc);
        assert_eq!(time_field(&gga(&late)), "000000.00");
        // A fraction of 0.995 inside a minute goes to the next second.
        let middle = gga(&fix(30.996));
        assert_eq!(time_field(&middle), "125931.00");
    }

    /// Southern and western angles print as absolute values with the letters `S` and `W`. By
    /// hand from `src/solution.c:1373-1374`: 35.5 deg is 35 deg 30 min, 139.25 deg is 139 deg
    /// 15 min. Check sum by the XOR rule, written out here with an independent fold.
    #[test]
    fn southern_and_western_values() {
        let mut south_west = fix(0.0);
        south_west.latitude = -35.5;
        south_west.longitude = -139.25;
        let text = gga(&south_west);
        assert!(
            text.starts_with(concat!(
                "$GPGGA,125900.00,3530.0000000,S,13915.0000000,W,",
                "1,07,1.0,10.000,M,0.000,M,0.0,0000*"
            )),
            "{text}"
        );
        let star = text.find('*').expect("star");
        let sum = text[1..star].bytes().fold(0u8, |sum, byte| sum ^ byte);
        assert_eq!(&text[star + 1..], format!("{sum:02X}\r\n"));
        // Zero is north and east, as `pos[0]>=0` in C.
        let mut zero = fix(0.0);
        zero.latitude = 0.0;
        zero.longitude = 0.0;
        assert!(gga(&zero).contains(",0000.0000000,N,00000.0000000,E,"));
    }

    /// By hand from `src/rtkcmn.c:2092-2101`: arc seconds that round to 60 go to the minute,
    /// and 60 minutes go to the degree. The case is 10 deg 59 min 59.99999996 s: C prints
    /// `1100.0000000`. Without the carry block the minutes are 60.0, and the check of
    /// KD-R37-6 gives the same text, so no text of `gga` shows that block. A carry of the
    /// seconds into a minute below 59 prints the same text with and without the block.
    #[test]
    fn minute_and_degree_carry() {
        let almost_degree = 10.0 + 59.0 / 60.0 + 59.999_999_96 / 3600.0;
        let text = gga(&GgaFix::new(
            CalendarFields::from_raw([2005.0, 4.0, 1.0, 0.0, 0.0, 0.0]),
            almost_degree,
            0.0,
            0.0,
            1,
            1,
        ));
        assert!(text.contains(",1100.0000000,N,"), "{text}");
    }

    /// A minute that prints as 60 goes to the degree. By hand; no C result: C prints
    /// `4860.0000000` for 48.9999999999 deg (`src/solution.c:1371-1374`). Below the edge
    /// the text of C stays.
    #[test]
    fn minute_that_prints_as_60_goes_to_the_degree() {
        let text_of = |lat: f64, lon: f64| {
            gga(&GgaFix::new(
                CalendarFields::from_raw([2005.0, 4.0, 1.0, 0.0, 0.0, 0.0]),
                lat,
                lon,
                0.0,
                1,
                1,
            ))
        };
        let text = text_of(48.999_999_999_9, 179.999_999_999_9);
        assert!(text.contains(",4900.0000000,N,18000.0000000,E,"), "{text}");
        let text = text_of(-0.999_999_999_9, -0.999_999_999_9);
        assert!(text.contains(",0100.0000000,S,00100.0000000,W,"), "{text}");
        let text = text_of(89.999_999_999_9, 0.0);
        assert!(text.contains(",9000.0000000,N,00000.0000000,E,"), "{text}");
        let text = text_of(48.999_999_98, 0.0);
        assert!(text.contains(",4859.9999988,N,"), "{text}");
    }

    /// The minutes of `degrees_minutes` print below 60 and stay near the angle, for angles
    /// just below a whole degree. By hand; no C result for the carried cases.
    #[test]
    fn degrees_minutes_keep_minutes_below_60() {
        let mut carries = 0;
        for whole in [0.0, 1.0, 48.0, 89.0, 179.0] {
            let mut x = 2e-11;
            while x < 1e-5 {
                let angle = whole + 1.0 - x;
                let (degrees, minutes) = degrees_minutes(angle);
                let printed: f64 = format!("{minutes:.MINUTE_DECIMALS$}").parse().unwrap();
                assert!(printed < ARC_STEP, "angle {angle}");
                let back = degrees + printed / ARC_STEP;
                let tolerance = 0.5e-7 / 60.0 + 0.5e-7 / 3600.0 + 1e-12;
                assert!((back - angle).abs() <= tolerance, "angle {angle}");
                if degrees == whole + 1.0 {
                    carries += 1;
                }
                x *= 1.25;
            }
        }
        assert!(carries > 0);
    }

    /// Altitude is height minus separation; the separation field is the separation;
    /// `hdop`, `age` and `station` print as set. By hand from the format of
    /// `src/solution.c:1371-1375`.
    #[test]
    fn optional_fields_print() {
        let mut full = fix(0.0);
        full.height = 100.0;
        full.geoid_separation = Some(36.478);
        full.hdop = Some(0.94);
        full.age = Some(2.26);
        full.station = 7;
        let text = gga(&full);
        assert!(
            text.contains(",1,07,0.9,63.522,M,36.478,M,2.3,0007*"),
            "{text}"
        );
    }

    /// By hand from table `nmea_solq`, `src/solution.c:98-110`, and the search at lines
    /// 1362-1363; the `SOLQ_` numbers are at `src/rtklib.h:408-415`.
    #[test]
    fn quality_rows_of_nmea_solq() {
        assert_eq!(gga_quality(SolutionStatus::Single), 1);
        assert_eq!(gga_quality(SolutionStatus::Dgps), 2);
        assert_eq!(gga_quality(SolutionStatus::Ppp), 3);
        assert_eq!(gga_quality(SolutionStatus::Fix), 4);
        assert_eq!(gga_quality(SolutionStatus::Float), 5);
        assert_eq!(gga_quality(SolutionStatus::Sbas), 0);
    }
}
