// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The receiver options of the RTCM 3 decoder.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::station::STATION_ID_BITS;
use crate::Error;
use crate::error::{REASON_NOT_SUPPORTED, REASON_UNKNOWN_OPTION};
use rtklib2_core::sat::System;
use rtklib2_core::signal::{Code, CodeOptions};

/// The reason for a station id that is not a number from 0 to 4095. This text is of this
/// crate.
const REASON_STATION: &str = "station id is not a number in 0 to 4095";

/// The reason for a second `-STA=`. This text is of this crate.
const REASON_STATION_TWICE: &str = "station id given twice";

/// The reason for a code option whose code the system has not. This text is of this
/// crate.
const REASON_CODE: &str = "not a code of the system";

/// The reason for a second code option of one band. This text is of this crate.
const REASON_BAND_TWICE: &str = "band given twice";

/// The highest station id: the id has `STATION_ID_BITS` bits in the RTCM 3 messages.
const MAX_STATION_ID: i64 = (1 << STATION_ID_BITS) - 1;

/// The options of the RTCM 3 decoder that RTKLIB-EX reads from the option text.
/// `Default` gives the decoder with an empty option text.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rtcm3Options {
    /// Option `-EPHALL`: an ephemeris message gives a record also when it equals the
    /// stored one, and replaces the stored one.
    pub all_ephemerides: bool,
    /// Option `-GALINAV`: message 1045 (F/NAV) gives no record and no error, and the
    /// stored records stay.
    pub galileo_inav_only: bool,
    /// Option `-GALFNAV`: message 1046 (I/NAV) gives no record and no error, and the
    /// stored records stay.
    pub galileo_fnav_only: bool,
    /// Option `-INVPRR`: the phase range rate of the MSM7 messages has the other sign.
    /// The MSM5 messages are not changed.
    pub invert_phase_range_rate: bool,
    /// Option `-STA=<id>`: a message that has a station id (the observation, station and
    /// 1230 messages) of another id is an error. The ephemeris messages have no station
    /// id: the option does not change them.
    pub station: Option<u16>,
    /// Options `-GLss`, `-RLss`, `-ELss`, `-JLss`, `-SLss`, `-CLss` and `-ILss`: the
    /// code of a band that takes the signal slot.
    pub codes: CodeOptions,
}

impl Rtcm3Options {
    /// Reads the option text of RTKLIB-EX, for example `-EPHALL -GL2X -STA=611`. The
    /// words are separated by white space; an empty text gives the default options.
    ///
    /// - `-EPHALL`, `-GALINAV`, `-GALFNAV`, `-INVPRR`: sets the flag of the same name;
    ///   a word may repeat.
    /// - `-STA=<id>`: the station id, 0 to 4095, with an optional sign.
    /// - `-GL<cc>`, `-RL<cc>`, `-EL<cc>`, `-JL<cc>`, `-SL<cc>`, `-CL<cc>` and `-IL<cc>`:
    ///   the code `<cc>` (for example `2X`) of its band in GPS, GLONASS, Galileo, QZSS,
    ///   SBAS, BeiDou or NavIC.
    ///
    /// Known difference KD-RC7: the text is read word by word; a word that C ignores or
    /// reads only in part is an error ([`Error::ReceiverOption`]) that names the word:
    /// an unknown word (also an option of another decoder, such as `-MULTICODE`), two
    /// options with no blank between them, `-STA=` with no number, with text after the
    /// number or with a number outside 0 to 4095, a second `-STA=`, a code option with a
    /// blank after `-GL`, with one character (`-GL1`), with a code that the system does
    /// not have, a second code option for one band (also with the same code), and
    /// `-RT_INP` (KD-RC6 of `Rtcm3Decoder`). RTKLIB-EX finds each option anywhere in the
    /// text and ignores the rest. It keeps the text in a buffer of 256 bytes. `convbin`
    /// copies the text as it is, so a text of 256 bytes or more has no defined result in
    /// RTKLIB-EX. The stream server writes the prefix `-EPHALL ` (8 bytes) before the
    /// text, so in `str2str` a text of 248 bytes or more has no defined result. This
    /// function reads a text of any length. Every shorter text that this function
    /// accepts gives the result of RTKLIB-EX.
    pub fn from_options(text: &str) -> Result<Rtcm3Options, Error> {
        let mut options = Rtcm3Options::default();
        for word in text.split_ascii_whitespace() {
            options.read_word(word)?;
        }
        Ok(options)
    }

    /// Reads one word of the option text into `self`.
    fn read_word(&mut self, word: &str) -> Result<(), Error> {
        let fail = |reason: &'static str| Error::ReceiverOption {
            word: word.to_owned(),
            reason,
        };
        match word {
            "-EPHALL" => self.all_ephemerides = true,
            "-GALINAV" => self.galileo_inav_only = true,
            "-GALFNAV" => self.galileo_fnav_only = true,
            "-INVPRR" => self.invert_phase_range_rate = true,
            "-RT_INP" => return Err(fail(REASON_NOT_SUPPORTED)),
            _ => {
                if let Some(number) = word.strip_prefix("-STA=") {
                    if self.station.is_some() {
                        return Err(fail(REASON_STATION_TWICE));
                    }
                    self.station = Some(parse_station(number).ok_or_else(|| fail(REASON_STATION))?);
                } else {
                    let (system, text) =
                        code_option(word).ok_or_else(|| fail(REASON_UNKNOWN_OPTION))?;
                    let code = Code::from_rinex(text)
                        .filter(|code| code.frequency_index(system).is_some())
                        .ok_or_else(|| fail(REASON_CODE))?;
                    if !self.codes.choose(system, code) {
                        return Err(fail(REASON_BAND_TWICE));
                    }
                }
            }
        }
        Ok(())
    }
}

/// The station id of the text after `-STA=`: an optional sign, then one or more ASCII
/// digits, value 0 to 4095. `None` for any other text.
fn parse_station(text: &str) -> Option<u16> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: i64 = text.parse().ok()?;
    u16::try_from(value)
        .ok()
        .filter(|id| i64::from(*id) <= MAX_STATION_ID)
}

/// Splits a code option word `-<X>L<cc>` into the system of the letter `X` and the text
/// after `L`.
fn code_option(word: &str) -> Option<(System, &str)> {
    let rest = word.strip_prefix('-')?;
    let mut chars = rest.chars();
    let system = match chars.next()? {
        'G' => System::Gps,
        'R' => System::Glonass,
        'E' => System::Galileo,
        'J' => System::Qzss,
        'S' => System::Sbas,
        'C' => System::BeiDou,
        'I' => System::Navic,
        _ => return None,
    };
    let text = chars.as_str().strip_prefix('L')?;
    Some((system, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: the option text rules of RTKLIB-EX (source, read), and the
    // refusals of the known difference in the doc of `Rtcm3Options::from_options`.

    fn chosen(list: &[(System, Code)]) -> CodeOptions {
        let mut codes = CodeOptions::default();
        for (system, code) in list {
            assert!(codes.choose(*system, *code));
        }
        codes
    }

    #[test]
    fn flags_and_station_are_read() {
        for text in ["-EPHALL", "-EPHALL -EPHALL", " \t-EPHALL\n"] {
            let options = Rtcm3Options::from_options(text).unwrap();
            assert!(options.all_ephemerides, "{text:?}");
            assert!(!options.invert_phase_range_rate, "{text:?}");
        }
        let both = Rtcm3Options::from_options("-GALINAV -GALFNAV").unwrap();
        assert!(both.galileo_inav_only && both.galileo_fnav_only);
        assert!(!both.all_ephemerides);
        let invert = Rtcm3Options::from_options("-INVPRR").unwrap();
        assert!(invert.invert_phase_range_rate);
        for (text, id) in [
            ("-STA=611", 611),
            ("-STA=+611", 611),
            ("-STA=0", 0),
            ("-STA=4095", 4095),
        ] {
            let options = Rtcm3Options::from_options(text).unwrap();
            assert_eq!(options.station, Some(id), "{text}");
        }
    }

    #[test]
    fn code_options_are_read() {
        let options =
            Rtcm3Options::from_options("-GL2X -RL1P -EL1C -JL1Z -SL1C -CL7I -IL5A").unwrap();
        let expected = chosen(&[
            (System::Gps, Code::L2X),
            (System::Glonass, Code::L1P),
            (System::Galileo, Code::L1C),
            (System::Qzss, Code::L1Z),
            (System::Sbas, Code::L1C),
            (System::BeiDou, Code::L7I),
            (System::Navic, Code::L5A),
        ]);
        assert_eq!(options.codes, expected);
    }

    /// Known difference KD-RC7 of the documentation of `Rtcm3Options::from_options`:
    /// each text of the table is refused with the word named, where RTKLIB-EX ignores
    /// the word or reads it in part: an unknown word (`-MULTICODE`, `-ephall`, `-XL1C`),
    /// two options with no blank (`-EPHALL-INVPRR`), `-STA=` with no number, with text
    /// after the number or with a number outside 0 to 4095, a second `-STA=`, a code
    /// option with a blank after `-GL`, with one character, with a code that the system
    /// does not have, and a second code option for one band. The case `-RT_INP` is the
    /// known difference KD-RC6 of the documentation of `Rtcm3Decoder` (the caller sets
    /// the time). Expected values follow the rule of rtklib2.
    #[test]
    fn refused_words_are_named() {
        let cases = [
            ("-MULTICODE", "-MULTICODE"),
            ("-EPHALL-INVPRR", "-EPHALL-INVPRR"),
            ("-ephall", "-ephall"),
            ("-STA=", "-STA="),
            ("-STA=12x", "-STA=12x"),
            ("-STA=4096", "-STA=4096"),
            ("-STA=-1", "-STA=-1"),
            ("-STA=1 -STA=2", "-STA=2"),
            ("-GL 1C", "-GL"),
            ("-GL1", "-GL1"),
            ("-GL7I", "-GL7I"),
            ("-GLZZ", "-GLZZ"),
            ("-GL1C -GL1W", "-GL1W"),
            ("-XL1C", "-XL1C"),
            ("-RT_INP", "-RT_INP"),
        ];
        for (text, word) in cases {
            match Rtcm3Options::from_options(text) {
                Err(Error::ReceiverOption { word: found, .. }) => assert_eq!(found, word, "{text}"),
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn empty_text_gives_the_default() {
        for text in ["", "   ", "\t\n "] {
            assert_eq!(
                Rtcm3Options::from_options(text).unwrap(),
                Rtcm3Options::default()
            );
        }
    }
}
