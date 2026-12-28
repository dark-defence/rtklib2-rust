// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Physical constants. Names and values are the ones of RTKLIB-EX.

/// Speed of light (m/s).
pub const CLIGHT: f64 = 299792458.0;

/// Earth angular velocity (IS-GPS) (rad/s).
pub const OMGE: f64 = 7.2921151467E-5;

/// Earth semimajor axis (WGS84) (m).
pub const RE_WGS84: f64 = 6378137.0;

/// Earth flattening (WGS84).
pub const FE_WGS84: f64 = 1.0 / 298.257223563;

/// Height of the ionosphere single layer (m).
pub const HION: f64 = 350000.0;

/// L1/E1 frequency (Hz).
pub const FREQL1: f64 = 1.57542E9;

/// L2 frequency (Hz).
pub const FREQL2: f64 = 1.22760E9;

/// E5b frequency (Hz).
pub const FREQE5B: f64 = 1.20714E9;

/// L5/E5a/B2a frequency (Hz).
pub const FREQL5: f64 = 1.17645E9;

/// E6/L6 frequency (Hz).
pub const FREQL6: f64 = 1.27875E9;

/// E5a+b frequency (Hz).
pub const FREQE5AB: f64 = 1.191795E9;

/// NavIC S frequency (Hz).
pub const FREQS: f64 = 2.492028E9;

/// GLONASS G1 base frequency (Hz).
pub const FREQ1_GLO: f64 = 1.60200E9;

/// GLONASS G1 bias frequency (Hz per channel number).
pub const DFRQ1_GLO: f64 = 0.56250E6;

/// GLONASS G2 base frequency (Hz).
pub const FREQ2_GLO: f64 = 1.24600E9;

/// GLONASS G2 bias frequency (Hz per channel number).
pub const DFRQ2_GLO: f64 = 0.43750E6;

/// GLONASS G3 frequency (Hz).
pub const FREQ3_GLO: f64 = 1.202025E9;

/// GLONASS G1a frequency (Hz).
pub const FREQ1A_GLO: f64 = 1.600995E9;

/// GLONASS G2a frequency (Hz).
pub const FREQ2A_GLO: f64 = 1.248060E9;

/// BeiDou B1I frequency (Hz).
pub const FREQ1_CMP: f64 = 1.561098E9;

/// BeiDou B2I/B2b frequency (Hz).
pub const FREQ2_CMP: f64 = 1.20714E9;

/// BeiDou B3 frequency (Hz).
pub const FREQ3_CMP: f64 = 1.26852E9;

/// Astronomical unit (m). RTKLIB-EX value.
pub const AU: f64 = 149597870691.0;

/// One arc second (rad).
pub const AS2R: f64 = core::f64::consts::PI / 180.0 / 3600.0;
