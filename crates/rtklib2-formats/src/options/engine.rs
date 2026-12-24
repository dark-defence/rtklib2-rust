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
