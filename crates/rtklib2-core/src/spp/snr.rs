// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The signal strength (C/N0) terms of the SPP and RTK engines: the weight term and the
//! SNR mask.

use crate::error::Error;
use crate::math;

/// Base of the signal strength term (decibel definition).
const SNR_BASE: f64 = 10.0;

/// Exponent factor per dB of the signal strength term (decibel definition).
const SNR_EXPONENT: f64 = 0.1;

/// Number of frequency indexes of an SNR mask table: one for each of the RTKLIB-EX options
/// `pos1-snrmask_L1`, `_L2`, `_L5` and `_L6`.
const MASK_FREQUENCIES: usize = 4;

/// Number of elevation levels of an SNR mask, one each 10 degrees. RTKLIB-EX value.
const MASK_LEVELS: usize = 9;

/// Elevation of the first level of an SNR mask (deg). RTKLIB-EX value.
const MASK_FIRST_ELEVATION_DEG: f64 = 5.0;

/// Elevation between two levels of an SNR mask (deg). RTKLIB-EX value.
const MASK_ELEVATION_STEP_DEG: f64 = 10.0;

/// An SNR mask: the smallest signal strength (C/N0) of a measurement, by frequency index
/// and elevation, RTKLIB-EX options `pos1-snrmask_L1` to `pos1-snrmask_L6`.
///
/// The table has 4 frequency indexes and 9 levels (dB-Hz), for the elevations 5, 15, and
/// so on to 85 degrees. Between two elevations the level is interpolated linearly; below
/// 5 degrees it is the first level and from 85 degrees the last one. A signal strength
/// below the level is rejected, an equal one passes. A level of 0 rejects nothing, and
/// the default table is all 0, as in RTKLIB-EX.
///
/// ```
/// use rtklib2_core::spp::SnrMask;
///
/// let mut levels = [[0.0; 9]; 4];
/// levels[0] = [35.0; 9];
/// let mask = SnrMask::try_new(levels)?;
/// assert!(mask.rejects(0, 30.0_f64.to_radians(), 34.0));
/// assert!(!mask.rejects(0, 30.0_f64.to_radians(), 35.0));
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnrMask {
    /// The levels (dB-Hz) of each frequency index; every value is finite.
    levels: [[f64; MASK_LEVELS]; MASK_FREQUENCIES],
}

impl SnrMask {
    /// A mask of `levels` (dB-Hz): one row of 9 levels for each of the 4 frequency
    /// indexes, see [`SnrMask`].
    ///
    /// Gives [`Error::InvalidOptions`] when a level is not finite (known difference K15
    /// of the module documentation of `rtklib2_core::rtk`).
    pub fn try_new(levels: [[f64; 9]; 4]) -> Result<SnrMask, Error> {
        if levels.iter().flatten().all(|level| level.is_finite()) {
            Ok(SnrMask { levels })
        } else {
            Err(Error::InvalidOptions)
        }
    }

    /// The levels (dB-Hz), by frequency index and elevation.
    pub fn levels(&self) -> [[f64; 9]; 4] {
        self.levels
    }

    /// Tests if the mask rejects a measurement: `snr` (dB-Hz) is below the level of
    /// `elevation` (rad) for the frequency index `frequency_index` (0 is the first
    /// frequency). An index without levels rejects nothing.
    pub fn rejects(&self, frequency_index: usize, elevation: f64, snr: f64) -> bool {
        let Some(levels) = self.levels.get(frequency_index) else {
            return false;
        };
        // the place of the elevation on the level scale: 1.0 at the first level
        let scaled = (elevation.to_degrees() + MASK_FIRST_ELEVATION_DEG) / MASK_ELEVATION_STEP_DEG;
        let step = math::floor(scaled);
        let fraction = scaled - step;
        let step = step as usize;
        let level = if step < 1 {
            levels[0]
        } else if step >= MASK_LEVELS {
            levels[MASK_LEVELS - 1]
        } else {
            (1.0 - fraction) * levels[step - 1] + fraction * levels[step]
        };
        snr < level
    }
}

/// The factor `10^(0.1*max(snr_max - snr, 0))` of the signal strength weight, the one
/// formula of the SPP and the RTK variance.
///
/// `snr_max` and `snr` are in dB-Hz; `snr` is the 32-bit value, 0.0 when a record has
/// none. A difference that is not a number counts as 0.
pub(crate) fn power_term(snr_max: f64, snr: f32) -> f64 {
    let difference = snr_max - f64::from(snr);
    let difference = if difference >= 0.0 { difference } else { 0.0 };
    math::powf(SNR_BASE, SNR_EXPONENT * difference)
}
