// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use crate::sat::System;
use alloc::vec;
use alloc::vec::Vec;

/// Default elevation mask: 15 degrees. C: `prcopt_default.elmin`, `src/rtkcmn.c:207`.
const DEFAULT_ELEVATION_MASK_DEG: f64 = 15.0;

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
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SppOptions {
    /// Elevation mask (rad): satellites below it are not used. Default: 15 degrees.
    pub elevation_mask: f64,
    /// The systems whose satellites are used. Default: GPS, GLONASS, Galileo and BeiDou.
    ///
    /// C: the option `navsys` of `postpos` drops the records of other systems before
    /// `pntpos` (`src/postpos.c:457-461`); the default of `rnx2rtkp` is
    /// `SYS_GPS|SYS_GLO|SYS_GAL|SYS_CMP` (`app/consapp/rnx2rtkp/rnx2rtkp.c:195-197`). The
    /// order and repeated entries have no meaning. With `System::Sbas` an SBAS satellite is used
    /// when the store holds an SBAS record for its time (see [`Navigation::select_sbas`]): its
    /// pseudorange has no group delay (C `prange`, `src/pntpos.c:190`) and it uses the receiver
    /// clock of GPS (C `rescode`, `src/pntpos.c:351`). Without GPS in the list the clock of GPS
    /// is not estimated: see [`Solution::time_offsets`].
    ///
    /// [`Navigation::select_sbas`]: crate::ephemeris::Navigation::select_sbas
    /// [`Solution::time_offsets`]: crate::spp::Solution::time_offsets
    pub systems: Vec<System>,
    /// Receiver autonomous integrity monitoring, fault detection and exclusion (the C option
    /// `pos1-posopt5`, `posopt[4]`). Default: `false`, as in C.
    ///
    /// It runs only when the first solve of an epoch fails and the epoch has 6 or more
    /// records of [`SppOptions::systems`] (records without a satellite state count): see
    /// [`Spp::solve`]. A large chi-square value does not start it (C: the fork only writes
    /// a warning, `src/pntpos.c:382-385`).
    ///
    /// [`Spp::solve`]: crate::spp::Spp::solve
    pub raim: bool,
}

impl Default for SppOptions {
    /// The defaults of `rnx2rtkp`: an elevation mask of 15 degrees
    /// (C: `prcopt_default`, `src/rtkcmn.c:207`, `15.0*D2R`) and the systems GPS,
    /// GLONASS, Galileo and BeiDou, with RAIM off (`prcopt_default` sets no `posopt`,
    /// `src/rtkcmn.c:204-226`).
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
        }
    }
}
