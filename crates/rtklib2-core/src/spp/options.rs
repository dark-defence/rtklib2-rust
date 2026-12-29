// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::snr::SnrMask;
use crate::ephemeris::EphemerisSource;
use crate::sat::{Satellite, System};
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

/// Default factor of the receiver error term: off. RTKLIB-EX value.
const DEFAULT_RECEIVER_ERROR: f64 = 0.0;

/// Default standard deviation of a Doppler measurement (Hz). RTKLIB-EX value.
const DEFAULT_DOPPLER_ERROR: f64 = 1.0;

/// The values of the broadcast ionosphere model of the single point solution (RTKLIB-EX
/// option `pos1-ionoopt`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SppIonosphere {
    /// The values that GPS sends
    /// ([`Navigation::klobuchar`](crate::ephemeris::Navigation::klobuchar)); without them,
    /// or when all eight are 0, the default values of RTKLIB-EX. The option value `brdc`.
    #[default]
    Broadcast,
    /// The values that QZSS sends
    /// ([`Navigation::qzss_klobuchar`](crate::ephemeris::Navigation::qzss_klobuchar)), for
    /// the satellites of every system. The option value `qzs-brdc`. Without values, or when
    /// all eight are 0, the ionosphere delay counts as 0 with the variance 0; the values of
    /// GPS are not taken instead. In a live session that is so until the first ionosphere
    /// page of a QZSS satellite.
    BroadcastQzss,
}

/// Options of the single point positioning.
///
/// The struct is `non_exhaustive`: start from [`SppOptions::default`] and set the
/// fields.
///
/// ```
/// use rtklib2_core::sat::{Satellite, System};
/// use rtklib2_core::spp::{SnrMask, SppOptions};
///
/// let mut options = SppOptions::default();
/// options.elevation_mask = 10.0_f64.to_radians();
/// options.systems = vec![System::Gps, System::Galileo];
/// // Weight by signal strength: a weak signal gets a larger variance.
/// options.snr_error = 0.003;
/// // SNR mask: at every elevation at least 35 dB-Hz on the first frequency.
/// let mut levels = [[0.0; 9]; 4];
/// levels[0] = [35.0; 9];
/// options.snr_mask = Some(SnrMask::try_new(levels)?);
/// // Leave E33 out, and use E14 although its ephemeris says that it is not healthy.
/// options.excluded_satellites = vec!["E33".parse::<Satellite>()?];
/// options.included_satellites = vec!["E14".parse::<Satellite>()?];
/// # Ok::<(), rtklib2_core::Error>(())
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
    /// records of [`SppOptions::systems`] without the excluded satellites (records without a
    /// satellite state count): see [`Spp::solve`]. A large chi-square value does not start it
    /// (RTKLIB-EX only writes a warning).
    ///
    /// [`Spp::solve`]: crate::spp::Spp::solve
    pub raim: bool,
    /// Constant part of the phase error (m), RTKLIB-EX option `stats-errphase`.
    /// Default: 0.003.
    ///
    /// The variance of a pseudorange is, in this order: `phase_error^2 +
    /// phase_error_elevation^2 / sin(el)`, plus the SNR term when
    /// [`SppOptions::snr_error`] is above 0, times [`SppOptions::error_ratio`] squared,
    /// plus the receiver error term when [`SppOptions::receiver_error`] is above 0, times
    /// the square of the factor of the satellite system. An elevation below
    /// 5 degrees counts as 5 degrees.
    ///
    /// The options are not checked. A value that is not finite gives
    /// [`Error::SingularMatrix`](crate::Error::SingularMatrix) (the same holds for
    /// [`SppOptions::phase_error_elevation`] and [`SppOptions::error_ratio`]).
    pub phase_error: f64,
    /// Elevation part of the phase error (m), RTKLIB-EX option `stats-errphaseel`.
    /// Default: 0.003. See [`SppOptions::phase_error`].
    pub phase_error_elevation: f64,
    /// Code to phase error ratio (no unit), RTKLIB-EX option `stats-eratio1`.
    /// Default: 300. It scales the constant part, the elevation part and the SNR term,
    /// not the receiver error term. See [`SppOptions::phase_error`].
    pub error_ratio: f64,
    /// SNR (dB-Hz) at and above which the SNR term has its smallest value, RTKLIB-EX option
    /// `stats-snrmax`. Default: 52. It acts only when [`SppOptions::snr_error`] is above 0.
    /// A value that is not a number counts as 0 for the difference to the SNR.
    pub snr_max: f64,
    /// Factor of the SNR error term (m), RTKLIB-EX option `stats-errsnr`. Default: 0,
    /// which turns the term off; a value below 0 or not a number turns it off too.
    ///
    /// Above 0, the variance gets `snr_error^2 * 10^(0.1 * max(snr_max - snr, 0))`,
    /// where `snr` (dB-Hz) is the signal strength of the first frequency of the record
    /// as a 32-bit value, and 0 when the record has none. A weak or missing signal
    /// strength gives a large variance. As in RTKLIB-EX, a signal strength that is NaN
    /// counts as `snr_max` here, and the SNR mask does not reject it.
    pub snr_error: f64,
    /// SNR mask of the receiver, RTKLIB-EX option `pos1-snrmask_r` with the levels of
    /// `pos1-snrmask_L1`; unit of the levels: dB-Hz. Default: `None`, no mask.
    ///
    /// Only the first frequency index of the mask is used. A satellite is not used when
    /// the signal strength of its first frequency is below the level of its elevation; a
    /// record without a signal strength counts as 0 dB-Hz, so every level above 0 rejects
    /// it. The first iteration of the least squares has no mask, because the position and
    /// so the elevation are not known yet.
    pub snr_mask: Option<SnrMask>,
    /// Satellites that are not used, RTKLIB-EX option `pos1-exclsats` (ids without
    /// `+`). Default: empty.
    ///
    /// Their records leave the epoch before every other test, so a bad value in them
    /// cannot refuse the epoch. A satellite that is also in
    /// [`SppOptions::included_satellites`] is excluded.
    pub excluded_satellites: Vec<Satellite>,
    /// Satellites that are used also when their health or the variance of their
    /// ephemeris would exclude them, RTKLIB-EX option `pos1-exclsats` (ids with `+`).
    /// Default: empty.
    ///
    /// Only these two tests are skipped. The elevation mask, the SNR mask and a missing
    /// ephemeris still remove the satellite, and a satellite of a system that is not in
    /// [`SppOptions::systems`] is not used.
    pub included_satellites: Vec<Satellite>,
    /// Factor of the receiver error term (no unit), RTKLIB-EX option `stats-errrcv`.
    /// Default: 0, which turns the term off; a value below 0 or not a number turns it off
    /// too.
    ///
    /// Above 0, the variance gets `(receiver_error * std)^2`, where `std` (m) is the
    /// pseudorange standard deviation of the first frequency of the record
    /// ([`SignalObs::pseudorange_std`]) as a 32-bit value, and 0 when the record has
    /// none. The error ratio does not scale this term. A deviation that is NaN gives
    /// [`Error::SingularMatrix`](crate::Error::SingularMatrix). An infinite one gives the
    /// satellite the weight 0, and the satellite still counts as used, as in RTKLIB-EX.
    ///
    /// Ordinary RINEX files hold a signal strength indicator in the column after a
    /// pseudorange, and the RINEX reader, as RTKLIB-EX does, reads it as a deviation:
    /// the digit 7 gives 40.96 m. Turn the term on only for data whose deviations are
    /// real.
    ///
    /// [`SignalObs::pseudorange_std`]: crate::obs::SignalObs::pseudorange_std
    pub receiver_error: f64,
    /// Standard deviation of one Doppler measurement (Hz), RTKLIB-EX option
    /// `stats-errdoppler`. Default: 1. It weights the velocity estimate only.
    ///
    /// The deviation of a range rate is this value times the wavelength. Above 0 it
    /// scales the weights of all satellites alike, so only the deviations of the velocity
    /// change. A very large value, such as 1e300, or a very small one, such as 1e-300,
    /// takes the squares of the weights out of the number range: there is no velocity
    /// then. At 0 or below each range rate has the deviation 1 m/s, whatever its
    /// wavelength, as in RTKLIB-EX, so the velocity itself changes a little. A value that
    /// is not finite gives no velocity
    /// ([`Solution::velocity`](crate::spp::Solution::velocity) is `None`), except minus
    /// infinity, which counts as a value below 0. The position does not depend on this
    /// value.
    pub doppler_error: f64,
    /// The values of the broadcast ionosphere model. Default: [`SppIonosphere::Broadcast`],
    /// the values of GPS.
    pub ionosphere: SppIonosphere,
    /// Where the satellite positions and clocks come from, RTKLIB-EX option
    /// `pos1-sateph`. Default: [`EphemerisSource::Broadcast`]. With
    /// [`EphemerisSource::Precise`] the store needs the products of
    /// [`Navigation::set_precise`]; a satellite with no precise state is not used (see
    /// [`Navigation::satellite_state_from`]). The two sources with corrections take the
    /// store of [`Navigation::corrections`]; a satellite with no usable correction is not
    /// used.
    ///
    /// [`Navigation::corrections`]: crate::ephemeris::Navigation::corrections
    /// [`Navigation::set_precise`]: crate::ephemeris::Navigation::set_precise
    /// [`Navigation::satellite_state_from`]: crate::ephemeris::Navigation::satellite_state_from
    pub ephemeris: EphemerisSource,
}

impl Default for SppOptions {
    /// The defaults of `rnx2rtkp`: an elevation mask of 15 degrees and the systems GPS,
    /// GLONASS, Galileo and BeiDou, with RAIM off, no signal strength weight, no SNR mask,
    /// no excluded or included satellites, no receiver error term, a Doppler error of 1 Hz and
    /// the ionosphere values of GPS.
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
            snr_mask: None,
            excluded_satellites: Vec::new(),
            included_satellites: Vec::new(),
            receiver_error: DEFAULT_RECEIVER_ERROR,
            doppler_error: DEFAULT_DOPPLER_ERROR,
            ionosphere: SppIonosphere::default(),
            ephemeris: EphemerisSource::Broadcast,
        }
    }
}
