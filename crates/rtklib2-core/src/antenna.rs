//! Model of a receiver antenna: the correction of a range from the phase center offset,
//! the antenna delta and the phase center variation.
//!
//! The vectors are in the local east, north, up frame of the station (m). The offset
//! and the variation belong to one antenna type and one frequency slot; the delta goes
//! from the station mark to the antenna reference point. The variation depends on the
//! zenith angle only: there are no values that depend on the azimuth.
//!
//! The definitions of the offset and the variation are those of the ANTEX format
//! (format description ANTEX 1.4): range = distance to the mean phase center plus variation.
//!
//! ```
//! use rtklib2_core::antenna::{PhaseCenter, ReceiverAntenna, VARIATION_VALUES};
//! use rtklib2_core::coord::EnuVector;
//!
//! let antenna = ReceiverAntenna {
//!     delta: EnuVector::try_new(0.0, 0.0, 1.5)?,
//!     phase_centers: vec![PhaseCenter {
//!         slot: 0,
//!         offset: EnuVector::try_new(0.0, 0.0, 0.09)?,
//!         variation: [0.0; VARIATION_VALUES],
//!     }],
//! };
//! // A satellite at the zenith: the antenna is above the mark, so the range is shorter.
//! let corrections = antenna.range_corrections(0.0, 90_f64.to_radians(), true);
//! assert!((corrections[0] + 1.59).abs() < 1e-12);
//! assert!((corrections[1] + 1.5).abs() < 1e-12);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

use crate::coord::EnuVector;
use crate::math;
use crate::rtk::MAX_FREQUENCIES;
use alloc::vec::Vec;

/// Number of values of the phase center variation: the zenith angles 0, 5, ... 90 degrees.
pub const VARIATION_VALUES: usize = 19;

/// Step of the zenith angle between two values of the variation (degrees).
pub const VARIATION_STEP_DEG: f64 = 5.0;

/// Zenith angle of the horizon (degrees): zenith angle plus elevation.
const RIGHT_ANGLE_DEG: f64 = 90.0;

/// Phase center of a receiver antenna for one frequency slot.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseCenter {
    /// Frequency slot as in [`ObsEpoch`](crate::obs::ObsEpoch): 0 L1, 1 L2, 2 L5.
    pub slot: usize,
    /// Offset from the antenna reference point to the mean phase center (m).
    pub offset: EnuVector,
    /// Variation of the phase center (m) at the zenith angles 0, 5, ... 90 degrees.
    pub variation: [f64; VARIATION_VALUES],
}

/// Antenna of one receiver. The default has no correction.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceiverAntenna {
    /// Vector from the station mark to the antenna reference point (m).
    pub delta: EnuVector,
    /// Phase center of each calibrated slot. Of two entries of one slot the first one
    /// counts.
    pub phase_centers: Vec<PhaseCenter>,
}

impl Default for ReceiverAntenna {
    fn default() -> Self {
        Self {
            delta: EnuVector::from_raw([0.0; 3]),
            phase_centers: Vec::new(),
        }
    }
}

impl ReceiverAntenna {
    /// Range correction of each frequency slot (m), four values for the slots 0 to 3.
    /// Add it to the computed range of a phase or a code.
    ///
    /// `azimuth` and `elevation` of the satellite are in radians. With `variation`
    /// false the phase center variation is left out. A slot with no entry in
    /// [`Self::phase_centers`] gets the delta only. The variation is linear between
    /// the values of 5 degrees; from the zenith angle 90 degrees on the last value
    /// holds. An elevation above 90 degrees is not expected.
    ///
    /// Numbers that are not finite are not checked: they can give a result that is not
    /// finite.
    pub fn range_corrections(
        &self,
        azimuth: f64,
        elevation: f64,
        variation: bool,
    ) -> [f64; MAX_FREQUENCIES] {
        let mut corrections = [0.0; MAX_FREQUENCIES];
        if self.phase_centers.is_empty() && self.delta.as_array() == &[0.0; 3] {
            return corrections;
        }
        let cos_elevation = math::cos(elevation);
        let line_of_sight = [
            math::sin(azimuth) * cos_elevation,
            math::cos(azimuth) * cos_elevation,
            math::sin(elevation),
        ];
        let zenith_deg = RIGHT_ANGLE_DEG - elevation.to_degrees();
        for (slot, correction) in corrections.iter_mut().enumerate() {
            let center = self.phase_centers.iter().find(|center| center.slot == slot);
            let offset = center.map_or([0.0; 3], |center| center.offset.into_array());
            let [east, north, up] = self.delta.into_array();
            let total = [offset[0] + east, offset[1] + north, offset[2] + up];
            *correction = -(total[0] * line_of_sight[0]
                + total[1] * line_of_sight[1]
                + total[2] * line_of_sight[2]);
            if variation && let Some(center) = center {
                *correction += interpolate(zenith_deg, &center.variation);
            }
        }
        corrections
    }
}

/// Variation (m) at a zenith angle (degrees), linear between the values of each step.
fn interpolate(zenith_deg: f64, variation: &[f64; VARIATION_VALUES]) -> f64 {
    let position = zenith_deg / VARIATION_STEP_DEG;
    // Truncates toward zero: a position in (-1, 0) is in the first interval.
    let index = position as i64;
    let [first, .., last] = *variation;
    let Ok(index) = usize::try_from(index) else {
        return first;
    };
    match variation.get(index..).and_then(|rest| rest.get(..2)) {
        Some(&[low, high]) => {
            low * (1.0 - position + index as f64) + high * (position - index as f64)
        }
        _ => last,
    }
}
