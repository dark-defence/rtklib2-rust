// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause
// license, see LICENSE.

//! Integer ambiguity resolution of the RTK engine: its options.

/// RTKLIB-EX default of the ratio that the second best candidate must reach over the best one,
/// also of its lowest and highest value (no unit).
const DEFAULT_RATIO_THRESHOLD: f64 = 3.0;
/// RTKLIB-EX default of the elevation below which a satellite gets no integer (rad).
const DEFAULT_ELEVATION_MASK: f64 = 0.0;
/// RTKLIB-EX default of the least number of satellites of a fix.
const DEFAULT_MIN_FIXED_SATELLITES: u32 = 4;
/// RTKLIB-EX default of the least number of pairs of a search after which one satellite is
/// left out.
const DEFAULT_MIN_DROP_PAIRS: u32 = 10;
/// RTKLIB-EX default of the number of fixed epochs before the integers are held.
const DEFAULT_MIN_FIXED_EPOCHS: u32 = 20;

/// How the engine searches integers (RTKLIB-EX option `pos2-armode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmbiguityMode {
    /// No search: the solution stays float. This is the default.
    #[default]
    Off,
    /// A search in every epoch, on the float ambiguities that the filter carries from epoch
    /// to epoch.
    Continuous,
}

/// Whether GLONASS satellites take part in the search (RTKLIB-EX option `pos2-gloarmode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlonassAmbiguity {
    /// GLONASS satellites stay float.
    Off,
    /// GLONASS satellites are searched. This is the default.
    ///
    /// No bias between the GLONASS channels is estimated, as RTKLIB-EX. This is right only
    /// when the rover and the base receiver have the same bias, as two receivers of one
    /// type mostly have.
    #[default]
    On,
}

/// The options of the integer ambiguity resolution. The defaults are those of `rnx2rtkp`,
/// except that [`AmbiguityOptions::mode`] is off.
///
/// Each field names its RTKLIB-EX option key and its default.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AmbiguityOptions {
    /// The search mode. RTKLIB-EX option `pos2-armode`, default off here.
    pub mode: AmbiguityMode,
    /// GLONASS. RTKLIB-EX option `pos2-gloarmode`, default on.
    pub glonass: GlonassAmbiguity,
    /// Whether BeiDou satellites are searched. RTKLIB-EX option `pos2-bdsarmode`, default
    /// off: BeiDou satellites stay float until this is switched on.
    pub beidou: bool,
    /// Whether satellites that are new in the search are left out again and the search is
    /// repeated, when the ratio is much worse than before. RTKLIB-EX option
    /// `pos2-arfilter`, default on.
    pub filter_new_satellites: bool,
    /// The ratio of the second best candidate over the best one that accepts a fix (no
    /// unit). Below 1 no search runs. RTKLIB-EX option `pos2-arthres`, default 3.
    pub ratio_threshold: f64,
    /// Lowest ratio threshold (no unit). When it differs from
    /// [`AmbiguityOptions::ratio_threshold_max`], the threshold depends on the number of
    /// pairs. RTKLIB-EX option `pos2-arthresmin`, default 3.
    pub ratio_threshold_min: f64,
    /// Highest ratio threshold (no unit). With a lowest value above it, the threshold is
    /// this value. RTKLIB-EX option `pos2-arthresmax`, default 3.
    pub ratio_threshold_max: f64,
    /// Elevation below which a satellite gets no integer (rad; the RTKLIB-EX option is in
    /// degrees). May be negative. RTKLIB-EX option `pos2-arelmask`, default 0.
    pub elevation_mask: f64,
    /// Least number of satellites of a fix: a search needs this number minus 1 pairs.
    /// RTKLIB-EX option `pos2-minfixsats`, default 4.
    pub min_fixed_satellites: u32,
    /// Least number of pairs of the last search after which one satellite is left out in
    /// turn, when that search failed. RTKLIB-EX option `pos2-mindropsats`, default 10.
    pub min_drop_pairs: u32,
    /// Number of fixed epochs in a row after which the integers count as held. RTKLIB-EX
    /// option `pos2-arminfix`, default 20.
    pub min_fixed_epochs: u32,
}

impl Default for AmbiguityOptions {
    fn default() -> AmbiguityOptions {
        AmbiguityOptions {
            mode: AmbiguityMode::Off,
            glonass: GlonassAmbiguity::On,
            beidou: false,
            filter_new_satellites: true,
            ratio_threshold: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_min: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_max: DEFAULT_RATIO_THRESHOLD,
            elevation_mask: DEFAULT_ELEVATION_MASK,
            min_fixed_satellites: DEFAULT_MIN_FIXED_SATELLITES,
            min_drop_pairs: DEFAULT_MIN_DROP_PAIRS,
            min_fixed_epochs: DEFAULT_MIN_FIXED_EPOCHS,
        }
    }
}
