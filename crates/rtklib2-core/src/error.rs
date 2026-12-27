use core::fmt;

/// Error of the crate `rtklib2-core`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// A calendar time or a GPS week time is outside the valid range.
    InvalidTime,
    /// A finite geodetic angle is outside its valid range.
    InvalidCoordinate,
    /// A satellite system, PRN number or satellite id is not valid.
    InvalidSatellite,
    /// The epoch has no observation of a satellite that the engine uses: its system is in
    /// the options and it is not excluded.
    NoObservations,
    /// Too few satellites are usable: fewer than 3 plus one clock state for each system
    /// group with a used satellite (GPS and SBAS are one group). `used` is the number of
    /// satellites that the last iteration used.
    TooFewSatellites {
        /// Number of satellites that the last iteration used.
        used: usize,
    },
    /// A matrix cannot be inverted: the normal matrix of a least squares problem, or the
    /// transformation of [`lambda`](crate::lambda). In [`rtk`](crate::rtk), also the
    /// matrix of a measurement update that is not positive definite, or a gain that is not
    /// finite.
    SingularMatrix,
    /// An iteration or a search did not end within its limit, or a search found fewer
    /// results than asked.
    NotConverged,
    /// The solution has a bad satellite geometry: the GDOP is not above 0 or is
    /// above the limit. `gdop` is `None` when the GDOP cannot be computed.
    BadGeometry {
        /// The GDOP of the used satellites.
        gdop: Option<f64>,
    },
    /// An option of the RTK engine is not valid: for example the number of frequencies is
    /// not 1 to 4, the number of iterations is 0, or a number is not finite or is negative
    /// where it must not be. Also a level of an SNR mask that is not finite
    /// ([`SnrMask::try_new`](crate::spp::SnrMask::try_new)). RTKLIB-EX does not check
    /// these values (known difference K15 of the module documentation of
    /// `rtklib2_core::rtk`).
    InvalidOptions,
    /// The base station has no observation for the epoch.
    NoBaseObservations,
    /// The base station position is not known.
    BasePositionUnknown,
    /// The rover position is not known: the position of the rover states is near the
    /// centre of the earth, or the fixed mode of the RTK engine has no rover position.
    RoverPositionUnknown,
    /// The base observations are too old or too new. `age` is the time difference in s.
    AgeOfDifferential {
        /// Time difference between the rover and the base epoch (s). With the option
        /// [`interpolate_base`](crate::rtk::RtkOptions::interpolate_base) it is the value
        /// of the interpolation.
        age: f64,
    },
    /// Rover and base have no satellite in common.
    NoCommonSatellites,
    /// Fewer than 4 double differences, without the row of the baseline length constraint
    /// (known difference KD-RK12 of the module documentation of `rtklib2_core::rtk`).
    TooFewDoubleDifferences {
        /// Number of double differences (RTKLIB-EX also counts the baseline length row,
        /// known difference KD-RK12).
        count: usize,
    },
    /// A value of the input or of the result is not finite (NaN or infinity).
    /// [`Rtk::solve`](crate::rtk::Rtk::solve) gives it and keeps the state of before the
    /// call (known difference D20 of `rtklib2_core::rtk`).
    NotFinite,
    /// The size of an input is not valid: no value, no result asked for, or a matrix that
    /// is not square or does not fit the vector.
    InvalidSize,
    /// A matrix that must be positive definite, such as a covariance, is not.
    NotPositiveDefinite,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidTime => f.write_str("invalid time"),
            Error::InvalidCoordinate => f.write_str("invalid coordinate"),
            Error::InvalidSatellite => f.write_str("invalid satellite"),
            Error::NoObservations => f.write_str("no observations"),
            Error::TooFewSatellites { used } => {
                write!(f, "too few satellites: {used} used")
            }
            Error::SingularMatrix => f.write_str("singular matrix"),
            Error::NotConverged => f.write_str("iteration did not converge"),
            Error::BadGeometry { gdop: Some(gdop) } => {
                write!(f, "bad satellite geometry: GDOP {gdop:.1}")
            }
            Error::BadGeometry { gdop: None } => {
                f.write_str("bad satellite geometry: GDOP not available")
            }
            Error::InvalidOptions => f.write_str("invalid options"),
            Error::NoBaseObservations => f.write_str("no base station observation data"),
            Error::BasePositionUnknown => f.write_str("base station position is not known"),
            Error::RoverPositionUnknown => f.write_str("rover position is not known"),
            Error::AgeOfDifferential { age } => {
                write!(f, "age of differential error: {age:.1} s")
            }
            Error::NoCommonSatellites => f.write_str("no common satellite"),
            Error::TooFewDoubleDifferences { count } => {
                write!(f, "not enough double differences: {count}")
            }
            Error::NotFinite => f.write_str("value is not finite"),
            Error::InvalidSize => f.write_str("invalid size"),
            Error::NotPositiveDefinite => f.write_str("matrix is not positive definite"),
        }
    }
}

impl core::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn coordinate_error_has_distinct_text() {
        assert_eq!(Error::InvalidCoordinate.to_string(), "invalid coordinate");
        assert_eq!(Error::NotFinite.to_string(), "value is not finite");
        assert_ne!(Error::InvalidCoordinate, Error::NotFinite);
    }

    #[test]
    fn the_matrix_errors_have_a_text() {
        assert_eq!(Error::InvalidSize.to_string(), "invalid size");
        assert_eq!(
            Error::NotPositiveDefinite.to_string(),
            "matrix is not positive definite"
        );
    }

    /// The text of each variant that the RTK engine adds.
    #[test]
    fn the_rtk_errors_have_a_text() {
        assert_eq!(Error::InvalidOptions.to_string(), "invalid options");
        assert_eq!(
            Error::NoBaseObservations.to_string(),
            "no base station observation data"
        );
        assert_eq!(
            Error::BasePositionUnknown.to_string(),
            "base station position is not known"
        );
        assert_eq!(
            Error::RoverPositionUnknown.to_string(),
            "rover position is not known"
        );
        assert_eq!(
            Error::AgeOfDifferential { age: 31.25 }.to_string(),
            "age of differential error: 31.2 s"
        );
        assert_eq!(Error::NoCommonSatellites.to_string(), "no common satellite");
        assert_eq!(
            Error::TooFewDoubleDifferences { count: 3 }.to_string(),
            "not enough double differences: 3"
        );
        assert_eq!(Error::NotFinite.to_string(), "value is not finite");
    }
}
