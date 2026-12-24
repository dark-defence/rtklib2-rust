// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Search of an antenna by name.

use super::{AntennaFile, CalibratedAntenna, TEXT_WIDTH};

/// The radome of an antenna with no radome (ANTEX 1.4). A blank radome means the same.
const NO_RADOME: &str = "NONE";

/// How an entry of a file agrees with the name that was looked for.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntennaMatch {
    /// The same antenna type and the same radome.
    Exact,
    /// The same antenna type with another radome.
    OtherRadome,
}

impl AntennaFile {
    /// The entry of an antenna name, which is the antenna type and then the radome.
    ///
    /// Blanks separate the two words, and later words are not used. A missing radome is
    /// `NONE`, in the name and in the file. The words of an entry are those of the first
    /// 20 characters of its name, so the description of an NGS file does not count. A
    /// word is compared as a whole, and upper and lower case differ.
    ///
    /// The first entry with the type and the radome is an [`AntennaMatch::Exact`] one.
    /// With no such entry, the first entry with the type is an
    /// [`AntennaMatch::OtherRadome`] one. An entry of another type is never taken. Serial
    /// numbers and dates are not used: of several entries of one name the first one in
    /// the file counts. An empty name gives `None`. This is the known difference KD-AN1
    /// of the [module documentation](super).
    pub fn find(&self, name: &str) -> Option<(&CalibratedAntenna, AntennaMatch)> {
        let (antenna_type, radome) = type_and_radome(name)?;
        let of_the_type = || {
            self.antennas.iter().filter_map(move |antenna| {
                let (kind, dome) = type_and_radome(first_columns(&antenna.name))?;
                (kind == antenna_type).then_some((antenna, dome))
            })
        };
        of_the_type()
            .find(|&(_, dome)| dome == radome)
            .map(|(antenna, _)| (antenna, AntennaMatch::Exact))
            .or_else(|| {
                of_the_type()
                    .next()
                    .map(|(antenna, _)| (antenna, AntennaMatch::OtherRadome))
            })
    }
}

/// The part of an entry name that holds the type and the radome: 20 characters.
fn first_columns(name: &str) -> &str {
    let end = name.char_indices().nth(TEXT_WIDTH).map(|(end, _)| end);
    end.and_then(|end| name.get(..end)).unwrap_or(name)
}

/// The type and the radome of a name. `None` for a name with no word.
fn type_and_radome(name: &str) -> Option<(&str, &str)> {
    let mut words = name.split(' ').filter(|word| !word.is_empty());
    Some((words.next()?, words.next().unwrap_or(NO_RADOME)))
}
