//! What a solution says about its own error in the horizontal plane: the deviations that
//! give an ellipse, or the radius that a receiver reports. It is no test against a known
//! place. It has no drawing code.

use rtklib2_core::coord::{
    EcefPosition, covariance_roots, covariance_to_ecef, covariance_to_enu, ecef_to_geodetic,
};
use rtklib2_formats::pos::{PosDeviations, PosPosition};

#[cfg(test)]
mod tests;

/// The factor from a standard deviation to the half axis of the ellipse that holds 95 %
/// of the positions, when the deviations are right and the errors are normal in two
/// dimensions: the root of 5.991, the 95 % point of the chi-square distribution with 2
/// degrees of freedom (NIST/SEMATECH e-Handbook of Statistical Methods, 1.3.6.7.4).
const AXIS_FACTOR_95: f64 = 2.447746830680816;

/// The estimate of one point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Estimate {
    /// The source gives none.
    #[default]
    None,
    /// Standard deviations east and north, and the root of the covariance of east and
    /// north with its sign, in m, as the columns of a solution file have them.
    Ellipse { east: f32, north: f32, cross: f32 },
    /// The horizontal accuracy that a receiver reports, in m. Its maker names no share of
    /// the positions that it holds.
    Reported(f32),
}

/// An ellipse: its half axes (m) and the direction of the long one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Axes {
    pub(crate) major_m: f64,
    pub(crate) minor_m: f64,
    /// From east to north.
    pub(crate) angle_rad: f64,
}

impl Estimate {
    /// The ellipse of the deviations `east`, `north` and `cross` (m); [`Estimate::None`]
    /// when they give none.
    pub(crate) fn ellipse(east: f64, north: f64, cross: f64) -> Estimate {
        match axes(east, north, cross) {
            Some(_) => Estimate::Ellipse {
                east: east as f32,
                north: north as f32,
                cross: cross as f32,
            },
            None => Estimate::None,
        }
    }

    /// The estimate of a line of a solution file, whose position is `ecef` (m), in the
    /// east and north of that place. A line without deviation columns has none. Columns
    /// in degrees are east and north already. Earth-fixed columns are turned at the place,
    /// and those of a vector from a base station are east and north of the station and
    /// are turned from there.
    pub(crate) fn of_line(
        position: &PosPosition,
        ecef: [f64; 3],
        deviations: Option<PosDeviations>,
    ) -> Estimate {
        let Some(deviations) = deviations else {
            return Estimate::None;
        };
        let here = || ecef_to_geodetic(&EcefPosition::from_raw(ecef));
        let turned = match position {
            PosPosition::Geodetic(_) | PosPosition::AboveGeoid { .. } => {
                let [east, north, _] = deviations.axes;
                let [cross, ..] = deviations.cross.unwrap_or_default();
                return Estimate::ellipse(east, north, cross);
            }
            PosPosition::Ecef(_) => deviations.covariance(),
            PosPosition::Baseline {
                base: Some(base), ..
            } => covariance_to_ecef(&ecef_to_geodetic(base), &deviations.covariance()),
            // With no base station there is no place to turn at.
            PosPosition::Baseline { base: None, .. } => return Estimate::None,
        };
        let ([east, north, _], [cross, ..]) =
            covariance_roots(&covariance_to_enu(&here(), &turned));
        Estimate::ellipse(east, north, cross)
    }

    /// The reported radius `radius_m`; [`Estimate::None`] when it is no length above 0.
    pub(crate) fn reported(radius_m: f64) -> Estimate {
        if radius_m.is_finite() && radius_m > 0.0 {
            Estimate::Reported(radius_m as f32)
        } else {
            Estimate::None
        }
    }

    /// The ellipse that holds 95 % of the positions; `None` for no estimate and for a
    /// reported radius.
    pub(crate) fn axes(self) -> Option<Axes> {
        match self {
            Estimate::Ellipse { east, north, cross } => {
                axes(f64::from(east), f64::from(north), f64::from(cross))
            }
            Estimate::None | Estimate::Reported(_) => None,
        }
    }
}

/// The 95 % ellipse of the deviations `east`, `north` and `cross` (m); `None` when a
/// value is not finite, `east` or `north` is negative, or both are 0. A short half axis
/// is 0 when the printed values give a negative one by rounding.
fn axes(east: f64, north: f64, cross: f64) -> Option<Axes> {
    let finite = east.is_finite() && north.is_finite() && cross.is_finite();
    if !finite || east < 0.0 || north < 0.0 || (east == 0.0 && north == 0.0) {
        return None;
    }
    let (a, b, c) = (east * east, north * north, cross * cross.abs());
    let (mean, half) = ((a + b) / 2.0, ((a - b) / 2.0).hypot(c));
    Some(Axes {
        major_m: AXIS_FACTOR_95 * (mean + half).sqrt(),
        minor_m: AXIS_FACTOR_95 * (mean - half).max(0.0).sqrt(),
        angle_rad: (2.0 * c).atan2(a - b) / 2.0,
    })
}
