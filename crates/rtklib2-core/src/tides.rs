// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Values for the tide displacement of a station.
//!
//! This module has the ocean tide loading values of one station. No function of the
//! library computes a tide from them.

/// Number of tide constituents of the ocean loading values: M2, S2, N2, K2, K1, O1, P1,
/// Q1, Mf, Mm and Ssa, in this order (BLQ format of the ocean loading service).
pub const CONSTITUENTS: usize = 11;

/// Ocean tide loading of one station. The first index is the constituent, in the order of
/// [`CONSTITUENTS`]; the second the component: radial, west, south.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanLoading {
    /// Amplitudes (m).
    pub amplitudes_m: [[f64; 3]; CONSTITUENTS],
    /// Phases (degrees), negative for a lag. A BLQ file holds them with the other sign.
    pub phases_deg: [[f64; 3]; CONSTITUENTS],
}
