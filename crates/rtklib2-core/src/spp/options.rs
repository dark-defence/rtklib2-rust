// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use crate::sat::System;
use alloc::vec;
use alloc::vec::Vec;

/// Default elevation mask of RTKLIB-EX: 15 degrees.
const DEFAULT_ELEVATION_MASK_DEG: f64 = 15.0;

/// Default constant part of the phase error (m). RTKLIB-EX value.
const DEFAULT_PHASE_ERROR: f64 = 0.003;

/// Default elevation part of the phase error (m). RTKLIB-EX value.
const DEFAULT_PHASE_ERROR_ELEVATION: f64 = 0.003;

/// Default code to phase error ratio. RTKLIB-EX value.
const DEFAULT_ERROR_RATIO: f64 = 300.0;

/// Default SNR at and above which the SNR term is smallest (dB-Hz). RTKLIB-EX value.
const DEFAULT_SNR_MAX: f64 = 52.0;

/// Default factor of the SNR error term (m): off. RTKLIB-EX value.
const DEFAULT_SNR_ERROR: f64 = 0.0;

/// Options of the single point positioning.
///
/// The struct is `non_exhaustive`: start from [`SppOptions::default`] and set the
/// fields.
///
/// ```
/// use rtklib2_core::sat::System;
/// use rtklib2_core::spp::SppOptions;
///
/// let mut options = SppOptions::default();
/// options.elevation_mask = 10.0_f64.to_radians();
/// options.systems = vec![System::Gps, System::Galileo];
/// // Weight by signal strength: a weak signal gets a larger variance.
/// options.snr_error = 0.003;
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SppOptions {
    /// Elevation mask (rad): satellites below it are not used. Default: 15 degrees.
    pub elevation_mask: f64,
    /// The systems whose satellites are used. Default: GPS, GLONASS, Galileo and BeiDou.
    ///
    /// Records of other systems are dropped before the solution, as `rnx2rtkp` does. The
    /// order and repeated entries have no meaning. With `System::Sbas` an SBAS satellite is used
    /// when the store holds an SBAS record for its time (see [`Navigation::select_sbas`]): its
    /// pseudorange has no group delay and it uses the receiver clock of GPS. Without GPS in the
    /// list the clock of GPS is not estimated: see [`Solution::time_offsets`].
    ///
    /// [`Navigation::select_sbas`]: crate::ephemeris::Navigation::select_sbas
    /// [`Solution::time_offsets`]: crate::spp::Solution::time_offsets
    pub systems: Vec<System>,
    /// Receiver autonomous integrity monitoring, fault detection and exclusion (the option
    /// `pos1-posopt5` of RTKLIB-EX). Default: `false`.
    ///
    /// It runs only when the first solve of an epoch fails and the epoch has 6 or more
    /// records of [`SppOptions::systems`] (records without a satellite state count): see
    /// [`Spp::solve`]. A large chi-square value does not start it (RTKLIB-EX only writes a
    /// warning).
    ///
    /// [`Spp::solve`]: crate::spp::Spp::solve
    pub raim: bool,
    /// Constant part of the phase error (m), RTKLIB-EX option `stats-errphase`.
    /// Default: 0.003.
    ///
    /// The variance of a pseudorange is, in this order: `phase_error^2 +
    /// phase_error_elevation^2 / sin(el)`, plus the SNR term when
    /// [`SppOptions::snr_error`] is above 0, times [`SppOptions::error_ratio`] squared,
    /// times the square of the factor of the satellite system. An elevation below
    /// 5 degrees counts as 5 degrees.
    ///
    /// The options are not checked. A value that is not finite gives
    /// [`Error::SingularMatrix`](crate::Error::SingularMatrix) (the same holds for the
    /// other error terms and the ratio).
    pub phase_error: f64,
    /// Elevation part of the phase error (m), RTKLIB-EX option `stats-errphaseel`.
    /// Default: 0.003. See [`SppOptions::phase_error`].
    pub phase_error_elevation: f64,
    /// Code to phase error ratio (no unit), RTKLIB-EX option `stats-eratio1`.
    /// Default: 300. It scales the sum of the error terms, also the SNR term. See
    /// [`SppOptions::phase_error`].
    pub error_ratio: f64,
    /// SNR (dB-Hz) at and above which the SNR term has its smallest value,
    /// RTKLIB-EX option `stats-snrmax`. Default: 52. It acts only when
    /// [`SppOptions::snr_error`] is above 0. A value that is not a number counts as 0
    /// for the difference to the SNR.
    pub snr_max: f64,
    /// Factor of the SNR error term (m), RTKLIB-EX option `stats-errsnr`. Default: 0,
    /// which turns the term off; a value below 0 or not a number turns it off too.
    ///
    /// Above 0, the variance gets `snr_error^2 * 10^(0.1 * max(snr_max - snr, 0))`,
    /// where `snr` (dB-Hz) is the signal strength of the first frequency of the record
    /// as a 32-bit value, and 0 when the record has none. A weak or missing signal
    /// strength gives a large variance.
    pub snr_error: f64,
}

impl Default for SppOptions {
    /// The defaults of `rnx2rtkp`: an elevation mask of 15 degrees and the systems GPS,
    /// GLONASS, Galileo and BeiDou, with RAIM off and no signal strength weight.
    fn default() -> SppOptions {
        SppOptions {
            elevation_mask: DEFAULT_ELEVATION_MASK_DEG.to_radians(),
            systems: vec![
                System::Gps,
                System::Glonass,
                System::Galileo,
                System::BeiDou,
            ],
            raim: false,
            phase_error: DEFAULT_PHASE_ERROR,
            phase_error_elevation: DEFAULT_PHASE_ERROR_ELEVATION,
            error_ratio: DEFAULT_ERROR_RATIO,
            snr_max: DEFAULT_SNR_MAX,
            snr_error: DEFAULT_SNR_ERROR,
        }
    }
}
