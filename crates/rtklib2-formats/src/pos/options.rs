// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The options of the writer of solution files.

/// Decimals of the seconds of a solution line when nothing else is set.
/// RTKLIB-EX value.
const DEFAULT_TIME_DECIMALS: usize = 3;

/// The time system of the times of a `.pos` file (option `out-timesys` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosTimeSystem {
    /// GPS time (value `gpst`).
    #[default]
    Gps,
    /// UTC (value `utc`): GPS time minus the leap seconds.
    Utc,
    /// Japan Standard Time (value `jst`): UTC plus 9 hours.
    Jst,
}

/// How a `.pos` line prints its time (option `out-timeform` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosTimeForm {
    /// Week and time of week (value `tow`).
    #[default]
    Week,
    /// Date and time of day (value `hms`), at most 12 decimals.
    Calendar,
}

/// The options of [`PosWriter`](super::PosWriter). The default is the form that
/// `rnx2rtkp` writes with no option.
///
/// The struct is `#[non_exhaustive]`: start from [`PosOptions::default`] and set the
/// fields by assignment.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PosOptions {
    /// Time system of the times (option `out-timesys`). The week and the time of week in
    /// the header lines `obs start` and `obs end` stay GPS time.
    pub time_system: PosTimeSystem,
    /// Week and time of week, or date and time of day (option `out-timeform`).
    pub time_form: PosTimeForm,
    /// Decimals of the seconds (option `out-timendec`); more than 20 counts as 20. The
    /// date and time form prints at most 12, but its column name has the width of the
    /// given number.
    pub time_decimals: usize,
    /// Text between two fields (option `out-fieldsep`). An empty text is one blank, the
    /// two characters `\t` (backslash, t) are a tab, any other text is written as it is.
    /// The date and the time of day keep one blank between them.
    ///
    /// A separator that holds a digit, a sign, a point, `/`, `:`, a letter or a line end
    /// can give a file that no reader can read back. The writer does not check this.
    pub separator: String,
}

impl Default for PosOptions {
    fn default() -> PosOptions {
        PosOptions {
            time_system: PosTimeSystem::default(),
            time_form: PosTimeForm::default(),
            time_decimals: DEFAULT_TIME_DECIMALS,
            separator: String::new(),
        }
    }
}
