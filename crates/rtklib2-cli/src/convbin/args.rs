// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The arguments of the command `convbin`: the help text, the options and the input
//! format.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::convert::obstypes::{ObsKinds, SignalMask};
use rtklib2_formats::convert::options::{ConvertOptions, InputFormat, add_comment};
use rtklib2_stream::rinex_files::RINEX_FILES;

use crate::options::{OptionError, number, value};

/// Help text of the command, for the options and the format of this program.
pub(crate) const HELP_TEXT: &str = "
 Synopsis

 rtklib2 convbin [option ...] file

 Description

 Convert receiver raw data log to RINEX and SBAS message file. SBAS message
 file complies with RTKLIB SBAS/LEX message format. It supports the
 following messages:

 u-blox LEA-4T/5T/6T/8/9: RXM-RAW, RXM-RAWX, RXM-SFRB

 Options [default]

     file         input receiver binary log file
     -ts y/m/d h:m:s  start time [all]
     -te y/m/d h:m:s  end time [all]
     -tr y/m/d h:m:s  RTCM reference time in GPST (not a time screen)
     -ti tint     observation data interval (s) [all]
     -tt ttol     observation data epoch tolerance (s) [0.005]
     -span span   time span (h) [all]
     -r format    log format type
                  ubx  = ublox LEA-4T/5T/6T/7T/M8T/F9
                  rtcm3 = RTCM 3
     -ro opt      UBX: -MULTICODE; RTCM: -STA=n -EPHALL -GALINAV -GALFNAV,
                  -INVPRR -GLss -RLss -ELss -JLss -SLss -CLss -ILss
     -f freq      number of frequencies [all]
     -hc comment  rinex header: comment line
     -hm marker   rinex header: marker name
     -hn markno   rinex header: marker number
     -ht marktype rinex header: marker type
     -ho observ   rinex header: observer name and agency separated by /
     -hr rec      rinex header: receiver number, type and version separated by /
     -ha ant      rinex header: antenna number/type/setup separated by /
     -hp pos      rinex header: approx position x/y/z separated by /
     -hd delta    rinex header: antenna delta h/e/n separated by /
     -v ver       rinex version [3.04]
     -od          include doppler frequency in rinex obs [off]
     -os          include snr in rinex obs [off]
     -oi          include iono correction in rinex nav header [off]
     -halfc       half-cycle ambiguity correction [off]
     -sortsats    sort observations by the RTKLib satellite index [off]
     -mask   [sig[,...]] signal mask(s) (sig={G|R|E|J|S|C|I}L{1C|1P|1W|...})
     -nomask [sig[,...]] signal no mask (same as above)
     -x sat       exclude satellite
     -y sys       exclude systems (G:GPS,R:GLO,E:GAL,J:QZS,S:SBS,C:BDS,I:IRN)
     --glofcn [-7 to 6][,...]] GLONASS fcn for R01 to R32
     -d dir       output directory [same as input file]
     -c staid     use RINEX file name convention with staid [off]
     -o ofile     output RINEX OBS file
     -n nfile     output RINEX NAV file
     -g gfile     output RINEX GNAV file
     -h hfile     output RINEX HNAV file
     -q qfile     output RINEX QNAV file
     -l lfile     output RINEX LNAV file
     -b cfile     output RINEX CNAV file
     -i ifile     output RINEX INAV file
     -s sfile     output SBAS message file

 If no output file is specified, default output files (<file>.obs,
 <file>.nav, <file>.gnav, <file>.hnav, <file>.qnav, <file>.lnav,
 <file>.cnav, <file>.inav and <file>.sbs) are used.

 If receiver type is not specified, type is recognized by the input
 file extension as follows.
     *.ubx         u-blox LEA-4T/5T/6T/7T/M8T/F9
     *.rtcm3       RTCM 3

 RTCM time: -tr, then -ts, -te, first expanded input's usable .tag,
 then UTC file modification time on every system. Tags use whole seconds.
 No usable time: give -tr. Copied archives with changed mtime can need -tr.
";

/// The options that name an output file, in the order of the outputs
/// (`-o -n -g -h -q -l -b -i -s`).
const OUTPUT_OPTIONS: [&str; OUTPUT_COUNT] = ["-o", "-n", "-g", "-h", "-q", "-l", "-b", "-i", "-s"];

/// Number of the output files: observation, navigation (seven kinds) and SBAS log.
pub(crate) const OUTPUT_COUNT: usize = RINEX_FILES.len();

/// The RINEX versions of `-v` that the converter writes, in hundredths.
const VERSIONS_2: std::ops::RangeInclusive<i32> = 210..=212;
const VERSIONS_3: std::ops::RangeInclusive<i32> = 300..=305;

/// RTKLIB-EX turns the version number into hundredths and drops the other digits.
const VERSION_SCALE: f64 = 100.0;

/// The date of `-ts` before any value is read (RTKLIB-EX value).
const START_DATE: [f64; 6] = [1980.0, 1.0, 1.0, 0.0, 0.0, 0.0];

/// The date of `-te` before any value is read (RTKLIB-EX value).
const END_DATE: [f64; 6] = [2037.0, 12.0, 31.0, 0.0, 0.0, 0.0];

/// Initial RTCM date of RTKLIB-EX.
const REFERENCE_DATE: [f64; 6] = [2010.0, 1.0, 1.0, 0.0, 0.0, 0.0];

/// Index of the hour in a date of six fields.
const TIME_FIELD: usize = 3;

/// Seconds in an hour, for `-span`.
const SECONDS_PER_HOUR: f64 = 3600.0;

/// The end time of `-span` is this many seconds before the end of the span (RTKLIB-EX
/// value).
const SPAN_MARGIN_S: f64 = 1e-3;

/// The most frequencies of `-f`; RTKLIB-EX takes a larger number as all.
const MAX_FREQUENCIES: u64 = 7;

/// The systems of `-y`: the letter and the system.
const SYSTEM_LETTERS: [(&str, System); 7] = [
    ("G", System::Gps),
    ("R", System::Glonass),
    ("E", System::Galileo),
    ("J", System::Qzss),
    ("S", System::Sbas),
    ("C", System::BeiDou),
    ("I", System::Navic),
];

/// The options of `convbin` of RTKLIB-EX that this program does not have.
const UNSUPPORTED: [&str; 3] = ["-ot", "-ol", "-trace"];

/// The most GLONASS slots of `--glofcn` (RTKLIB-EX value).
const GLONASS_SLOTS: usize = 32;

/// The channel numbers that `--glofcn` takes (RTKLIB-EX value).
const GLONASS_CHANNELS: std::ops::RangeInclusive<i32> = -7..=6;

/// What the arguments ask for.
#[derive(Debug)]
pub(crate) enum Command {
    /// Print the help text.
    Help,
    /// Print the version.
    Version,
    /// Convert a file.
    Run(Box<Config>),
}

/// An input format: the format of the library and its name in the header lines.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Format {
    /// The format of the library.
    pub(crate) library: InputFormat,
    /// The name of the format in the line `input file`.
    pub(crate) text: &'static str,
}

/// The u-blox UBX format.
const UBX: Format = Format {
    library: InputFormat::Ubx,
    text: "u-blox UBX",
};

const RTCM3: Format = Format {
    library: InputFormat::Rtcm3,
    text: "RTCM 3",
};

/// Why a format name or an input name gives no format.
#[derive(Debug, PartialEq)]
pub(crate) enum FormatError {
    /// No format has this name or extension.
    Unknown,
    /// A format of RTKLIB-EX that this program does not have; holds its name.
    NotSupported(&'static str),
}

/// The options of a run.
#[derive(Debug)]
pub(crate) struct Config {
    /// The options of the converter.
    pub(crate) options: ConvertOptions,
    /// The names of the output files, in the order of the outputs; `None` when the
    /// option is not given.
    pub(crate) outputs: [Option<String>; OUTPUT_COUNT],
    /// The output folder of `-d`; empty when the option is not given.
    pub(crate) folder: String,
    /// Station text of `-c`, for output names and path keywords.
    pub(crate) station: String,
    /// The text of `-r`; empty when the option is not given.
    pub(crate) format: String,
    /// The input file.
    pub(crate) input: String,
}

/// The number that `text` holds, for the option `name`.
pub(crate) fn real(name: &str, text: &str) -> Result<f64, OptionError> {
    match text.parse::<f64>() {
        Ok(number) if number.is_finite() => Ok(number),
        _ => Err(OptionError(format!(
            "value of {name} is not a number: {text}"
        ))),
    }
}

/// The integer at the start of `text`: blanks, a sign and digits; the rest of the
/// text is ignored. Known difference KD-CB1 of the module documentation of
/// `convbin/mod.rs`: a number that does not fit an `i32` has no defined result in
/// RTKLIB-EX and is not a number here.
fn c_int(text: &str) -> Option<i32> {
    let text = text.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => ("-", &text[1..]),
        b'+' => ("", &text[1..]),
        _ => ("", text),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    format!("{sign}{}", &rest[..digits]).parse().ok()
}

/// The GLONASS channels of the text of `--glofcn`, as slot and channel: the entries
/// split at `,`, the first entry is slot 1. An empty entry is skipped; an entry
/// that is no number or is out of range gives a line in `warnings` and is skipped.
pub(crate) fn glonass_channels(text: &str, warnings: &mut Vec<String>) -> Vec<(u8, i32)> {
    let mut channels = Vec::new();
    for (index, entry) in text.split(',').take(GLONASS_SLOTS).enumerate() {
        if entry.is_empty() {
            continue;
        }
        let slot = index + 1;
        let Some(channel) = c_int(entry) else {
            warnings.push(format!("GLONASS R{slot:02} fcn invalid '{entry}'"));
            continue;
        };
        match u8::try_from(slot) {
            Ok(slot) if GLONASS_CHANNELS.contains(&channel) => channels.push((slot, channel)),
            _ => warnings.push(format!(
                "GLONASS R{slot:02} fcn {channel} out of range [-7 to 6]"
            )),
        }
    }
    channels
}

/// The pieces of `text` between `/`, with no empty piece.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split('/').filter(|piece| !piece.is_empty())
}

/// Reads the numbers of `text`, split at `separator`, into `fields` from its start;
/// the other fields keep their value.
fn fill_numbers(
    name: &str,
    text: &str,
    separator: char,
    fields: &mut [f64],
) -> Result<(), OptionError> {
    let mut texts = text.split(separator);
    for (field, piece) in fields.iter_mut().zip(&mut texts) {
        *field = real(name, piece)?;
    }
    Ok(())
}

/// The two values of the option at `args[*index]` (`-ts`, `-te`; two more arguments
/// are needed); moves `index` to the second value.
fn two_values<'a>(
    args: &'a [String],
    index: &mut usize,
) -> Result<(&'a str, &'a str), OptionError> {
    let name = &args[*index];
    let first = value(args, index)?;
    match args.get(*index + 1) {
        Some(second) => {
            *index += 1;
            Ok((first, second))
        }
        None => Err(OptionError::missing_value(name)),
    }
}

/// The time of the two values of `-ts` or `-te`: the date `y/m/d` and the time of day
/// `h:m:s`. A field that the texts leave out keeps its value in `date`.
fn read_time(
    name: &str,
    date_text: &str,
    time_text: &str,
    date: &mut [f64; 6],
) -> Result<Time, OptionError> {
    let error = || {
        OptionError(format!(
            "value of {name} is not a time: {date_text} {time_text}"
        ))
    };
    let (day, hour) = date.split_at_mut(TIME_FIELD);
    fill_numbers(name, date_text, '/', day).map_err(|_| error())?;
    fill_numbers(name, time_text, ':', hour).map_err(|_| error())?;
    if date_text.split('/').count() > day.len() || time_text.split(':').count() > hour.len() {
        return Err(error());
    }
    Time::from_calendar(CalendarFields::from_raw(*date)).map_err(|_| error())
}

/// The error of a signal mask text of the option `name`.
fn mask_error(name: &str, error: &rtklib2_formats::Error) -> OptionError {
    OptionError(format!("value of {name}: {error}"))
}

/// The RINEX version of the text of `-v`, in hundredths.
fn rinex_version(text: &str) -> Result<u16, OptionError> {
    let hundredths = (real("-v", text)? * VERSION_SCALE) as i32;
    let supported = VERSIONS_2.contains(&hundredths) || VERSIONS_3.contains(&hundredths);
    match u16::try_from(hundredths) {
        Ok(version) if supported => Ok(version),
        _ => Err(OptionError(format!("rinex version not supported: {text}"))),
    }
}

/// The formats of RTKLIB-EX that this program does not have, by the name of `-r`.
const OTHER_FORMATS: [&str; 11] = [
    "rtcm2", "nov", "sbp", "hemis", "stq", "javad", "nvs", "binex", "rt17", "sbf", "unicore",
];

/// The format with the name `name` of the option `-r`.
pub(crate) fn format_of_name(name: &str) -> Result<Format, FormatError> {
    if name == "ubx" {
        return Ok(UBX);
    }
    if name == "rtcm3" {
        return Ok(RTCM3);
    }
    if name == "rinex" {
        return Err(FormatError::NotSupported("rinex"));
    }
    match OTHER_FORMATS.iter().find(|other| **other == name) {
        Some(other) => Err(FormatError::NotSupported(other)),
        None => Err(FormatError::Unknown),
    }
}

/// The extensions of the formats of RTKLIB-EX that this program does not have, with
/// the format name, in the order of RTKLIB-EX.
const OTHER_EXTENSIONS: [(&str, &str); 11] = [
    (".rtcm2", "rtcm2"),
    (".gps", "nov"),
    (".sbp", "sbp"),
    (".bin", "hemis"),
    (".stq", "stq"),
    (".jps", "javad"),
    (".bnx", "binex"),
    (".binex", "binex"),
    (".rt17", "rt17"),
    (".sbf", "sbf"),
    (".unc", "unicore"),
];

/// The extensions of RINEX files that RTKLIB-EX tests as whole words.
const RINEX_EXTENSIONS: [&str; 3] = [".obs", ".rnx", ".nav"];

/// The format of the file `path` by the text from its last `.`.
///
/// A RINEX extension of four characters (`.08o`, `.08N`) tests the last character.
/// Known difference KD-CB8 of the module documentation of `convbin/mod.rs`: for an
/// extension of one or two bytes RTKLIB-EX reads past the end of the text, so there
/// is no result to follow; such a text gives no format here.
pub(crate) fn format_of_path(path: &str) -> Result<Format, FormatError> {
    let Some(dot) = path.rfind('.') else {
        return Err(FormatError::Unknown);
    };
    let extension = &path[dot..];
    if extension == ".ubx" {
        return Ok(UBX);
    }
    if extension == ".rtcm3" {
        return Ok(RTCM3);
    }
    if let Some((_, name)) = OTHER_EXTENSIONS.iter().find(|(text, _)| *text == extension) {
        return Err(FormatError::NotSupported(name));
    }
    let year_form = extension.len() == RINEX_YEAR_EXTENSION_BYTES
        && matches!(
            extension.as_bytes()[RINEX_YEAR_EXTENSION_BYTES - 1],
            b'o' | b'O' | b'n' | b'N'
        );
    if RINEX_EXTENSIONS.contains(&extension) || year_form {
        return Err(FormatError::NotSupported("rinex"));
    }
    Err(FormatError::Unknown)
}

/// Bytes of an extension such as `.08o`.
const RINEX_YEAR_EXTENSION_BYTES: usize = 4;

/// Reads the arguments after the command name, in order.
pub(crate) fn parse(args: &[String], warnings: &mut Vec<String>) -> Result<Command, OptionError> {
    let mut options = ConvertOptions::default();
    let mut outputs: [Option<String>; OUTPUT_COUNT] = Default::default();
    let mut format = String::new();
    let mut folder = String::new();
    let mut station = String::new();
    let (mut doppler, mut strength) = (false, false);
    let mut input: Option<String> = None;
    let mut start_date = START_DATE;
    let mut end_date = END_DATE;
    let mut reference_date = REFERENCE_DATE;
    let mut span = 0.0;
    let mut position = [0.0; 3];
    let mut delta = [0.0; 3];
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        if let Some(slot) = OUTPUT_OPTIONS.iter().position(|option| *option == name) {
            // `-h` with no value is a request for the help.
            if name == "-h" && index + 1 >= args.len() {
                return Ok(Command::Help);
            }
            outputs[slot] = Some(value(args, &mut index)?.to_owned());
            index += 1;
            continue;
        }
        match name {
            "-r" => format = value(args, &mut index)?.to_owned(),
            "-ts" | "-te" | "-tr" => {
                let (date_text, time_text) = two_values(args, &mut index)?;
                let (date, time) = match name {
                    "-ts" => (&mut start_date, &mut options.start),
                    "-te" => (&mut end_date, &mut options.end),
                    _ => (&mut reference_date, &mut options.rtcm_time),
                };
                *time = Some(read_time(name, date_text, time_text, date)?);
            }
            "-ti" => {
                let interval = real(name, value(args, &mut index)?)?;
                options.interval = (interval > 0.0).then_some(interval);
            }
            "-tt" => options.tolerance = real(name, value(args, &mut index)?)?,
            "-span" => span = real(name, value(args, &mut index)?)?,
            "-hc" => {
                let text = value(args, &mut index)?;
                if !add_comment(&mut options.header.comments, text) {
                    return Err(OptionError(format!("too many comments: {text}")));
                }
            }
            "-hm" => options.header.marker_name = value(args, &mut index)?.to_owned(),
            "-hn" => options.header.marker_number = value(args, &mut index)?.to_owned(),
            "-ht" => options.header.marker_type = value(args, &mut index)?.to_owned(),
            "-ho" => {
                let fields = [&mut options.header.observer, &mut options.header.agency];
                for (field, piece) in fields.into_iter().zip(pieces(value(args, &mut index)?)) {
                    *field = piece.to_owned();
                }
            }
            "-hr" => {
                let fields = options.header.receiver.iter_mut();
                for (field, piece) in fields.zip(pieces(value(args, &mut index)?)) {
                    *field = piece.to_owned();
                }
            }
            "-ha" => {
                // RTKLIB-EX reads a third piece into the third antenna field, which
                // only RTCM station data use.
                let fields = options.header.antenna.iter_mut();
                for (field, piece) in fields.zip(pieces(value(args, &mut index)?)) {
                    *field = piece.to_owned();
                }
            }
            "-hp" | "-hd" => {
                let array = if name == "-hp" {
                    &mut position
                } else {
                    &mut delta
                };
                for (field, piece) in array.iter_mut().zip(pieces(value(args, &mut index)?)) {
                    *field = real(name, piece)?;
                }
            }
            "-ro" => options.receiver_options = value(args, &mut index)?.to_owned(),
            "-f" => {
                let count: u64 = number(name, value(args, &mut index)?)?;
                if count == 0 {
                    return Err(OptionError("value of -f is out of range: 0".to_owned()));
                }
                options.frequencies = u8::try_from(count.min(MAX_FREQUENCIES)).unwrap_or(1);
            }
            "-od" => doppler = true,
            "-os" => strength = true,
            "-oi" => options.ionosphere = true,
            "-halfc" => options.half_cycle = true,
            "-sortsats" => options.sort_satellites = true,
            // RTKLIB-EX ignores the option.
            "-scan" => {}
            "-mask" => {
                let text = value(args, &mut index)?;
                options.mask = SignalMask::only(text).map_err(|e| mask_error(name, &e))?;
            }
            "-nomask" => {
                let text = value(args, &mut index)?;
                options
                    .mask
                    .remove(text)
                    .map_err(|e| mask_error(name, &e))?;
            }
            "-x" => {
                let text = value(args, &mut index)?;
                let satellite: Satellite = text
                    .parse()
                    .map_err(|_| OptionError(format!("satellite not valid: {text}")))?;
                if !options.excluded.contains(&satellite) {
                    options.excluded.push(satellite);
                }
            }
            "-y" => {
                let text = value(args, &mut index)?;
                let Some((_, system)) = SYSTEM_LETTERS.iter().find(|(letter, _)| *letter == text)
                else {
                    return Err(OptionError(format!("system not valid: {text}")));
                };
                options.systems.retain(|other| other != system);
            }
            "--glofcn" => {
                let channels = glonass_channels(value(args, &mut index)?, warnings);
                for (slot, channel) in channels {
                    options.glonass_channels.retain(|(other, _)| *other != slot);
                    options.glonass_channels.push((slot, channel));
                }
            }
            "-d" => folder = value(args, &mut index)?.to_owned(),
            "-c" => station = value(args, &mut index)?.to_owned(),
            _ if UNSUPPORTED.contains(&name) => {
                return Err(OptionError(format!("option not supported: {name}")));
            }
            "-v" => options.version = rinex_version(value(args, &mut index)?)?,
            "--version" => return Ok(Command::Version),
            "--help" => return Ok(Command::Help),
            _ if name.starts_with('-') => {
                return Err(OptionError(format!("unknown option: {name}")));
            }
            _ => {
                if input.is_some() {
                    return Err(OptionError(format!("second input file: {name}")));
                }
                input = Some(name.to_owned());
            }
        }
        index += 1;
    }
    if span > 0.0
        && let Some(start) = options.start
    {
        options.end = Some(start + (span * SECONDS_PER_HOUR - SPAN_MARGIN_S));
    }
    // A header position of zero norm is not given, as in RTKLIB-EX.
    options.header.approx_position = position
        .iter()
        .any(|v| *v != 0.0)
        .then_some(EcefPosition::from_raw(position));
    options.header.antenna_delta = delta;
    options.kinds = ObsKinds::new(true, true, doppler, strength);
    Ok(Command::Run(Box::new(Config {
        options,
        outputs,
        folder,
        station,
        format,
        input: input.unwrap_or_default(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// Parses `args` to the configuration of a run.
    fn config(args: &[&str]) -> Config {
        match parse(&strings(args), &mut Vec::new()) {
            Ok(Command::Run(config)) => *config,
            other => panic!("not a run: {other:?}"),
        }
    }

    fn error_text(args: &[&str]) -> String {
        parse(&strings(args), &mut Vec::new())
            .unwrap_err()
            .to_string()
    }

    /// The help starts with an empty line and the word `Synopsis`. Source: RTKLIB-EX
    /// source, read. The program name in the synopsis line is known difference KD-CB2
    /// of the module documentation of `convbin/mod.rs`: RTKLIB-EX names its own
    /// program.
    #[test]
    fn help_starts_as_the_help_of_c() {
        assert!(HELP_TEXT.starts_with("\n Synopsis\n\n rtklib2 convbin [option ...] file\n"));
        assert!(HELP_TEXT.contains("     *.rtcm3       RTCM 3\n"));
    }

    /// Each option names its own output; `-o ""` gives an empty name. Source:
    /// RTKLIB-EX source, read.
    #[test]
    fn outputs_set_their_names() {
        let config = config(&[
            "-o", "", "-n", "b", "-g", "c", "-h", "d", "-q", "e", "-l", "f", "-b", "g", "-i", "h",
            "-s", "i", "x.ubx",
        ]);
        let names: Vec<_> = config.outputs.iter().map(|name| name.as_deref()).collect();
        let expected = ["", "b", "c", "d", "e", "f", "g", "h", "i"].map(Some);
        assert_eq!(names, expected);
        assert_eq!(config.input, "x.ubx");
    }

    /// Station text is kept in full; the last value wins. Source: RTKLIB-EX source,
    /// read.
    #[test]
    fn station_sets_the_name_text() {
        assert!(config(&[]).station.is_empty());
        assert_eq!(config(&["-c", "ABCD"]).station, "ABCD");
        assert_eq!(config(&["-c", "ABCD", "-c", "XY"]).station, "XY");
        assert!(config(&["-c", ""]).station.is_empty());
    }

    /// `-h` with no value is the help; `-h` with a value is an output. Source:
    /// RTKLIB-EX source, read.
    #[test]
    fn option_h_is_the_help_only_as_the_last_argument() {
        assert!(matches!(
            parse(&strings(&["-h"]), &mut Vec::new()),
            Ok(Command::Help)
        ));
        assert!(matches!(
            parse(&strings(&["x.ubx", "-h"]), &mut Vec::new()),
            Ok(Command::Help)
        ));
        assert!(matches!(
            parse(&strings(&["--help"]), &mut Vec::new()),
            Ok(Command::Help)
        ));
        assert!(matches!(
            parse(&strings(&["--version"]), &mut Vec::new()),
            Ok(Command::Version)
        ));
        assert_eq!(
            config(&["-h", "a.hnav", "x.ubx"]).outputs[3].as_deref(),
            Some("a.hnav")
        );
    }

    /// Known difference KD-CB1 of the module documentation of `convbin/mod.rs`:
    /// every assert expects an error where RTKLIB-EX prints the help, takes the last
    /// input file, takes the leading part of a text, or writes any version; expected
    /// values follow the rule of this program.
    #[test]
    fn errors_name_the_option_or_the_value() {
        assert_eq!(error_text(&["-o"]), "option needs a value: -o");
        assert_eq!(error_text(&["-c"]), "option needs a value: -c");
        assert_eq!(error_text(&["-zz"]), "unknown option: -zz");
        assert_eq!(error_text(&["-"]), "unknown option: -");
        assert_eq!(error_text(&["a.ubx", "b.ubx"]), "second input file: b.ubx");
        assert_eq!(
            error_text(&["-v", "4.00"]),
            "rinex version not supported: 4.00"
        );
        assert_eq!(
            error_text(&["-v", "abc"]),
            "value of -v is not a number: abc"
        );
    }

    /// RTKLIB-EX cuts the version to hundredths: it drops the digits after the second
    /// decimal place. Source: RTKLIB-EX source, read. The versions of the second loop
    /// (`4.0`, `3.06`, `2.09`, `-3.04`, `inf`, `nan`) are known difference KD-CB1 of
    /// the module documentation of `convbin/mod.rs`: they are errors here; RTKLIB-EX
    /// writes any finite number and has no defined result for `inf` and `nan`.
    #[test]
    fn version_is_cut_to_hundredths_as_c() {
        for (text, version) in [
            ("3.04", 304),
            ("2.11", 211),
            ("2.111", 211),
            ("3.049", 304),
            ("2.1", 210),
        ] {
            assert_eq!(config(&["-v", text]).options.version, version, "{text}");
        }
        for text in ["4.0", "3.06", "2.09", "-3.04", "inf", "nan"] {
            assert!(
                parse(&strings(&["-v", text]), &mut Vec::new()).is_err(),
                "{text}"
            );
        }
    }

    /// The formats of RTKLIB-EX by name and by extension. Source: RTKLIB-EX source,
    /// read. The formats other than `ubx` and `rtcm3` are errors here (known
    /// difference KD-CB1 of the module documentation of `convbin/mod.rs`).
    #[test]
    fn formats_are_those_of_c() {
        assert_eq!(format_of_name("ubx").unwrap().text, "u-blox UBX");
        assert_eq!(format_of_name("rtcm3").unwrap().library, InputFormat::Rtcm3);
        assert_eq!(
            format_of_path("x.rtcm3").unwrap().library,
            InputFormat::Rtcm3
        );
        assert_eq!(format_of_path("a/b.c/log.ubx").unwrap().text, "u-blox UBX");
        for name in [
            "rtcm2", "nov", "sbp", "hemis", "stq", "javad", "nvs", "binex", "rt17", "sbf",
            "unicore", "rinex",
        ] {
            assert_eq!(
                format_of_name(name).unwrap_err(),
                FormatError::NotSupported(name)
            );
        }
        for (path, name) in [
            ("x.rtcm2", "rtcm2"),
            ("x.gps", "nov"),
            ("x.sbp", "sbp"),
            ("x.bin", "hemis"),
            ("x.stq", "stq"),
            ("x.jps", "javad"),
            ("x.bnx", "binex"),
            ("x.binex", "binex"),
            ("x.rt17", "rt17"),
            ("x.sbf", "sbf"),
            ("x.unc", "unicore"),
            ("x.obs", "rinex"),
            ("x.rnx", "rinex"),
            ("x.nav", "rinex"),
            ("x.08o", "rinex"),
            ("x.08O", "rinex"),
            ("x.08n", "rinex"),
            ("x.08N", "rinex"),
        ] {
            assert_eq!(
                format_of_path(path).unwrap_err(),
                FormatError::NotSupported(name),
                "{path}"
            );
        }
        for path in [
            "x.o",
            "x",
            "dir.x/file",
            "x.UBX",
            "x.08g",
            "x.txt",
            "x.ubx2",
        ] {
            assert_eq!(
                format_of_path(path).unwrap_err(),
                FormatError::Unknown,
                "{path}"
            );
        }
        assert_eq!(format_of_name("xyz").unwrap_err(), FormatError::Unknown);
        assert_eq!(format_of_name("UBX").unwrap_err(), FormatError::Unknown);
    }
    fn time(calendar: [f64; 6]) -> Time {
        Time::from_calendar(CalendarFields::from_raw(calendar)).unwrap()
    }

    /// The pieces fill the fields from the start and the other fields keep their
    /// value, also from an earlier `-ts`; `-span` sets the end. Source: RTKLIB-EX
    /// source, read. Every date of the error loop and `-te` with one value are errors
    /// here: known difference KD-CB1 of the module documentation of `convbin/mod.rs`.
    /// RTKLIB-EX reads the leading numbers of each piece, keeps the other fields, and
    /// takes month 13 as no time; with `-te` and one value it prints the help.
    #[test]
    fn dates_fill_the_fields_as_c() {
        let options = config(&["-ts", "2008/05/26", "06:00:00", "-te", "2009/1", "2"]).options;
        assert_eq!(
            options.start,
            Some(time([2008.0, 5.0, 26.0, 6.0, 0.0, 0.0]))
        );
        // `-te` starts from 2037/12/31 00:00:00, not from the start time.
        assert_eq!(options.end, Some(time([2009.0, 1.0, 31.0, 2.0, 0.0, 0.0])));
        let options = config(&["-ts", "2008/05/26", "06:00:00", "-ts", "2009", "1"]).options;
        assert_eq!(
            options.start,
            Some(time([2009.0, 5.0, 26.0, 1.0, 0.0, 0.0]))
        );
        let options = config(&["-ts", "2008/05/26", "06:00:00", "-span", "0.05"]).options;
        let start = options.start.unwrap();
        assert_eq!(options.end, Some(start + 179.999));
        // No start time: `-span` sets nothing.
        assert_eq!(config(&["-span", "1"]).options.end, None);
        // The end time of `-te` stays when `-span` is not above 0.
        let options = config(&[
            "-ts",
            "2008/05/26",
            "06:00:00",
            "-te",
            "2008/05/26",
            "07:00:00",
            "-span",
            "0",
        ])
        .options;
        assert_eq!(options.end, Some(time([2008.0, 5.0, 26.0, 7.0, 0.0, 0.0])));
        for dates in [
            ["2008/xx/26", "06:00:00"],
            ["2008/5/26/1", "06:00:00"],
            ["2008/5/26", "1:2:3:4"],
            ["", "0"],
            ["2008/13/26", "0"],
        ] {
            let args = ["-ts", dates[0], dates[1]];
            assert_eq!(
                error_text(&args),
                format!("value of -ts is not a time: {} {}", dates[0], dates[1])
            );
        }
        assert_eq!(
            error_text(&["-te", "2008/5/26"]),
            "option needs a value: -te"
        );
    }

    /// `-ti` and `-tt` read numbers; an interval of 0 or less is no interval. Source:
    /// RTKLIB-EX source, read. A text that is no number (`-ti x`, `-span 1h`) is an
    /// error here: known difference KD-CB1 of the module documentation of
    /// `convbin/mod.rs`.
    #[test]
    fn intervals_and_tolerance_are_numbers() {
        let options = config(&["-ti", "2", "-tt", "0.01"]).options;
        assert_eq!((options.interval, options.tolerance), (Some(2.0), 0.01));
        assert_eq!(config(&["-ti", "0"]).options.interval, None);
        assert_eq!(config(&["-ti", "-1"]).options.interval, None);
        assert_eq!(config(&[]).options.tolerance, 0.005);
        assert_eq!(error_text(&["-ti", "x"]), "value of -ti is not a number: x");
        assert_eq!(
            error_text(&["-span", "1h"]),
            "value of -span is not a number: 1h"
        );
    }

    /// Texts and pieces of the header options. Source: RTKLIB-EX source, read.
    #[test]
    fn header_pieces_as_c() {
        let fields = config(&[
            "-hc",
            "one",
            "-hc",
            "two",
            "-hm",
            "MARK",
            "-hn",
            "0001",
            "-ht",
            "GEODETIC",
            "-ho",
            "OBSERVER/AGENCY",
            "-hr",
            "0001/RECEIVER/1.0",
            "-ha",
            "0001/ANTENNA",
        ])
        .options
        .header;
        assert_eq!(fields.comments, ["one", "two"]);
        assert_eq!(fields.marker_name, "MARK");
        assert_eq!(fields.marker_number, "0001");
        assert_eq!(fields.marker_type, "GEODETIC");
        assert_eq!(
            (fields.observer.as_str(), fields.agency.as_str()),
            ("OBSERVER", "AGENCY")
        );
        assert_eq!(
            fields.receiver,
            ["0001", "RECEIVER", "1.0"].map(String::from)
        );
        assert_eq!(fields.antenna, ["0001", "ANTENNA", ""].map(String::from));
        // Empty pieces are dropped: `/AGENCY` is the observer.
        let fields = config(&["-ho", "/AGENCY"]).options.header;
        assert_eq!(
            (fields.observer.as_str(), fields.agency.as_str()),
            ("AGENCY", "")
        );
        // A later `-ho` with one piece changes the observer only.
        let fields = config(&["-ho", "A/B", "-ho", "C"]).options.header;
        assert_eq!(
            (fields.observer.as_str(), fields.agency.as_str()),
            ("C", "B")
        );
        let fields = config(&["-hr", "a//b/c/d"]).options.header;
        assert_eq!(fields.receiver, ["a", "b", "c"].map(String::from));
        // Third piece blocks station antenna metadata; RINEX prints first two only.
        let fields = config(&["-ha", "a/b/c"]).options.header;
        assert_eq!(fields.antenna, ["a", "b", "c"].map(String::from));
    }

    /// Position and delta keep other fields. Zero position means no position. Source:
    /// RTKLIB-EX source, read. The text `-hp 1/x` is an error here: known difference
    /// KD-CB1 of the module documentation of `convbin/mod.rs`.
    #[test]
    fn position_and_delta_as_c() {
        let header = config(&["-hp", "1/2", "-hd", "0.1"]).options.header;
        assert_eq!(
            header.approx_position.map(EcefPosition::into_array),
            Some([1.0, 2.0, 0.0])
        );
        assert_eq!(header.antenna_delta, [0.1, 0.0, 0.0]);
        let header = config(&["-hp", "1/2/3", "-hp", "5", "-hd", "1/2/3", "-hd", "/9"])
            .options
            .header;
        assert_eq!(
            header.approx_position.map(EcefPosition::into_array),
            Some([5.0, 2.0, 3.0])
        );
        assert_eq!(header.antenna_delta, [9.0, 2.0, 3.0]);
        let header = config(&["-hp", "0/0/0"]).options.header;
        assert_eq!(header.approx_position, None);
        assert_eq!(config(&[]).options.header.approx_position, None);
        assert_eq!(
            error_text(&["-hp", "1/x"]),
            "value of -hp is not a number: x"
        );
    }

    /// Known difference KD-CB1 of the module documentation of `convbin/mod.rs`: a
    /// header that holds the comments already gives an error for another; RTKLIB-EX
    /// drops the rest.
    #[test]
    fn too_many_comments_are_an_error() {
        let mut args = Vec::new();
        for _ in 0..101 {
            args.extend(["-hc", "c"]);
        }
        assert_eq!(error_text(&args), "too many comments: c");
    }
    /// The values before any option is read. Source: RTKLIB-EX source, read.
    #[test]
    fn defaults_are_those_of_c() {
        let options = config(&[]).options;
        assert_eq!(options.version, 304);
        assert_eq!(options.systems.len(), 7);
        assert_eq!(options.tolerance, 0.005);
        assert_eq!(options.frequencies, 6);
        assert_eq!(options.kinds, ObsKinds::new(true, true, false, false));
        assert!(!options.ionosphere && !options.half_cycle && !options.sort_satellites);
        assert!(options.receiver_options.is_empty() && config(&[]).folder.is_empty());
        assert!(options.glonass_channels.is_empty() && options.excluded.is_empty());
        assert_eq!(options.mask, SignalMask::new());
    }

    /// The flags, `-ro` and `-d`; `-scan` is ignored. Source: RTKLIB-EX source, read.
    #[test]
    fn flags_and_texts_set_the_options() {
        let config = config(&[
            "-od",
            "-os",
            "-oi",
            "-halfc",
            "-sortsats",
            "-scan",
            "-ro",
            "-A",
            "-ro",
            "-MULTICODE",
            "-d",
            "out",
        ]);
        let options = config.options;
        assert_eq!(options.kinds, ObsKinds::new(true, true, true, true));
        assert!(options.ionosphere && options.half_cycle && options.sort_satellites);
        assert_eq!(options.receiver_options, "-MULTICODE");
        assert_eq!(config.folder, "out");
    }

    /// A number of frequencies above 6 is all of them. Source: RTKLIB-EX source,
    /// read. `-f 0`, `-f x` and `-f -1` are errors here: known difference KD-CB1 of
    /// the module documentation of `convbin/mod.rs`.
    #[test]
    fn frequencies_as_c() {
        for (text, count) in [("1", 1), ("6", 6), ("7", 7), ("9", 7), ("100", 7)] {
            assert_eq!(config(&["-f", text]).options.frequencies, count, "{text}");
        }
        assert_eq!(error_text(&["-f", "0"]), "value of -f is out of range: 0");
        assert_eq!(
            error_text(&["-f", "x"]),
            "value of -f is not a whole number: x"
        );
        assert_eq!(
            error_text(&["-f", "-1"]),
            "value of -f is not a whole number: -1"
        );
    }

    /// `-mask` replaces the mask, `-nomask` removes signals from it. Source:
    /// RTKLIB-EX source, read. A token that no signal has (`GL9Z`) is an error
    /// here: known difference KD-CB1 of the module documentation of
    /// `convbin/mod.rs`.
    #[test]
    fn masks_as_c() {
        let mask = config(&["-mask", "GL1C,,SL1C", "-nomask", "SL1C"])
            .options
            .mask;
        assert_eq!(mask, SignalMask::only("GL1C").unwrap());
        let mask = config(&["-nomask", "GL1C", "-mask", "EL1X"]).options.mask;
        assert_eq!(mask, SignalMask::only("EL1X").unwrap());
        let mut expected = SignalMask::new();
        expected.remove("GL1C").unwrap();
        assert_eq!(config(&["-nomask", "GL1C"]).options.mask, expected);
        assert!(error_text(&["-mask", "GL9Z"]).starts_with("value of -mask: "));
        assert!(error_text(&["-nomask", "GL9Z"]).starts_with("value of -nomask: "));
    }

    /// Source: RTKLIB-EX source, read. A satellite or a system that RTKLIB-EX does
    /// not know (`-x Z99`, `-y GPS`, `-y g`) is ignored there and is an error here:
    /// known difference KD-CB1 of the module documentation of `convbin/mod.rs`.
    #[test]
    fn satellites_and_systems_as_c() {
        let options = config(&[
            "-x", "G05", "-x", "G05", "-x", "S29", "-y", "S", "-y", "S", "-y", "R",
        ])
        .options;
        assert_eq!(
            options.excluded,
            ["G05", "S29"].map(|text| text.parse().unwrap())
        );
        let systems = [
            System::Gps,
            System::Galileo,
            System::Qzss,
            System::BeiDou,
            System::Navic,
        ];
        assert_eq!(options.systems, systems);
        for (text, system) in SYSTEM_LETTERS {
            let options = config(&["-y", text]).options;
            assert_eq!(options.systems.len(), 6, "{text}");
            assert!(!options.systems.contains(&system), "{text}");
        }
        assert_eq!(error_text(&["-x", "Z99"]), "satellite not valid: Z99");
        assert_eq!(error_text(&["-y", "GPS"]), "system not valid: GPS");
        assert_eq!(error_text(&["-y", "g"]), "system not valid: g");
    }

    fn channels(text: &str) -> (Vec<(u8, i32)>, Vec<String>) {
        let mut warnings = Vec::new();
        (glonass_channels(text, &mut warnings), warnings)
    }

    /// Source: RTKLIB-EX source, read, and the C run fq1 of section 27 of
    /// `testdata/reference/commands.txt`.
    #[test]
    fn glonass_channels_as_c() {
        let (found, warnings) = channels("1,x,,9");
        assert_eq!(found, [(1, 1)]);
        assert_eq!(
            warnings,
            [
                "GLONASS R02 fcn invalid 'x'",
                "GLONASS R04 fcn 9 out of range [-7 to 6]"
            ]
        );
        // The number takes blanks before it, a sign, and ignores the text after it.
        let (found, warnings) = channels("3x, -7,+6");
        assert_eq!(found, [(1, 3), (2, -7), (3, 6)]);
        assert!(warnings.is_empty());
        let (found, warnings) = channels("-7,6,-8,7,-,+,3.5");
        assert_eq!(found, [(1, -7), (2, 6), (7, 3)]);
        assert_eq!(warnings.len(), 4);
        // At most 32 entries.
        let (found, _) = channels(&["1"; 33].join(","));
        assert_eq!(found.len(), 32);
        assert_eq!(found[31], (32, 1));
        // A number that does not fit a 32-bit integer is invalid here; RTKLIB-EX
        // has no defined result (known difference KD-CB1 of the module
        // documentation of `convbin/mod.rs`).
        let (found, warnings) = channels("99999999999");
        assert!(found.is_empty());
        assert_eq!(warnings, ["GLONASS R01 fcn invalid '99999999999'"]);
        // A later option sets its slots and keeps the others.
        let mut warnings = Vec::new();
        let args = strings(&["--glofcn", "1,2", "--glofcn", ",5"]);
        match parse(&args, &mut warnings) {
            Ok(Command::Run(config)) => {
                assert_eq!(config.options.glonass_channels, [(1, 1), (2, 5)]);
            }
            other => panic!("not a run: {other:?}"),
        }
    }

    /// Source: RTKLIB-EX source, read. The options of RTKLIB-EX that this program
    /// does not have are an error here, with or without a value: known difference
    /// KD-CB1 of the module documentation of `convbin/mod.rs`.
    #[test]
    fn options_of_c_that_this_program_does_not_have() {
        for name in UNSUPPORTED {
            assert_eq!(error_text(&[name]), format!("option not supported: {name}"));
            assert_eq!(
                error_text(&[name, "1", "x.ubx"]),
                format!("option not supported: {name}")
            );
        }
        assert_eq!(
            config(&["-tr", "2012", "1"]).options.rtcm_time,
            Some(time([2012.0, 1.0, 1.0, 1.0, 0.0, 0.0]))
        );
    }

    /// The help names each option that is read, and none that is refused.
    #[test]
    fn help_names_each_option() {
        let names = [
            "-tr",
            "-ts",
            "-te",
            "-ti",
            "-tt",
            "-span",
            "-r",
            "-ro",
            "-f",
            "-hc",
            "-hm",
            "-hn",
            "-ht",
            "-ho",
            "-hr",
            "-ha",
            "-hp",
            "-hd",
            "-v",
            "-od",
            "-os",
            "-oi",
            "-halfc",
            "-sortsats",
            "-mask",
            "-nomask",
            "-x",
            "-y",
            "--glofcn",
            "-d",
            "-c",
            "-o",
            "-n",
            "-g",
            "-h",
            "-q",
            "-l",
            "-b",
            "-i",
            "-s",
        ];
        for name in names {
            let line = format!("\n     {name} ");
            assert!(HELP_TEXT.contains(&line), "{name}");
        }
        for name in UNSUPPORTED {
            assert!(!HELP_TEXT.contains(name), "{name}");
        }
        assert!(HELP_TEXT.contains("rtcm3"));
    }
}
