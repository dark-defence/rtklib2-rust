// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The values of an option set as options of the positioning engines, and the values
//! that this library cannot do.

use super::{OptionSet, OptionValue};
use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
use rtklib2_core::post::{Direction, PostOptions};
use rtklib2_core::rtk::{
    AmbiguityMode, BaselineConstraint, GlonassAmbiguity, RtkIonosphere, RtkMode, RtkOptions,
    RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, SppOptions};
use std::fmt::{self, Write as _};

/// A value of an option set that this library cannot do. The methods that make the
/// options of an engine return a list of these: a program must look at the list, because
/// a run with the options alone does not do what the value asks.
///
/// The list depends on the values, not on the lines of a file. A key that the file does
/// not have counts with its RTKLIB default. So a file without `pos2-armode` asks for
/// `fix-and-hold`. In the options, the field that such a key has holds the default of
/// the engine, not a near value.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedOption {
    /// The key.
    pub key: &'static str,
    /// Its value, as an option file holds it.
    pub value: String,
}

impl fmt::Display for UnsupportedOption {
    /// `key=value`. A character of the value that cannot be printed is escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}=", self.key)?;
        for character in self.value.chars() {
            match character {
                // Kept as they are, so that a path stays readable.
                '\\' | '\'' | '"' => f.write_char(character)?,
                _ => write!(f, "{}", character.escape_debug())?,
            }
        }
        Ok(())
    }
}

/// The values of a key by its kind. A key of another kind gives an empty value; the
/// tests compare each field with a value of its own.
impl OptionSet {
    fn word(&self, key: &str) -> &str {
        match self.get(key) {
            Some(OptionValue::Choice { name, .. }) => name,
            _ => "",
        }
    }

    fn on(&self, key: &str) -> bool {
        self.word(key) == "on"
    }

    fn real(&self, key: &str) -> f64 {
        match self.get(key) {
            Some(OptionValue::Number(number)) => *number,
            _ => 0.0,
        }
    }

    fn whole(&self, key: &str) -> i32 {
        match self.get(key) {
            Some(OptionValue::Integer(number)) => *number,
            Some(OptionValue::Choice { number, .. }) => *number,
            _ => 0,
        }
    }

    fn text(&self, key: &str) -> &str {
        match self.get(key) {
            Some(OptionValue::Text(text)) => text,
            _ => "",
        }
    }
}

/// The systems in the order of a list of systems, each with its bit of `pos1-navsys`.
const NAVSYS_BITS: [(System, i32); 7] = [
    (System::Gps, 1),
    (System::Glonass, 4),
    (System::Galileo, 8),
    (System::Qzss, 16),
    (System::BeiDou, 32),
    (System::Navic, 64),
    (System::Sbas, 2),
];

impl OptionSet {
    fn systems(&self) -> Vec<System> {
        let mask = self.whole("pos1-navsys");
        NAVSYS_BITS
            .iter()
            .filter(|(_, bit)| mask & bit != 0)
            .map(|&(system, _)| system)
            .collect()
    }
}

/// The run that a list of unsupported values is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    /// The single point solution.
    Single,
    /// The RTK engine alone: the caller has its own loop over the epochs.
    Rtk,
    /// A relative run over whole files.
    Post,
}

/// What the library does with a key.
enum State {
    /// The value goes into a field of the options or into a position.
    Field,
    /// The value decides, by the rule of the key, whether the engine can do it.
    Judged(fn(&OptionSet, Run) -> bool),
    /// The same for a key of the solution file, judged for a whole run only.
    Output(fn(&OptionSet) -> bool),
    /// The value changes no result, for the given reason.
    NoEffect(#[allow(dead_code, reason = "states why; a test reads it")] &'static str),
}

const NOT_READ: &str = "RTKLIB-EX does not read it";
const REAL_TIME: &str = "for real time programs only";
const PPP: &str = "precise point positioning and tides only: the mode or pos1-tidecorr is listed";
const ANTENNA: &str = "acts with an antenna type only, which is listed";
const HOLD: &str = "acts with autocal or fix-and-hold only, which are listed";
const BEHIND: &str = "acts only with a value of another key that is listed";
const NO_SOLUTION: &str = "no effect on a solution";

fn relative_word(set: &OptionSet, run: Run, key: &str, words: &[&str]) -> bool {
    run != Run::Single && words.contains(&set.word(key))
}

fn relative_text(set: &OptionSet, run: Run, key: &str) -> bool {
    run != Run::Single && !set.text(key).is_empty()
}

fn relative_offset(set: &OptionSet, run: Run, key: &str) -> bool {
    run != Run::Single && set.real(key) != 0.0
}

fn relative_negative(set: &OptionSet, run: Run, key: &str) -> bool {
    run != Run::Single && set.whole(key) < 0
}

/// A latitude or a longitude (degrees) out of range, of a position in the `llh` form.
fn bad_angle(set: &OptionSet, run: Run, type_key: &str, key: &str, latitude: bool) -> bool {
    let angle = set.real(key).to_radians();
    let checked = if latitude {
        Geodetic::try_new(angle, 0.0, 0.0)
    } else {
        Geodetic::try_new(0.0, angle, 0.0)
    };
    run != Run::Single && set.word(type_key) == "llh" && checked.is_err()
}

fn position_mode(set: &OptionSet, run: Run) -> bool {
    let supported = ["kinematic", "static", "static-start"];
    run != Run::Single && !supported.contains(&set.word("pos1-posmode"))
}

fn solution_type(set: &OptionSet, run: Run) -> bool {
    match run {
        Run::Single => false,
        Run::Rtk => set.word("pos1-soltype") != "forward",
        Run::Post => !["forward", "backward"].contains(&set.word("pos1-soltype")),
    }
}

/// GLONASS ambiguities: `autocal` also changes a float solution, `fix-and-hold` acts
/// with a search only.
fn glonass_ambiguity(set: &OptionSet, run: Run) -> bool {
    let asked = match set.word("pos2-gloarmode") {
        "autocal" => true,
        "fix-and-hold" => set.word("pos2-armode") != "off",
        _ => false,
    };
    run != Run::Single && asked && set.systems().contains(&System::Glonass)
}

fn doppler_error(set: &OptionSet, run: Run) -> bool {
    set.real("stats-errdoppler") != 1.0 && (run == Run::Single || set.on("out-outsingle"))
}

/// One solution for a static run.
fn single_static(set: &OptionSet, run: Run) -> bool {
    let fixed = ["static", "static-start"].contains(&set.word("pos1-posmode"));
    run == Run::Post && fixed && set.word("out-solstatic") == "single"
}
