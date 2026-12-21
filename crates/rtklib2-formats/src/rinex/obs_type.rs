// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Observation types of a RINEX header, as values.
//!
//! A type is a kind (`C`, `L`, `D`, `S`) and a signal. RTKLIB-EX keeps the type as text,
//! and its writer writes no field for a text with a first letter other than `C`, `P`,
//! `L`, `D` and `S` (known difference KD-O3 of [`write_obs`](super::write_obs)).
//!
//! Known difference KD-O3 of [`write_obs`](super::write_obs): here a type that the writer
//! cannot write cannot be built.
//!
//! * [`ObservationType`]: RINEX 3 type, kind and RINEX 3.04 code (`C1C`).
//! * [`ObservationTypeV2`]: RINEX 2 name (`C1`, `P2`, `LA`). A name is no pair of kind
//!   and code: the one list of a RINEX 2 header serves every system (`P1` is `1W` of
//!   GPS and `1P` of GLONASS).

use alloc::format;
use alloc::string::ToString;
use core::fmt;
use core::str::FromStr;

use rtklib2_core::signal::Code;

use crate::Error;

/// What an observation type measures.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObservationKind {
    /// Pseudorange, letter `C` (RINEX 2 also `P`).
    Pseudorange,
    /// Carrier phase, letter `L`.
    Phase,
    /// Doppler, letter `D`.
    Doppler,
    /// Signal strength, letter `S`.
    Strength,
}

impl ObservationKind {
    /// The kinds in the order of RTKLIB-EX: pseudorange, phase, Doppler, strength. The
    /// converter writes the types of one code in a header in this order.
    pub(crate) const ALL: [ObservationKind; 4] = [
        ObservationKind::Pseudorange,
        ObservationKind::Phase,
        ObservationKind::Doppler,
        ObservationKind::Strength,
    ];

    /// The letter of the kind in a RINEX 3 type: `C`, `L`, `D` or `S`.
    pub fn letter(self) -> char {
        match self {
            ObservationKind::Pseudorange => 'C',
            ObservationKind::Phase => 'L',
            ObservationKind::Doppler => 'D',
            ObservationKind::Strength => 'S',
        }
    }

    /// The kind of a type letter. `C` and `P` are pseudoranges. Any other letter gives
    /// `None` (the reader gives no value for it: known difference K8, point 1, of
    /// [`read_obs`](super::read_obs)).
    pub(crate) fn from_letter(letter: u8) -> Option<ObservationKind> {
        match letter {
            b'C' | b'P' => Some(ObservationKind::Pseudorange),
            b'L' => Some(ObservationKind::Phase),
            b'D' => Some(ObservationKind::Doppler),
            b'S' => Some(ObservationKind::Strength),
            _ => None,
        }
    }
}

/// A RINEX 3 observation type: a kind and a signal code, text `C1C` or `L2W`.
///
/// Build it with [`ObservationType::new`] or parse its text. The text of a RINEX 3 type
/// is the kind letter and a RINEX 3.04 code.
///
/// ```
/// use rtklib2_formats::rinex::{ObservationKind, ObservationType};
///
/// let phase: ObservationType = "L2W".parse()?;
/// assert_eq!(phase.kind(), ObservationKind::Phase);
/// assert_eq!(phase.to_string(), "L2W");
/// assert!("Z1C".parse::<ObservationType>().is_err());
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObservationType {
    kind: ObservationKind,
    code: Code,
}

impl ObservationType {
    /// The type of a kind and a signal code.
    pub fn new(kind: ObservationKind, code: Code) -> ObservationType {
        ObservationType { kind, code }
    }

    /// What the type measures.
    pub fn kind(self) -> ObservationKind {
        self.kind
    }

    /// The signal code.
    pub fn code(self) -> Code {
        self.code
    }
}

impl FromStr for ObservationType {
    type Err = Error;

    /// Parses exactly 3 chars: the letter `C`, `L`, `D` or `S` and a RINEX 3.04 code.
    /// Any other text gives [`Error::ObservationType`].
    fn from_str(text: &str) -> Result<ObservationType, Error> {
        let kind = match text.as_bytes() {
            [first, _, _] if *first != b'P' => ObservationKind::from_letter(*first),
            _ => None,
        };
        let code = text.get(1..).and_then(Code::from_rinex);
        match (kind, code) {
            (Some(kind), Some(code)) => Ok(ObservationType { kind, code }),
            _ => Err(Error::ObservationType {
                text: text.to_string(),
            }),
        }
    }
}

impl fmt::Display for ObservationType {
    /// The text of the type, for example `C1C`. Width and alignment are honoured.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&format!("{}{}", self.kind.letter(), self.code.rinex()))
    }
}

/// A RINEX 2 observation name, text `C1`, `P2` or `LA`.
///
/// The name is a kind letter (`C`, `P`, `L`, `D`, `S`) and a band digit `1` to `9` or a
/// letter `A` to `D` (names of RINEX 2.12).
///
/// ```
/// use rtklib2_formats::rinex::{ObservationKind, ObservationTypeV2};
///
/// let name: ObservationTypeV2 = "P2".parse()?;
/// assert_eq!(name.kind(), ObservationKind::Pseudorange);
/// assert_eq!(name.as_str(), "P2");
/// assert!("Z1".parse::<ObservationTypeV2>().is_err());
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObservationTypeV2 {
    kind: ObservationKind,
    /// Two ASCII bytes, checked when the value is built.
    text: [u8; 2],
}

impl ObservationTypeV2 {
    /// The name of a kind and two bytes that follow the rule of [`FromStr`]. The caller
    /// holds the rule; a debug build checks it.
    pub(crate) fn from_valid(kind: ObservationKind, text: [u8; 2]) -> ObservationTypeV2 {
        debug_assert!(
            core::str::from_utf8(&text).is_ok_and(|text| text.parse::<ObservationTypeV2>().is_ok())
        );
        ObservationTypeV2 { kind, text }
    }

    /// What the name measures. `C` and `P` give a pseudorange.
    pub fn kind(self) -> ObservationKind {
        self.kind
    }

    /// Whether the second char is a letter `A` to `D`: a name of RINEX 2.12.
    pub(crate) fn is_2_12_name(self) -> bool {
        matches!(self.text[1], b'A'..=b'D')
    }

    /// The text of the name, for example `L1`.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.text).unwrap_or_default()
    }
}

impl FromStr for ObservationTypeV2 {
    type Err = Error;

    /// Parses exactly 2 chars: the letter `C`, `P`, `L`, `D` or `S`, and a digit `1` to
    /// `9` or a letter `A` to `D`. Any other text gives [`Error::ObservationType`].
    fn from_str(text: &str) -> Result<ObservationTypeV2, Error> {
        if let [first, second] = *text.as_bytes()
            && let Some(kind) = ObservationKind::from_letter(first)
            && matches!(second, b'1'..=b'9' | b'A'..=b'D')
        {
            return Ok(ObservationTypeV2 {
                kind,
                text: [first, second],
            });
        }
        Err(Error::ObservationType {
            text: text.to_string(),
        })
    }
}

impl fmt::Display for ObservationTypeV2 {
    /// The text of the name, for example `C1`. Width and alignment are honoured.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Source of `kind_letters_follow_c` and of `OBSCODES`: the RTKLIB-EX source (read): the
    // order of the kinds, the table of signal codes and the letters that its writer writes.
    // RTKLIB-EX has no function that parses a type text, so each other test names its own
    // source.

    /// The 70 signal codes of the RTKLIB-EX code table.
    const OBSCODES: [&str; 70] = [
        "1C", "1P", "1W", "1Y", "1M", "1N", "1S", "1L", "1E", "1A", "1B", "1X", "1Z", "2C", "2D",
        "2S", "2L", "2X", "2P", "2W", "2Y", "2M", "2N", "5I", "5Q", "5X", "7I", "7Q", "7X", "6A",
        "6B", "6C", "6X", "6Z", "6S", "6L", "8I", "8Q", "8X", "2I", "2Q", "6I", "6Q", "3I", "3Q",
        "3X", "1I", "1Q", "5A", "5B", "5C", "9A", "9B", "9C", "9X", "1D", "5D", "5P", "5Z", "6E",
        "7D", "7P", "7Z", "8D", "8P", "4A", "4B", "4X", "6D", "6P",
    ];

    // The last loop (a letter that is no kind gives `None`) is known difference K8,
    // point 1, of [`read_obs`](super::read_obs): RTKLIB-EX reads a pseudorange for an
    // unknown letter; expected values follow the rule of this crate.
    #[test]
    fn kind_letters_follow_c() {
        let letters: String = ObservationKind::ALL
            .iter()
            .map(|kind| kind.letter())
            .collect();
        assert_eq!(letters, "CLDS");
        assert_eq!(
            ObservationKind::from_letter(b'C'),
            Some(ObservationKind::Pseudorange)
        );
        assert_eq!(
            ObservationKind::from_letter(b'P'),
            Some(ObservationKind::Pseudorange)
        );
        assert_eq!(
            ObservationKind::from_letter(b'L'),
            Some(ObservationKind::Phase)
        );
        assert_eq!(
            ObservationKind::from_letter(b'D'),
            Some(ObservationKind::Doppler)
        );
        assert_eq!(
            ObservationKind::from_letter(b'S'),
            Some(ObservationKind::Strength)
        );
        for &letter in b"XIZc 0" {
            assert_eq!(ObservationKind::from_letter(letter), None);
        }
    }

    // Source: the documented behaviour of this crate (the text form of a type); the codes
    // come from `OBSCODES`.
    #[test]
    fn observation_type_text_round_trip() {
        for kind in ObservationKind::ALL {
            for text in OBSCODES {
                let code = Code::from_rinex(text).expect("code of the C table");
                let value = ObservationType::new(kind, code);
                let expected = format!("{}{text}", kind.letter());
                assert_eq!(value.to_string(), expected);
                assert_eq!(expected.parse::<ObservationType>().unwrap(), value);
                assert_eq!(value.kind(), kind);
                assert_eq!(value.code(), code);
            }
        }
    }

    // Source: the documented behaviour of this crate (texts that are not a type). Known
    // difference KD-O3: RTKLIB-EX writes any type text; expected values follow the rule of
    // this crate.
    #[test]
    fn observation_type_texts_that_are_refused() {
        let texts = [
            "Z1C", "X1C", "I1C", "P1W", "c1c", "C1c", "C9Z", "C1", "C1CX", "", " C1C", "C1C ",
            "C\u{e9}", "\u{e9}1C",
        ];
        for text in texts {
            match text.parse::<ObservationType>() {
                Err(Error::ObservationType { text: found }) => assert_eq!(found, text),
                other => panic!("text {text:?} gave {other:?}"),
            }
        }
        let error = "Z1C".parse::<ObservationType>().unwrap_err();
        assert_eq!(error.to_string(), "observation type 'Z1C' is not valid");
    }

    // Source: the documented behaviour of this crate (the RINEX 2 type names).
    #[test]
    fn version_2_names_round_trip() {
        for first in ['C', 'P', 'L', 'D', 'S'] {
            for second in ('1'..='9').chain('A'..='D') {
                let text = format!("{first}{second}");
                let name: ObservationTypeV2 = text.parse().unwrap();
                assert_eq!(name.as_str(), text);
                assert_eq!(name.to_string(), text);
                assert_eq!(name.is_2_12_name(), matches!(second, 'A'..='D'));
                let kind = match first {
                    'C' | 'P' => ObservationKind::Pseudorange,
                    'L' => ObservationKind::Phase,
                    'D' => ObservationKind::Doppler,
                    _ => ObservationKind::Strength,
                };
                assert_eq!(name.kind(), kind);
            }
        }
    }

    // Source: the documented behaviour of this crate (texts that are not a RINEX 2 name).
    // Known difference KD-O3: RTKLIB-EX writes any type text; expected values follow the
    // rule of this crate.
    #[test]
    fn version_2_names_that_are_refused() {
        let texts = [
            "Z1", "X1", "C0", "CE", "CZ", "c1", "C", "C1C", "", " 1", "1C", "C\u{e9}", "\u{e9}",
        ];
        for text in texts {
            match text.parse::<ObservationTypeV2>() {
                Err(Error::ObservationType { text: found }) => assert_eq!(found, text),
                other => panic!("text {text:?} gave {other:?}"),
            }
        }
    }

    /// Display honours width and alignment: `{:>6}` right-aligns a name in 6 columns.
    /// Source: the documented behaviour of this crate.
    #[test]
    fn display_honours_width() {
        let name: ObservationTypeV2 = "C1".parse().unwrap();
        assert_eq!(format!("{name:>6}"), "    C1");
        let value: ObservationType = "L2W".parse().unwrap();
        assert_eq!(format!("{value:<5}|"), "L2W  |");
        assert_eq!(format!("{value}"), "L2W");
    }
}
