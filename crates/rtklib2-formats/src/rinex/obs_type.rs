// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Observation types of a RINEX header, as values.
//!
//! A type is a kind (`C`, `L`, `D`, `S`) and a signal. C keeps the type as text in
//! `tobs` and looks the kind letter up in `obscodes` (`CLDS`, `src/rinex.c:139`). Its
//! writer has a `switch` on the first letter with the cases `C`, `P`, `L`, `D` and `S`
//! and no default (`src/rinex.c:2553-2570`), so a text of another letter writes no field.
//! Here a type that the writer cannot write cannot be built (known difference KD-O3 of
//! [`write_obs`](super::write_obs)).
//!
//! * [`ObservationType`]: RINEX 3 type, kind and RINEX 3.04 code (`C1C`).

use core::fmt;
use core::str::FromStr;

use rtklib2_core::signal::Code;

use crate::Error;

/// What an observation type measures. C: letters of `obscodes`, `src/rinex.c:139`.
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
    /// The letter of the kind in a RINEX 3 type: `C`, `L`, `D` or `S`.
    pub fn letter(self) -> char {
        match self {
            ObservationKind::Pseudorange => 'C',
            ObservationKind::Phase => 'L',
            ObservationKind::Doppler => 'D',
            ObservationKind::Strength => 'S',
        }
    }

    /// The kind of a type letter. `C` and `P` are pseudoranges (`src/rinex.c:2554-2555`).
    /// Any other letter gives `None`.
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
/// is the kind letter and a RINEX 3.04 code (C `obs2code`, `src/rtkcmn.c:589-598`).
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
