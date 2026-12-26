// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Search of an antenna by name, and the antenna of one receiver.

use rtklib2_core::antenna::ReceiverAntenna;
use rtklib2_core::coord::EnuVector;

use super::{AntennaFile, CalibratedAntenna, TEXT_WIDTH};
use crate::rinex::ObsStation;

/// The antenna name that takes the name and the delta of the observation header.
const HEADER_ANTENNA: &str = "*";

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

/// The antenna of one receiver, and what was found for it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AntennaSetup {
    /// The delta and the phase centers, for the engines.
    pub antenna: ReceiverAntenna,
    /// The name that was looked for: the type of the header for the name `*`.
    pub asked: String,
    /// The name of the entry, the text of the file. Empty: nothing was found.
    pub name: String,
    /// How the entry agrees with `asked`. `None`: no calibration, the delta only.
    pub matched: Option<AntennaMatch>,
}

/// Sets up the antenna of one receiver from an antenna name and a delta.
///
/// The name `*` takes the antenna type and the delta of `station`, the header of the
/// observation file, and `delta` is not used, also when the header delta is zero. With
/// every other name the header is not used. The entry is found as
/// [`AntennaFile::find`] does. With no entry the antenna has its delta and no phase
/// centers, and `matched` is `None`: the library prints no message.
///
/// ```
/// use rtklib2_core::coord::EnuVector;
/// use rtklib2_formats::antex::{AntennaFile, set_up_antenna};
/// use rtklib2_formats::rinex::ObsStation;
///
/// let delta = EnuVector::try_new(0.0, 0.0, 1.5)?;
/// let station = ObsStation::default();
/// let setup = set_up_antenna("MYANTENNA", delta, &station, &AntennaFile::default());
/// if setup.matched.is_none() {
///     println!("no calibration of {}: only the antenna delta is used", setup.asked);
/// }
/// assert_eq!(setup.antenna.delta, delta);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
///
/// Both antennas of an RTK run, from an antenna file and the two observation headers:
///
/// ```no_run
/// use rtklib2_core::coord::EnuVector;
/// use rtklib2_core::rtk::RtkOptions;
/// use rtklib2_formats::antex::{read_antenna_file, set_up_antenna};
/// use rtklib2_formats::rinex::read_obs_file;
///
/// let file = read_antenna_file("igs14.atx")?;
/// let rover = read_obs_file("rover.obs")?.station;
/// let base = read_obs_file("base.obs")?.station;
/// let delta = EnuVector::try_new(0.0, 0.0, 0.0)?;
/// let setups = [rover, base].map(|station| set_up_antenna("*", delta, &station, &file));
/// for setup in &setups {
///     if setup.matched.is_none() {
///         println!("no calibration of {}: only the antenna delta is used", setup.asked);
///     }
/// }
/// let mut options = RtkOptions::default();
/// options.antenna_variation = true;
/// [options.antenna_rover, options.antenna_base] = setups.map(|setup| setup.antenna);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn set_up_antenna(
    name: &str,
    delta: EnuVector,
    station: &ObsStation,
    file: &AntennaFile,
) -> AntennaSetup {
    let (asked, delta) = if name == HEADER_ANTENNA {
        (station.antenna_type.as_str(), station.antenna_delta)
    } else {
        (name, delta)
    };
    let found = file.find(asked);
    AntennaSetup {
        antenna: ReceiverAntenna {
            delta,
            phase_centers: found
                .map(|(antenna, _)| antenna.phase_centers.clone())
                .unwrap_or_default(),
        },
        asked: asked.to_owned(),
        name: found
            .map(|(antenna, _)| antenna.name.clone())
            .unwrap_or_default(),
        matched: found.map(|(_, matched)| matched),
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
