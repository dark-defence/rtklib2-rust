// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The signal strength (C/N0) terms of the SPP and RTK engines.

use crate::math;

/// Base of the signal strength term (decibel definition).
const SNR_BASE: f64 = 10.0;

/// Exponent factor per dB of the signal strength term (decibel definition).
const SNR_EXPONENT: f64 = 0.1;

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
