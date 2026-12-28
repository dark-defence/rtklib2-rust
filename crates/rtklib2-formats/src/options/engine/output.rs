// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The values of an option set as options of the writer of solution files.

use super::{OptionSet, State, UnsupportedOption};
use crate::pos::{PosAngleForm, PosForm, PosHeight, PosOptions, PosTimeForm, PosTimeSystem};

impl OptionSet {
    /// Options of [`PosWriter`](crate::pos::PosWriter) from the `out-` keys, and the
    /// values of the solution file that the writer cannot do.
    ///
    /// [`PosOptions::base`] stays `None` and [`PosOptions::option_lines`] stays empty:
    /// the caller sets them, the lines from [`OptionSet::option_lines`]. A baseline
    /// form needs the base station. Whether the file has a header is
    /// [`OptionSet::writes_header`]. An `out-timendec` below 0 counts as 0, and an
    /// `out-maxsolstd` of 0 or below is no limit. A key in the list leaves its field, if
    /// it has one, at the default of the writer.
    ///
    /// The list is not the whole list of the file: `out-outsingle` and `out-solstatic`
    /// belong to the run (see [`OptionSet::post_options`]).
    ///
    /// ```
    /// use rtklib2_formats::options::OptionSet;
    /// use rtklib2_formats::pos::{PosForm, PosWriter};
    ///
    /// let mut set = OptionSet::default();
    /// set.set("out-solformat", "xyz")?;
    /// let (options, unsupported) = set.pos_options();
    /// assert_eq!((options.form, unsupported.len()), (PosForm::Ecef, 0));
    /// PosWriter::with_options(Vec::new(), None, &options)?;
    /// # Ok::<(), rtklib2_formats::Error>(())
    /// ```
    pub fn pos_options(&self) -> (PosOptions, Vec<UnsupportedOption>) {
        let form = match self.word("out-solformat") {
            "xyz" => PosForm::Ecef,
            "enu" => PosForm::Baseline,
            "nmea" => PosForm::Nmea,
            _ => PosForm::Geodetic,
        };
        let limit = self.real("out-maxsolstd");
        let options = PosOptions {
            form,
            velocity: self.on("out-outvel"),
            height: match self.word("out-height") {
                "geodetic" => PosHeight::Geodetic,
                _ => PosHeight::Ellipsoidal,
            },
            max_deviation: (limit > 0.0).then_some(limit),
            nmea_interval: self.real("out-nmeaintv1"),
            nmea_satellite_interval: self.real("out-nmeaintv2"),
            angle_form: match self.word("out-degform") {
                "dms" => PosAngleForm::DegreesMinutesSeconds,
                _ => PosAngleForm::Degrees,
            },
            time_system: match self.word("out-timesys") {
                "utc" => PosTimeSystem::Utc,
                "jst" => PosTimeSystem::Jst,
                _ => PosTimeSystem::Gps,
            },
            time_form: match self.word("out-timeform") {
                "hms" => PosTimeForm::Calendar,
                _ => PosTimeForm::Week,
            },
            time_decimals: usize::try_from(self.whole("out-timendec")).unwrap_or(0),
            separator: self.text("out-fieldsep").to_owned(),
            ..PosOptions::default()
        };
        let list = self.values_where(|state| matches!(state, State::Output(rule) if rule(self)));
        (options, list)
    }

    /// Whether the solution file has a header (`out-outhead`). Without one, pass `None`
    /// as the header of [`PosWriter::with_options`](crate::pos::PosWriter::with_options).
    pub fn writes_header(&self) -> bool {
        self.on("out-outhead")
    }
}
