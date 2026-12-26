// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The lines with the processing options in the header of a solution file.

use super::{BASE_ANTENNA, OptionSet, ROVER_ANTENNA};
use crate::antex::AntennaSetup;
use rtklib2_core::sat::System;

/// Words of `pos1-posmode`, by the number of the value.
const MODES: [&str; 10] = [
    "Single",
    "DGPS",
    "Kinematic",
    "Static",
    "Static-Start",
    "Moving-Base",
    "Fixed",
    "PPP Kinematic",
    "PPP Static",
    "PPP Fixed",
];
/// Words of `pos1-frequency`, by the number of frequencies less one.
const FREQUENCIES: [&str; 4] = ["L1", "L1+L2/E5b", "L1+L2/E5b+L5", "L1+L2/E5b+L5+L6"];
/// Words of `pos1-soltype`.
const SOLUTION_TYPES: [&str; 4] = [
    "Forward",
    "Backward",
    "Combined-Phase Reset",
    "Combined-No Phase Reset",
];
/// Words of `pos1-ionoopt`.
const IONOSPHERES: [&str; 7] = [
    "OFF",
    "Broadcast",
    "SBAS",
    "Iono-Free LC",
    "Estimate TEC",
    "IONEX TEC",
    "QZSS Broadcast",
];
/// Words of `pos1-tropopt`.
const TROPOSPHERES: [&str; 5] = [
    "OFF",
    "Saastamoinen",
    "SBAS",
    "Estimate ZTD",
    "Estimate ZTD+Grad",
];
/// Words of `pos1-sateph`.
const EPHEMERIDES: [&str; 5] = [
    "Broadcast",
    "Precise",
    "Broadcast+SBAS",
    "Broadcast+SSR APC",
    "Broadcast+SSR CoM",
];
/// Words of `pos2-armode`.
const AMBIGUITIES: [&str; 4] = ["OFF", "Continuous", "Instantaneous", "Fix and Hold"];
/// Words of `pos2-gloarmode`.
const GLONASS_AMBIGUITIES: [&str; 4] = ["OFF", "ON", "AutoCal", "Fix and Hold"];
/// Words of the bits of `pos1-tidecorr`.
const TIDES: [(i32, &str); 3] = [(1, "solid"), (2, "otl"), (4, "spole")];

/// The number of `single` in `pos1-posmode`: the run has no base and no filter.
const SINGLE: i32 = 0;
/// The number of `kinematic` in `pos1-posmode`, the first mode with ambiguity lines.
const KINEMATIC: i32 = 2;
/// The number of `movingbase` in `pos1-posmode`, the mode with a `baseline` line.
const MOVING_BASE: i32 = 5;
/// The last mode that is not a precise point positioning mode.
const FIXED: i32 = 6;

/// Width of the antenna type in the antenna lines, RTKLIB-EX value.
const ANTENNA_NAME_WIDTH: usize = 21;

/// The word of a system in the line of the systems.
fn system_word(system: System) -> Option<&'static str> {
    Some(match system {
        System::Gps => "GPS",
        System::Glonass => "GLONASS",
        System::Galileo => "Galileo",
        System::Qzss => "QZSS",
        System::BeiDou => "BDS",
        System::Navic => "NavIC",
        System::Sbas => "SBAS",
        _ => return None,
    })
}

impl OptionSet {
    /// The word for the number of the value of `key` in `words`; `first` is the number
    /// of the first word.
    fn line_word(&self, key: &str, words: &'static [&'static str], first: i32) -> &'static str {
        let index = usize::try_from(self.whole(key) - first).ok();
        index.and_then(|index| words.get(index)).map_or("", |w| w)
    }

    /// Whether the solution file has the lines of [`OptionSet::option_lines`]
    /// (`out-outopt`).
    pub fn writes_option_lines(&self) -> bool {
        self.on("out-outopt")
    }

    /// The lines with the processing options that RTKLIB writes into the header of a
    /// solution file, for [`PosOptions::option_lines`](crate::pos::PosOptions): each
    /// line without `% ` and without line end.
    ///
    /// The lines say what the set holds, also a mode or a correction that this library
    /// does not compute. `antennas` are the two set-ups of a run, rover then base, as
    /// [`OptionSet::rtk_options_with_antennas`] gives them: the antenna lines hold the
    /// name of the calibration that was found (empty with none) and the delta of the
    /// set-up. With `None`, as in a run that names no antenna type, the names are empty
    /// and the deltas are those of the keys.
    ///
    /// The function does not look at `out-outopt`
    /// (see [`OptionSet::writes_option_lines`]).
    ///
    /// ```
    /// use rtklib2_formats::options::OptionSet;
    ///
    /// let mut set = OptionSet::default();
    /// set.set("pos1-posmode", "single")?;
    /// let lines = set.option_lines(None);
    /// assert_eq!(lines[0], "pos mode  : Single");
    /// assert_eq!(lines[1], "elev mask : 15.0 deg");
    /// # Ok::<(), rtklib2_formats::Error>(())
    /// ```
    pub fn option_lines(&self, antennas: Option<&[AntennaSetup; 2]>) -> Vec<String> {
        let mode = self.whole("pos1-posmode");
        let single = mode == SINGLE;
        let mut lines = vec![format!(
            "pos mode  : {}",
            self.line_word("pos1-posmode", &MODES, 0)
        )];
        if !single {
            let word = self.line_word("pos1-frequency", &FREQUENCIES, 1);
            lines.push(format!("freqs     : {word}"));
            let word = self.line_word("pos1-soltype", &SOLUTION_TYPES, 0);
            lines.push(format!("solution  : {word}"));
        }
        // Through radians, as the value that the engines hold: it decides the rounding.
        let mask = self.real("pos1-elmask").to_radians().to_degrees();
        lines.push(format!("elev mask : {mask:.1} deg"));
        if !single {
            let dynamics = if self.on("pos1-dynamics") {
                "on"
            } else {
                "off"
            };
            lines.push(format!("dynamics  : {dynamics}"));
        }
        let tides = self.whole("pos1-tidecorr");
        let words = TIDES.iter().filter(|(bit, _)| tides & bit != 0);
        lines.push(words.fold("tidecorr  :".to_owned(), |line, (_, word)| {
            line + " " + word
        }));
        for (label, key, words) in [
            ("ionos opt", "pos1-ionoopt", &IONOSPHERES[..]),
            ("tropo opt", "pos1-tropopt", &TROPOSPHERES),
            ("ephemeris", "pos1-sateph", &EPHEMERIDES),
        ] {
            let word = self.line_word(key, words, 0);
            lines.push(format!("{label} : {word}"));
        }
        let systems = self.systems();
        let words = systems.iter().filter_map(|&system| system_word(system));
        lines.push(words.fold("navi sys  :".to_owned(), |line, word| line + " " + word));
        if (KINEMATIC..=FIXED).contains(&mode) {
            self.ambiguity_lines(&systems, &mut lines);
        }
        let length = self.real("pos2-baselen");
        if mode == MOVING_BASE && length > 0.0 {
            let sigma = self.real("pos2-basesig");
            lines.push(format!("baseline  : {length:.4} {sigma:.4} m"));
        }
        if !single {
            self.antenna_lines(mode, antennas, &mut lines);
        }
        lines
    }

    fn ambiguity_lines(&self, systems: &[System], lines: &mut Vec<String>) {
        let word = self.line_word("pos2-armode", &AMBIGUITIES, 0);
        lines.push(format!("amb res   : {word}"));
        if systems.contains(&System::Glonass) {
            let word = self.line_word("pos2-gloarmode", &GLONASS_AMBIGUITIES, 0);
            lines.push(format!("amb glo   : {word}"));
        }
        if systems.contains(&System::BeiDou) {
            let beidou = if self.on("pos2-bdsarmode") {
                "on"
            } else {
                "off"
            };
            lines.push(format!("amb bds   : {beidou}"));
        }
        let threshold = self.real("pos2-arthres");
        if threshold > 0.0 {
            lines.push(format!("val thres : {threshold:.1}"));
        }
    }

    /// A precise point positioning mode has no base: only the rover line.
    fn antenna_lines(
        &self,
        mode: i32,
        antennas: Option<&[AntennaSetup; 2]>,
        lines: &mut Vec<String>,
    ) {
        let count = if mode > FIXED { 1 } else { 2 };
        for (index, keys) in [&ROVER_ANTENNA, &BASE_ANTENNA]
            .iter()
            .take(count)
            .enumerate()
        {
            let setup = antennas.map(|antennas| &antennas[index]);
            let name = setup.map_or("", |setup| setup.name.as_str());
            let delta = setup.map_or_else(|| self.antenna_delta(keys), |s| s.antenna.delta);
            let [east, north, up] = delta.into_array();
            lines.push(format!(
                "antenna{}  : {name:<ANTENNA_NAME_WIDTH$} ({east:7.4} {north:7.4} {up:7.4})",
                index + 1
            ));
        }
    }
}
