// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Split of an angle into degrees, arc minutes and arc seconds, for the texts that
//! print an angle in these parts.

/// Arc minutes of one degree. Also arc seconds of one arc minute.
pub(crate) const SEXAGESIMAL_STEP: f64 = 60.0;

/// An angle in parts. The parts are not negative; the sign stands apart, so that an
/// angle between -1 and 0 degrees keeps it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Angle {
    /// The angle is below zero.
    pub(crate) negative: bool,
    /// Whole degrees.
    pub(crate) degrees: f64,
    /// Whole arc minutes, below 60.
    pub(crate) minutes: f64,
    /// Arc seconds, rounded to `second_unit`, below 60.
    pub(crate) seconds: f64,
}

/// The parts of `angle_deg` (deg), with the arc seconds rounded half up to a multiple of
/// `second_unit`. Arc seconds that round to 60 go to the minutes, and 60 minutes go to
/// the degrees.
///
/// The whole parts are cut off as `u64`, which is the floor for every finite angle below
/// 2^64 degrees. An angle that is not finite gives no meaningful parts.
pub(crate) fn split(angle_deg: f64, second_unit: f64) -> Angle {
    let whole = |value: f64| (value as u64) as f64;
    let angle = angle_deg.abs();
    let mut degrees = whole(angle);
    let rest = (angle - degrees) * SEXAGESIMAL_STEP;
    let mut minutes = whole(rest);
    let rest = (rest - minutes) * SEXAGESIMAL_STEP;
    let mut seconds = whole(rest / second_unit + 0.5) * second_unit;
    if seconds >= SEXAGESIMAL_STEP {
        seconds = 0.0;
        minutes += 1.0;
        if minutes >= SEXAGESIMAL_STEP {
            minutes = 0.0;
            degrees += 1.0;
        }
    }
    Angle {
        negative: angle_deg < 0.0,
        degrees,
        minutes,
        seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Units of the arc seconds: 5 and 7 decimals.
    const UNIT_5: f64 = 1e-5;
    const UNIT_7: f64 = 1e-7;

    fn parts(angle: f64, unit: f64) -> (bool, f64, f64, f64) {
        let a = split(angle, unit);
        (a.negative, a.degrees, a.minutes, a.seconds)
    }

    /// Worked by hand: 10 deg 30 min 59.999996 s. With 5 decimals the seconds round to
    /// 60 and go to the next minute; with 7 decimals they stay.
    #[test]
    fn seconds_that_round_to_60_go_to_the_minute() {
        let angle = 10.0 + 30.0 / 60.0 + 59.999_996 / 3600.0;
        assert_eq!(parts(angle, UNIT_5), (false, 10.0, 31.0, 0.0));
        let (_, degrees, minutes, seconds) = parts(angle, UNIT_7);
        assert_eq!((degrees, minutes), (10.0, 30.0));
        assert!((seconds - 59.999_996).abs() < UNIT_7, "{seconds}");
    }

    /// Worked by hand: at minute 59 the carry goes on to the next degree. An angle of
    /// -0.5 degrees is 0 deg 30 min with the minus sign.
    #[test]
    fn minute_60_goes_to_the_degree_and_minus_zero_stays_negative() {
        let angle = 10.0 + 59.0 / 60.0 + 59.999_996 / 3600.0;
        assert_eq!(parts(angle, UNIT_5), (false, 11.0, 0.0, 0.0));
        assert_eq!(parts(-0.5, UNIT_5), (true, 0.0, 30.0, 0.0));
    }
}
